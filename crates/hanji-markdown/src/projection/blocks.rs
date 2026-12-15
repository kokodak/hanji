//! Block boundaries are relative to each row. A splice can move an unchanged
//! block without rewriting absolute byte ranges or retaining old source slices.
use super::*;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
    Normal(MarkdownLine),
    Literal,
    Definition,
    Fence,
    Table { columns: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Row {
    block: Block,
    offset: usize,
    count: usize,
}

impl Row {
    pub(super) const LITERAL: Self = Self {
        block: Block::Literal,
        offset: 0,
        count: 1,
    };

    pub(super) fn table_rows(&self, i: usize) -> Option<std::ops::Range<usize>> {
        if !matches!(self.block, Block::Table { .. }) {
            return None;
        }
        let start = i - self.offset;
        Some(start..start + self.count)
    }

    pub(super) fn allows_markers(&self, source: &str) -> bool {
        // A pending strikethrough pair temporarily resembles a tilde fence.
        self.can_reference() || (self.offset == 0 && source.trim_start() == "~~~~")
    }

    pub(super) fn can_reference(&self) -> bool {
        matches!(self.block, Block::Normal(_) | Block::Table { .. })
    }

    pub(super) fn can_format_line(&self) -> bool {
        matches!(self.block, Block::Normal(kind) if kind != MarkdownLine::HorizontalRule)
    }

    pub(super) fn kind(&self) -> MarkdownLine {
        let first = self.offset == 0;
        match self.block {
            Block::Normal(kind) => kind,
            Block::Definition | Block::Literal => MarkdownLine::Paragraph,
            Block::Fence => MarkdownLine::CodeBlock {
                role: if first {
                    MarkdownCodeBlockLine::OpeningFence
                } else if self.offset + 1 == self.count {
                    MarkdownCodeBlockLine::ClosingFence
                } else {
                    MarkdownCodeBlockLine::Content
                },
            },
            Block::Table { .. } => MarkdownLine::Table {
                role: match self.offset {
                    0 => MarkdownTableLine::Header,
                    1 => MarkdownTableLine::Delimiter,
                    _ => MarkdownTableLine::Body,
                },
            },
        }
    }

    pub(super) fn definition<'a>(
        &self,
        document: &'a Document,
        i: usize,
    ) -> Option<(&'a str, &'a str)> {
        if self.block != Block::Definition {
            return None;
        }
        definition(document_line(document, i).1)
    }

    pub(super) fn project<'a>(&self, document: &'a Document, index: usize) -> ProjectedLine<'a> {
        let (range, source) = document_line(document, index);
        let block_range = || {
            let start = index - self.offset;
            let end = start + self.count - 1;
            TextRange::new(
                document_line(document, start).0.start,
                document_line(document, end).0.end,
            )
        };
        match self.block {
            Block::Literal | Block::Definition => literal_line(range, source),
            Block::Normal(kind) => project_normal_line(range, source, kind),
            Block::Fence => {
                let MarkdownLine::CodeBlock { role } = self.kind() else {
                    unreachable!()
                };
                let marker = if role == MarkdownCodeBlockLine::Content {
                    None
                } else {
                    opening_code_fence(source, range.start).map(|fence| fence.marker_range)
                };
                project_code_block_line(range, source, role, marker, block_range())
            }
            Block::Table { columns } => {
                let MarkdownLine::Table { role } = self.kind() else {
                    unreachable!()
                };
                let row = parse_table_row(source).expect("indexed table row");
                project_table_line(range, source, role, &row, block_range(), columns)
            }
        }
    }
}

/// Only positions and block classifications can move across source snapshots.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct BlockIndex {
    pub(super) rows: Vec<Row>,
    pub(super) images: Vec<usize>,
    pub(super) headings: Vec<usize>,
    pub(super) definitions: Vec<usize>,
}

impl BlockIndex {
    fn append_block(&mut self, document: &Document, start: usize) {
        let (block, count) = read_block(document, start);
        match block {
            Block::Definition => self.definitions.push(start),
            Block::Normal(MarkdownLine::Heading { .. }) => self.headings.push(start),
            _ => {}
        }
        for offset in 0..count {
            let row = Row {
                block,
                offset,
                count,
            };
            if row.can_reference() && document_line(document, start + offset).1.contains("![") {
                self.images.push(start + offset);
            }
            self.rows.push(row);
        }
    }
}

pub(super) fn index(document: &Document) -> BlockIndex {
    let mut blocks = BlockIndex::default();
    blocks.rows.reserve(document.line_count());
    while blocks.rows.len() < document.line_count() {
        blocks.append_block(document, blocks.rows.len());
    }
    blocks
}

fn unchanged_edges(previous: &Document, document: &Document) -> (usize, usize) {
    let old_len = previous.line_count();
    if let Some(changed) = document.changed_lines_since(previous) {
        return (changed.start, old_len - changed.end);
    }
    // An independent snapshot or a skipped revision has no shared edit history.
    let n = document.line_count();
    let overlap = n.min(old_len);
    let equal = |a, b| document_line(previous, a).1 == document_line(document, b).1;
    let prefix = (0..overlap).take_while(|&i| equal(i, i)).count();
    let suffix = (0..overlap - prefix)
        .take_while(|&i| equal(old_len - 1 - i, n - 1 - i))
        .count();
    (prefix, suffix)
}

/// Repair the changed blocks, including the preceding row because a table
/// header depends on its delimiter and a table can grow by one or more rows.
pub(super) fn repair(
    previous: &Document,
    index: &mut BlockIndex,
    document: &Document,
) -> Range<usize> {
    let (prefix, suffix) = unchanged_edges(previous, document);
    repair_span(index, document, prefix..index.rows.len() - suffix)
}

/// The range is expressed in rows of the old index, before any shifts.
pub(super) fn repair_span(
    index: &mut BlockIndex,
    document: &Document,
    changed: Range<usize>,
) -> Range<usize> {
    let n = document.line_count();
    let prefix = changed.start;
    let suffix = index.rows.len() - changed.end;
    let lookbehind = prefix.saturating_sub(1);
    let start = lookbehind - index.rows[lookbehind].offset;
    let mut replacement = BlockIndex::default();
    let mut end = start;
    while end < n {
        // Both parsers must be between blocks. A changed fence, comment
        // or table can absorb an arbitrary number of unchanged lines.
        if end >= n - suffix && index.rows[index.rows.len() - (n - end)].offset == 0 {
            break;
        }
        replacement.append_block(document, end);
        end = start + replacement.rows.len();
    }

    if start == 0 && end == n {
        *index = replacement;
        return start..end;
    }
    let old_end = index.rows.len() - (n - end);
    let old = start..old_end;
    index.rows.splice(old.clone(), replacement.rows);
    replace_positions(&mut index.images, &old, end, replacement.images);
    replace_positions(&mut index.headings, &old, end, replacement.headings);
    replace_positions(&mut index.definitions, &old, end, replacement.definitions);
    start..end
}

/// Positions are absolute line numbers in source order. In-line edits keep
/// the suffix at the same positions even when byte offsets have changed.
fn replace_positions(
    positions: &mut Vec<usize>,
    old: &Range<usize>,
    new_end: usize,
    replacement: Vec<usize>,
) {
    let first = positions.partition_point(|&i| i < old.start);
    let last = positions.partition_point(|&i| i < old.end);
    if old.end != new_end {
        for i in &mut positions[last..] {
            *i = (*i - old.end) + new_end;
        }
    }
    positions.splice(first..last, replacement);
}

fn after_comment_open(source: &str) -> Option<&str> {
    let mut openings = source.match_indices("<!--").peekable();
    openings.peek()?;
    let code = code_spans(source, 0, source.len());
    openings
        .find(|(i, _)| !is_escaped(source, *i) && !is_inside_code_span(*i, &code))
        .map(|(i, marker)| &source[i + marker.len()..])
}

fn read_block(document: &Document, start: usize) -> (Block, usize) {
    let (range, source) = document_line(document, start);
    let remaining = document.line_count() - start;
    if let Some(fence) = opening_code_fence(source, range.start) {
        return match find_closing_code_fence(document, start + 1, fence.marker, fence.marker_len) {
            Some((end, _)) => (Block::Fence, end + 1 - start),
            None => (Block::Literal, remaining),
        };
    }
    if (source.starts_with("    ") || source.starts_with('\t'))
        && crate::list_item(source).is_none()
    {
        return (Block::Literal, 1);
    }
    if let Some(mut rest) = after_comment_open(source) {
        for offset in 0..remaining {
            if offset > 0 {
                rest = document_line(document, start + offset).1;
            }
            while let Some((_, tail)) = rest.split_once("-->") {
                let Some(next) = after_comment_open(tail) else {
                    return (Block::Literal, offset + 1);
                };
                rest = next;
            }
        }
        return (Block::Literal, remaining);
    }
    if remaining >= 2
        && let Some((count, columns)) = table(document, start, source)
    {
        return (Block::Table { columns }, count);
    }
    if definition(source).is_some() {
        return (Block::Definition, 1);
    }
    let kind = if let Some(quote) = blockquote_content_start(source)
        && let Some(item) = crate::list_item(&source[quote..])
    {
        MarkdownLine::ListItem {
            marker: item.marker,
            task: item.task,
        }
    } else {
        classify_line(source)
    };
    (Block::Normal(kind), 1)
}

fn table(document: &Document, start: usize, source: &str) -> Option<(usize, usize)> {
    let header = parse_table_row(source)?;
    if header.cells.len() < 2
        && (header.leading_separator.is_none() || header.trailing_separator.is_none())
    {
        return None;
    }
    let source = document_line(document, start + 1).1;
    let delimiter = parse_table_row(source)?;
    let mut columns = header.cells.len();
    if delimiter.cells.len() != columns || !is_delimiter_row(source, &delimiter) {
        return None;
    }
    let mut end = start + 2;
    while end < document.line_count() {
        let Some(row) = parse_table_row(document_line(document, end).1) else {
            break;
        };
        columns = columns.max(row.cells.len());
        end += 1;
    }
    Some((end - start, columns))
}

fn definition(source: &str) -> Option<(&str, &str)> {
    let (key, value) = source.trim_start().strip_prefix('[')?.split_once("]:")?;
    let key = key.trim();
    if key.is_empty() || key.contains(['[', ']']) {
        return None;
    }
    Some((key, link_target(value.trim())?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_examples_cannot_hide_later_markdown() {
        for prefix in [
            "Use `<!--` here",
            "    <!--",
            r"Escape \<!--",
            "```html\n<!--\n```",
            "`<!--` and <!-- real -->",
        ] {
            let d = Document::new(format!("{prefix}\n# Still visible\n**bold**"));
            let index = MarkdownIndex::new(&d, false);
            assert_eq!(index.heading_lines().count(), 1, "{prefix}");
            assert_eq!(
                index.line(index.line_count() - 1).unwrap().visible_text(),
                "bold"
            );
        }
        let d = Document::new("`<!--` <!-- real\n![example](hidden.png)\n-->\n# Visible");
        let index = MarkdownIndex::new(&d, false);
        assert_eq!(index.image_lines().count(), 0);
        assert_eq!(index.heading_lines().count(), 1);
    }

    #[test]
    fn a_local_edit_reparses_only_the_changed_and_lookbehind_lines() {
        let before = Document::new("**text**\n".repeat(10_000));
        let mut after = before.snapshot();
        let pos = before.line_range(5_000).unwrap().start;
        after
            .apply(hanji_core::Transaction::insert(pos, "#"))
            .unwrap();
        assert_eq!(unchanged_edges(&before, &after), (5_000, 5_000));
        let mut updated = index(&before);
        let storage = updated.rows.as_ptr();
        let repaired = repair(&before, &mut updated, &after);
        assert_eq!(updated.rows.as_ptr(), storage);
        assert_eq!(repaired, 4_999..5_001);
        assert_eq!(updated, index(&after));
    }

    #[test]
    fn transaction_edges_survive_repeated_rows_and_table_growth() {
        let mut doc = Document::new("a\na\na\n| A |\n|---|\nend");
        let before = doc.snapshot();
        doc.apply(hanji_core::Transaction::insert(2, "a\n"))
            .unwrap();
        assert_eq!(unchanged_edges(&before, &doc), (1, 4));
        let table = doc.snapshot();
        doc.apply(hanji_core::Transaction::insert(doc.len() - 3, "| B |\n"))
            .unwrap();
        for previous in [&before, &table] {
            let mut updated = index(previous);
            repair(previous, &mut updated, &doc);
            assert_eq!(updated, index(&doc));
        }
        let expanded = doc.snapshot();
        doc.undo().unwrap();
        let mut updated = index(&expanded);
        repair(&expanded, &mut updated, &doc);
        assert_eq!(updated, index(&table));
    }

    #[test]
    fn repairs_stop_at_a_shared_boundary_after_multiline_edits() {
        let samples = [
            ("intro\nA | B\n---|---\nx | y\nend", "A | B", "plain"),
            ("a\nb\nc", "b", "| x |\n|---|\n| y |"),
            ("p\n|A|\n|---|\nend", "end", "| 1 | 2 |\nend"),
            ("p\n```rs\ncode\n```\n# title", "code", "```\nx"),
            ("p\n~~~\ncode\n~~~\n# title", "\n~~~\n#", "\n#"),
            ("<!--\n| a |\n|---|\n-->\nend", "<!--\n", ""),
            ("intro\n<!--\none\n-->\nend", "-->", "end"),
            ("intro\n<!--\none\n-->\nend", "one", "-->\n```"),
            ("x\r\n## B\r\nlast\r\n", "x\r\n", "\n"),
            ("x\nx\nx", "\nx", ""),
            ("abc\n", "abc\n", ""),
            ("", "", "x\n"),
        ];
        for (source, old, new) in samples {
            let a = Document::new(source);
            let b = Document::new(source.replacen(old, new, 1));
            for (before, after) in [(&a, &b), (&b, &a)] {
                let mut updated = index(before);
                repair(before, &mut updated, after);
                assert_eq!(updated, index(after), "{source:?} {old:?} {new:?}");
            }
        }
    }
}
