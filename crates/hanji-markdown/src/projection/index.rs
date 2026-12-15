//! Lazy, source-backed access for the editor. Commands that need the complete
//! document use the same block classification and inline projection functions.
use super::*;
use std::ops::Range;
use std::sync::OnceLock;

struct Index<'a> {
    document: &'a Document,
    rows: Vec<blocks::Row>,
    definitions: HashMap<String, ReferenceTarget<'a>>,
    images: Vec<usize>,
    headings: Vec<usize>,
}

impl<'a> Index<'a> {
    fn new(document: &'a Document, rows: Vec<blocks::Row>) -> Self {
        let mut definitions = HashMap::new();
        let mut images = Vec::new();
        let mut headings = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            if let Some((key, destination)) = row.definition(document, i) {
                let start = destination.as_ptr().addr() - document.text().as_ptr().addr();
                definitions
                    .entry(reference_key(key))
                    .or_insert(ReferenceTarget {
                        text: destination,
                        range: TextRange::new(start, start + destination.len()),
                    });
            }
            if matches!(row.kind(), MarkdownLine::Heading { .. }) {
                headings.push(i);
            }
            if row.may_have_image {
                images.push(i);
            }
        }
        Self {
            document,
            rows,
            definitions,
            images,
            headings,
        }
    }

    fn project(&self, i: usize) -> ProjectedLine<'a> {
        let mut line = self.rows[i].project(self.document, i);
        if !self.definitions.is_empty() && self.rows[i].can_reference() && line.source.contains('[')
        {
            resolve_references(&mut line, &self.definitions);
        }
        line
    }
}

pub(super) fn complete(document: &Document) -> MarkdownProjection<'_> {
    let index = Index::new(document, blocks::index(document));
    let lines = (0..index.rows.len()).map(|i| index.project(i)).collect();
    MarkdownProjection { lines }
}

struct Cache<'a> {
    index: Index<'a>,
    lines: Vec<OnceLock<Box<ProjectedLine<'a>>>>,
    full: OnceLock<MarkdownProjection<'a>>,
}

impl<'a> Cache<'a> {
    fn new(document: &'a Document, rows: Vec<blocks::Row>) -> Self {
        let lines = (0..rows.len()).map(|_| OnceLock::new()).collect();
        Self {
            index: Index::new(document, rows),
            lines,
            full: OnceLock::new(),
        }
    }

    fn line(&self, i: usize) -> Option<&ProjectedLine<'a>> {
        if let Some(full) = self.full.get() {
            return full.line(i);
        }
        Some(
            self.lines
                .get(i)?
                .get_or_init(|| Box::new(self.index.project(i))),
        )
    }

    fn complete(&self) -> &MarkdownProjection<'a> {
        self.full.get_or_init(|| {
            let lines = self
                .lines
                .iter()
                .enumerate()
                .map(|(i, cell)| {
                    cell.get()
                        .map_or_else(|| self.index.project(i), |line| (**line).clone())
                })
                .collect();
            MarkdownProjection { lines }
        })
    }
}

// Only expose immutable results tied to the snapshot. The lazy slots themselves
// must stay private because they can store references into the owner.
self_cell::self_cell!(
    struct Snapshot {
        owner: Document,
        #[not_covariant]
        dependent: Cache,
    }
);

pub struct MarkdownIndex {
    snapshot: Snapshot,
    source_mode: bool,
}

impl std::fmt::Debug for MarkdownIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MarkdownIndex")
            .field("line_count", &self.line_count())
            .finish()
    }
}

impl MarkdownIndex {
    pub fn new(document: &Document, source_mode: bool) -> Self {
        let rows = if source_mode {
            vec![blocks::Row::literal(); document.line_count()]
        } else {
            blocks::index(document)
        };
        Self::from_rows(document, rows, source_mode)
    }

    fn from_rows(document: &Document, rows: Vec<blocks::Row>, source_mode: bool) -> Self {
        let snapshot = Snapshot::new(document.snapshot(), |owner| Cache::new(owner, rows));
        Self {
            snapshot,
            source_mode,
        }
    }

    pub(crate) fn matches_markdown(&self, document: &Document) -> bool {
        !self.source_mode && self.snapshot.borrow_owner().same_text(document)
    }

    /// Reuse unchanged block metadata. Borrowed inline results and reference
    /// destinations always come from the new snapshot, even for shifted rows.
    pub fn update(&mut self, document: &Document) {
        if self.snapshot.borrow_owner().same_text(document) {
            return;
        }
        if self.source_mode {
            *self = Self::new(document, true);
            return;
        }
        let (rows, _) = self.snapshot.with_dependent(|previous, cache| {
            blocks::repair(previous, &cache.index.rows, document)
        });
        *self = Self::from_rows(document, rows, false);
    }

    pub fn line_count(&self) -> usize {
        self.snapshot.borrow_owner().line_count()
    }

    pub fn line_kind(&self, index: usize) -> Option<MarkdownLine> {
        self.snapshot
            .with_dependent(|_, cache| cache.index.rows.get(index).map(blocks::Row::kind))
    }

    pub fn line(&self, index: usize) -> Option<&ProjectedLine<'_>> {
        self.snapshot.with_dependent(|_, cache| cache.line(index))
    }

    pub fn heading_lines(&self) -> impl Iterator<Item = &ProjectedLine<'_>> {
        let rows = self
            .snapshot
            .with_dependent(|_, cache| &cache.index.headings);
        rows.iter().filter_map(|&i| self.line(i))
    }

    pub fn line_at_offset(&self, offset: usize) -> Option<&ProjectedLine<'_>> {
        self.line(
            self.snapshot
                .borrow_owner()
                .line_index_at_offset(offset)
                .ok()?,
        )
    }

    /// Include the header and delimiter even if only a body row is visible.
    pub fn table_lines(&self, offset: usize) -> impl Iterator<Item = &ProjectedLine<'_>> {
        let rows = self.snapshot.with_dependent(|document, cache| {
            let i = document.line_index_at_offset(offset).ok()?;
            cache.index.rows.get(i)?.table_rows(i)
        });
        rows.unwrap_or_default().filter_map(|i| self.line(i))
    }

    pub(crate) fn formatting_ranges(
        &self,
        selection: TextRange,
    ) -> Result<impl Iterator<Item = TextRange> + '_, hanji_core::EditError> {
        let document = self.snapshot.borrow_owner();
        let first = document.line_index_at_offset(selection.start)?;
        let last = document.line_index_at_offset(selection.end)?;
        let rows = self.snapshot.with_dependent(|_, cache| &cache.index.rows);
        Ok((first..=last).filter_map(move |i| {
            if !rows.get(i)?.can_format_line() {
                return None;
            }
            let line = self.line(i)?;
            let start = selection
                .start
                .max(line.marker_range.map_or(line.range.start, |m| m.end));
            let end = selection.end.min(line.range.end);
            let text = document.text().get(start..end)?;
            if text.trim().is_empty() {
                return None;
            }
            Some(TextRange::new(
                start + text.len() - text.trim_start().len(),
                start + text.trim_end().len(),
            ))
        }))
    }

    fn marker_source(&self, offset: usize) -> Option<&str> {
        self.snapshot.with_dependent(|document, cache| {
            let i = document.line_index_at_offset(offset).ok()?;
            let row = cache.index.rows.get(i)?;
            row.allows_markers(document_line(document, i).1)
                .then_some(document.text())
        })
    }

    pub fn marker_autocomplete_edit(
        &self,
        range: &Range<usize>,
        new_text: &str,
    ) -> Option<(Range<usize>, String, Range<usize>)> {
        let text = self.snapshot.borrow_owner().text();
        if !range.is_empty()
            && matches!(new_text, "*" | "**" | "***" | "`" | "``" | "~" | "~~")
            && text.get(range.clone())?.contains('\n')
        {
            let selection = TextRange::new(range.start, range.end);
            let mut wrapped = String::with_capacity(range.len());
            let mut cursor = range.start;
            for part in self.formatting_ranges(selection).ok()? {
                wrapped.push_str(&text[cursor..part.start]);
                wrapped.push_str(new_text);
                wrapped.push_str(&text[part.start..part.end]);
                wrapped.push_str(new_text);
                cursor = part.end;
            }
            wrapped.push_str(&text[cursor..range.end]);
            let end = range.start + wrapped.len();
            return Some((range.clone(), wrapped, range.start..end));
        }
        crate::editing::marker_autocomplete_edit_in_row(
            self.marker_source(range.start)?,
            range,
            new_text,
        )
    }

    pub fn marker_skip_offset(&self, range: &Range<usize>, new_text: &str) -> Option<usize> {
        crate::editing::marker_skip_offset_in_row(self.marker_source(range.start)?, range, new_text)
    }

    pub fn empty_marker_pair_delete_backward_edit(
        &self,
        range: &Range<usize>,
    ) -> Option<(Range<usize>, String, Range<usize>)> {
        crate::editing::empty_marker_pair_delete_backward_edit_in_row(
            self.marker_source(range.start)?,
            range,
        )
    }

    pub fn list_indent_edit(
        &self,
        range: &Range<usize>,
        direction: crate::ListIndentDirection,
    ) -> Option<(Vec<hanji_core::TextEdit>, Range<usize>)> {
        crate::editing::indent_indexed(self.snapshot.borrow_owner(), self, range, direction)
    }

    pub fn renumber_list(
        &self,
        changed: TextRange,
        first: Option<u64>,
    ) -> Option<hanji_core::Transaction> {
        crate::editing::renumber_indexed(self.snapshot.borrow_owner(), self, changed, first)
    }

    pub fn table_edit(
        &self,
        offset: usize,
        action: crate::TableAction<'_>,
    ) -> Option<crate::TableChange> {
        crate::table_edit::edit_rows(
            self.snapshot.borrow_owner().text(),
            self.table_lines(offset).collect(),
            offset,
            action,
        )
    }

    pub fn image_lines(&self) -> impl Iterator<Item = &ProjectedLine<'_>> {
        let rows = self.snapshot.with_dependent(|_, cache| &cache.index.images);
        rows.iter().filter_map(|&i| self.line(i))
    }

    pub fn complete(&self) -> &MarkdownProjection<'_> {
        self.snapshot.with_dependent(|_, cache| cache.complete())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expanded(index: &MarkdownIndex) -> usize {
        index.snapshot.with_dependent(|_, cache| {
            assert!(cache.full.get().is_none());
            cache
                .lines
                .iter()
                .filter(|cell| cell.get().is_some())
                .count()
        })
    }

    #[test]
    fn formatting_reads_just_the_selection_and_rejects_stale_offsets() {
        use crate::MarkdownCommand;
        use hanji_core::Selection;
        let mut document = Document::new("top\n**middle**\nend");
        let index = MarkdownIndex::new(&document, false);
        document
            .set_selection(Selection::single(TextRange::new(6, 12)))
            .unwrap();
        index
            .execute_command(&mut document, MarkdownCommand::ToggleStrong)
            .unwrap();
        assert_eq!(document.text(), "top\nmiddle\nend");
        assert_eq!(expanded(&index), 1);
        index
            .execute_command(&mut document, MarkdownCommand::ToggleStrong)
            .unwrap();
        assert_eq!(document.text(), "top\n**middle**\nend");
    }

    #[test]
    fn table_and_heading_queries_skip_unrelated_rows() {
        let mut index = MarkdownIndex::new(&Document::new("title"), false);
        let source = format!(
            "# Intro\n{}\n| A | B |\n|---|---|\n| 1 | 2 |\n\n| Name |\n|---|\n| x |",
            "Paragraph with **style**\n".repeat(500)
        );
        let document = Document::new(&source);
        index.update(&document);
        let from = source.find("1 | 2").unwrap();
        assert_eq!(index.heading_lines().count(), 1);
        assert_eq!(expanded(&index), 1);
        assert_eq!(index.table_lines(from).count(), 3);
        let Some(crate::TableChange::Caret(to)) = index.table_edit(from, crate::TableAction::Next)
        else {
            panic!("expected a table caret move");
        };
        assert_eq!(&source[to..to + 1], "2");
        assert_eq!(expanded(&index), 4);
    }

    #[test]
    fn reading_one_line_does_not_expand_unrelated_inline_syntax() {
        let source = "Paragraph with **style** and [a link](doc.md)\n".repeat(10_000);
        let document = Document::new(source);
        let index = MarkdownIndex::new(&document, false);
        assert_eq!(index.line_kind(5000), Some(MarkdownLine::Paragraph));
        assert_eq!(index.image_lines().count(), 0);
        assert_eq!(expanded(&index), 0);
        let row = index.line(5000).unwrap();
        assert_eq!(row.visible_text(), "Paragraph with style and a link");
        assert!(std::ptr::eq(index.line(5000).unwrap(), row));
        assert!(index.line(index.line_count()).is_none());
        assert_eq!(expanded(&index), 1);
    }

    #[test]
    fn edits_match_a_fresh_parse_across_block_and_reference_boundaries() {
        let parts = [
            "",
            "text",
            "### Title",
            "```",
            "~~~rs",
            "~~~",
            "<!--",
            "-->",
            "<!-- -->",
            "| A | B |",
            "| - |",
            "| --- | --- |",
            "    literal",
            "![a][id]",
            "[id]: a.png",
            "[id]: b.png",
            "[site](page.md)",
            "📝 **notes**",
            "> - [x] item",
            "\r",
        ];
        let mut seed: usize = 77;
        let mut next = |limit| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 12) % limit
        };
        let mut lines = parts.to_vec();
        let mut index = MarkdownIndex::new(&Document::new(lines.join("\n")), false);
        for step in 0..500 {
            let start = next(lines.len());
            let end = (start + next(4)).min(lines.len());
            let count = next(4);
            lines.splice(start..end, (0..count).map(|_| parts[next(parts.len())]));
            if lines.is_empty() {
                lines.push("");
            }
            let document = Document::new(lines.join("\n"));
            index.update(&document);
            let expected = project_document(&document);
            assert_eq!(index.line_count(), expected.lines().len());
            for (i, line) in expected.lines().iter().enumerate() {
                assert_eq!(index.line_kind(i), Some(line.kind), "step {step}");
                assert_eq!(index.line(i), Some(line), "step {step}, row {i}");
            }
            assert_eq!(index.complete(), &expected);
        }
    }

    #[test]
    fn lazy_reads_and_full_projection_agree_on_reference_and_literal_blocks() {
        let document = Document::new(
            "![a][id]\n<!--\n![b](hidden.png)\n-->\n```md\n![c][id]\n```\n| A | B |\n| --- | --- |\n| x | ![](cell.png) |\n[id]: first.png\n[id]: second.png\n",
        );
        let index = MarkdownIndex::new(&document, false);
        let images: Vec<_> = index.image_lines().collect();
        assert_eq!(images.len(), 2);
        assert_eq!(images[0].reference_destination(2), Some("first.png"));
        assert_eq!(expanded(&index), 2);
        let fresh = project_document(&document);
        for i in (0..index.line_count()).rev() {
            assert_eq!(index.line(i), fresh.line(i));
        }
        assert_eq!(index.complete(), &fresh);
        let literal = MarkdownIndex::new(&document, true);
        assert_eq!(literal.image_lines().count(), 0);
        assert_eq!(literal.complete(), &project_source(&document));
    }
}
