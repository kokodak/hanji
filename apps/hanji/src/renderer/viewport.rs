//! Keep exact layouts around the viewport and a cheap prefix sum for distant jumps.

use super::{
    LINE_HEIGHT, MarkdownLine, MarkdownTableLine, MeasuredLineLayout, Pixels, ProjectedLine, Rc,
    TABLE_MIN_ROW_HEIGHT, TextRange, TextStyle, line_presentation, px,
};

#[derive(Default)]
pub(crate) struct LayoutCache {
    style: Option<TextStyle>,
    width: Pixels,
    source_mode: bool,
    revision: u64,
    // The sentinel after the last row holds the full scroll extent.
    offsets: Vec<f32>,
    first: usize,
    rows: Vec<Rc<MeasuredLineLayout>>,
    selection: Option<TextRange>,
    pub(crate) reveal: Option<usize>,
}

impl LayoutCache {
    pub(super) fn previous_width(&self) -> Option<Pixels> {
        (self.width > px(0.)).then_some(self.width)
    }

    pub(crate) fn row_top(&self, index: usize) -> Option<Pixels> {
        self.offsets.get(index).copied().map(px)
    }

    pub(super) fn prepare(
        &mut self,
        document: &hanji_editor::Editor,
        revision: u64,
        width: Pixels,
        style: &TextStyle,
    ) {
        let source_mode = document.source_mode();
        let reflow = self.width != width
            || self.source_mode != source_mode
            || self.style.as_ref() != Some(style);
        if reflow {
            self.offsets.clear();
            self.offsets.push(0.);
            self.width = width;
            self.style = Some(style.clone());
            self.source_mode = source_mode;
        }
        if reflow || revision != self.revision {
            self.revision = revision;
            self.rows.clear();
            // Old heights are useful estimates across edits. Only visible rows
            // are authoritative, even after a large paste or a deletion.
            self.offsets.truncate(document.line_count() + 1);
            let mut top = self.height();
            let index = document.projection_index();
            for i in self.offsets.len() - 1..document.line_count() {
                let kind = index.line_kind(i).expect("indexed row");
                let len = document.line_range(i).expect("source row").len();
                top += estimated_height(kind, len, f32::from(width));
                self.offsets.push(top);
            }
        }
    }

    pub(super) fn height(&self) -> f32 {
        self.offsets.last().copied().unwrap_or_default()
    }

    pub(super) fn anchor(&self, scroll: f32) -> Option<(usize, f32)> {
        if self.reveal.is_some() || scroll <= 0. || scroll >= self.height() {
            return None;
        }
        let index = self
            .offsets
            .partition_point(|y| *y <= scroll)
            .saturating_sub(1);
        Some((index, self.offsets[index]))
    }

    pub(super) fn window(&self, scroll: f32, span: f32) -> (usize, f32, f32) {
        let span = span.max(LINE_HEIGHT);
        let mut top = scroll.clamp(0., (self.height() - span).max(0.));
        if let Some(row) = self.reveal.and_then(|i| self.offsets.get(i))
            && (*row < top || *row > top + span)
        {
            top = (*row - span / 2.).max(0.);
        }
        // Keep surrounding rows available for arrow keys, drag selection and scrolling.
        let first = self
            .offsets
            .partition_point(|y| *y <= top - span)
            .saturating_sub(1)
            .min(self.offsets.len().saturating_sub(2));
        (first, self.offsets[first], top + 2. * span)
    }

    pub(super) fn lookup(
        &self,
        index: usize,
        line: &ProjectedLine<'_>,
        selection: TextRange,
    ) -> Option<Rc<MeasuredLineLayout>> {
        let row = self.rows.get(index.checked_sub(self.first)?)?;
        let range = line.code_block_range.unwrap_or(line.range);
        let affects = |s: TextRange| s.start <= range.end && range.start <= s.end;
        if self.selection != Some(selection)
            && (affects(selection) || self.selection.is_some_and(affects))
        {
            return None;
        }
        // Images can load asynchronously or change preview width during a drag.
        if line
            .inlines
            .iter()
            .any(|inline| matches!(inline.kind, hanji_markdown::MarkdownInline::Image { .. }))
        {
            return None;
        }
        Some(row.clone())
    }

    pub(super) fn store(
        &mut self,
        first: usize,
        rows: &[Rc<MeasuredLineLayout>],
        selection: TextRange,
    ) {
        self.first = first;
        self.rows.clear();
        self.rows.extend_from_slice(rows);
        self.selection = Some(selection);
        let last = first + rows.len();
        let old_end = self.offsets[last];
        for (i, row) in rows.iter().enumerate() {
            self.offsets[first + i + 1] = self.offsets[first + i] + row.height();
        }
        let delta = self.offsets[last] - old_end;
        if delta != 0. {
            for y in &mut self.offsets[last + 1..] {
                *y += delta;
            }
        }
    }
}

fn estimated_height(kind: MarkdownLine, len: usize, width: f32) -> f32 {
    match kind {
        MarkdownLine::Table {
            role: MarkdownTableLine::Delimiter,
        } => 0.,
        MarkdownLine::Table { .. } => TABLE_MIN_ROW_HEIGHT,
        _ => {
            let style = line_presentation(kind);
            let rows = (len as f32 * style.font_size * 0.55 / width.max(1.)).ceil();
            style.line_height * rows.max(1.)
        }
    }
}
