//! Block boundaries are relative to each row. A splice can move an unchanged
//! block without rewriting absolute byte ranges or retaining old source slices.
use super::*;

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
    pub(super) may_have_image: bool,
}

impl Row {
    pub(super) fn literal() -> Self {
        Self {
            block: Block::Literal,
            offset: 0,
            count: 1,
            may_have_image: false,
        }
    }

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

pub(super) fn index(document: &Document) -> Vec<Row> {
    let mut rows = Vec::with_capacity(document.line_count());
    while rows.len() < document.line_count() {
        append_block(document, &mut rows);
    }
    rows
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
    old: &[Row],
    document: &Document,
) -> (Vec<Row>, std::ops::Range<usize>) {
    let n = document.line_count();
    let (prefix, suffix) = unchanged_edges(previous, document);
    let lookbehind = prefix.saturating_sub(1);
    let start = lookbehind - old[lookbehind].offset;
    let mut rows = Vec::with_capacity(n);
    rows.extend_from_slice(&old[..start]);
    while rows.len() < n {
        if rows.len() >= n - suffix {
            let resume = old.len() - (n - rows.len());
            // Both parsers must be between blocks. A changed fence, comment
            // or table can absorb an arbitrary number of unchanged lines.
            if old[resume].offset == 0 {
                let repaired = start..rows.len();
                rows.extend_from_slice(&old[resume..]);
                return (rows, repaired);
            }
        }
        append_block(document, &mut rows);
    }
    (rows, start..n)
}

fn append_block(document: &Document, rows: &mut Vec<Row>) {
    let start = rows.len();
    let (block, count) = read_block(document, start);
    for offset in 0..count {
        let may_have_image = matches!(block, Block::Normal(_) | Block::Table { .. })
            && document_line(document, start + offset).1.contains("![");
        rows.push(Row {
            block,
            offset,
            count,
            may_have_image,
        });
    }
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
        let (updated, repaired) = repair(&before, &index(&before), &after);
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
            assert_eq!(repair(previous, &index(previous), &doc).0, index(&doc));
        }
        let expanded = doc.snapshot();
        doc.undo().unwrap();
        assert_eq!(repair(&expanded, &index(&expanded), &doc).0, index(&table));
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
                let (updated, _) = repair(before, &index(before), after);
                assert_eq!(updated, index(after), "{source:?} {old:?} {new:?}");
            }
        }
    }
}
