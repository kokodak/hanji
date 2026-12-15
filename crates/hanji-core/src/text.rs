use std::sync::Arc;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextBuffer {
    text: Arc<String>,
    line_index: LineIndex,
}

impl TextBuffer {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let line_index = LineIndex::new(&text);

        Self {
            text: Arc::new(text),
            line_index,
        }
    }

    pub(crate) fn shared_text(&self) -> Arc<String> {
        self.text.clone()
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn line_count(&self) -> usize {
        self.line_index.line_count()
    }

    pub fn line_range(&self, line_index: usize) -> Option<TextRange> {
        let mut range = self.line_index.line_range(self.text.len(), line_index)?;
        if range.end < self.len()
            && range.end > range.start
            && self.text.as_bytes()[range.end - 1] == b'\r'
        {
            range.end -= 1;
        }
        Some(range)
    }

    // History may address a byte inside a newly joined grapheme. Only line
    // starts matter here. Invalid transactions never publish these bounds.
    pub(crate) fn touched_lines(&self, range: TextRange) -> std::ops::Range<usize> {
        let first = self.line_index.line_index_at_offset(range.start);
        let last = self.line_index.line_index_at_offset(range.end);
        first..last + 1
    }

    pub fn line_index_at_offset(&self, offset: usize) -> Result<usize, EditError> {
        self.validate_range(TextRange::caret(offset))?;
        Ok(self.line_index.line_index_at_offset(offset))
    }

    pub fn position_at_offset(&self, offset: usize) -> Result<TextPosition, EditError> {
        self.validate_range(TextRange::caret(offset))?;

        let line = self.line_index.line_index_at_offset(offset);
        let line_start = self
            .line_index
            .line_start(line)
            .ok_or(EditError::InvalidRange)?;
        let column = self.text[line_start..offset].graphemes(true).count();

        Ok(TextPosition::new(line, column))
    }

    pub fn offset_at_position(&self, position: TextPosition) -> Result<usize, EditError> {
        let line_range = self
            .line_range(position.line)
            .ok_or(EditError::InvalidRange)?;
        let line = &self.text[line_range.start..line_range.end];

        if position.column == 0 {
            return Ok(line_range.start);
        }

        for (column, (offset, _)) in line.grapheme_indices(true).enumerate() {
            if column == position.column {
                return Ok(line_range.start + offset);
            }
        }

        if position.column == line.graphemes(true).count() {
            return Ok(line_range.end);
        }

        Err(EditError::InvalidRange)
    }

    pub fn slice(&self, range: TextRange) -> Result<&str, EditError> {
        self.validate_range(range)?;
        Ok(&self.text[range.start..range.end])
    }

    pub fn previous_grapheme_offset(&self, offset: usize) -> Result<Option<usize>, EditError> {
        self.validate_range(TextRange::caret(offset))?;
        Ok(previous_grapheme_offset(&self.text, offset))
    }

    pub fn next_grapheme_offset(&self, offset: usize) -> Result<Option<usize>, EditError> {
        self.validate_range(TextRange::caret(offset))?;
        Ok(next_grapheme_offset(&self.text, offset))
    }

    pub fn previous_word_offset(&self, offset: usize) -> Result<Option<usize>, EditError> {
        self.validate_range(TextRange::caret(offset))?;
        Ok(previous_word_offset(&self.text, offset))
    }

    pub fn next_word_offset(&self, offset: usize) -> Result<Option<usize>, EditError> {
        self.validate_range(TextRange::caret(offset))?;
        Ok(next_word_offset(&self.text, offset))
    }

    pub fn word_range_at_offset(&self, offset: usize) -> Result<Option<TextRange>, EditError> {
        self.validate_range(TextRange::caret(offset))?;
        Ok(word_range_at_offset(&self.text, offset))
    }

    pub fn nearest_grapheme_offset(&self, offset: usize) -> Result<usize, EditError> {
        if offset > self.text.len() {
            return Err(EditError::InvalidRange);
        }

        Ok(nearest_grapheme_offset(&self.text, offset))
    }

    pub(crate) fn edited(&self, edits: &[TextEdit]) -> Result<Self, EditError> {
        let mut next = self.clone();
        next.apply_edits(edits)?;
        Ok(next)
    }

    pub fn apply_edits(&mut self, edits: &[TextEdit]) -> Result<(), EditError> {
        if edits.is_empty() {
            return Ok(());
        }
        if let [edit] = edits {
            self.validate_range(edit.range)?;
            self.replace_validated(edit);
            return Ok(());
        }
        validate_edits(&self.text, edits)?;
        let mut edits = edits.to_vec();
        edits.sort_by_key(|edit| edit.range.start);

        let text = Arc::make_mut(&mut self.text);
        for edit in edits.into_iter().rev() {
            text.replace_range(edit.range.start..edit.range.end, &edit.text);
        }

        self.rebuild_line_index();

        Ok(())
    }

    /// Keep only the removed bytes until the resulting selection is known to
    /// be valid. Rolling back can cross a newly formed grapheme boundary.
    pub(crate) fn replace_checked(
        &mut self,
        edit: &TextEdit,
        selection: &crate::Selection,
    ) -> Result<TextEdit, EditError> {
        let removed = self.slice(edit.range)?;
        let inverse = TextEdit::replace(
            TextRange::new(edit.range.start, edit.range.start + edit.text.len()),
            removed,
        );
        let shared = (Arc::strong_count(&self.text) > 1).then(|| self.text.clone());
        self.replace_validated(edit);
        if let Err(error) = selection.validate_for_buffer(self) {
            if let Some(original) = shared {
                self.text = original;
                self.line_index.replace(&inverse);
            } else {
                self.replace_validated(&inverse);
            }
            return Err(error);
        }
        Ok(inverse)
    }

    // History can restore bytes inside a grapheme formed by a validated edit.
    // Such a boundary is valid UTF-8 but cannot be selected by the user.
    pub(crate) fn replace_validated(&mut self, edit: &TextEdit) {
        self.line_index.replace(edit);
        if let Some(text) = Arc::get_mut(&mut self.text) {
            // Keep growth bounded without reallocating for each keystroke.
            let growth = edit.text.len().saturating_sub(edit.range.len());
            if growth > text.capacity() - text.len() {
                text.reserve_exact(growth.max(text.len().min(64 * 1024)));
            }
            text.replace_range(edit.range.start..edit.range.end, &edit.text);
        } else {
            // A saved baseline or another reader needs the original bytes.
            // Copy each side once, directly to its position after the edit.
            let len = self.len() - edit.range.len() + edit.text.len();
            let mut next = String::with_capacity(len + len.min(4096));
            next.push_str(&self.text[..edit.range.start]);
            next.push_str(&edit.text);
            next.push_str(&self.text[edit.range.end..]);
            self.text = Arc::new(next);
        }
    }

    pub fn validate_range(&self, range: TextRange) -> Result<(), EditError> {
        validate_range(&self.text, range)
    }

    pub fn replace_all(&mut self, text: impl Into<String>) {
        self.text = Arc::new(text.into());
        self.rebuild_line_index();
    }

    fn rebuild_line_index(&mut self) {
        self.line_index = LineIndex::new(&self.text);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextRange {
    pub start: usize,
    pub end: usize,
}

impl TextRange {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub fn caret(offset: usize) -> Self {
        Self {
            start: offset,
            end: offset,
        }
    }

    pub fn len(self) -> usize {
        self.end - self.start
    }

    pub fn is_empty(self) -> bool {
        self.start == self.end
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextPosition {
    pub line: usize,
    pub column: usize,
}

impl TextPosition {
    pub fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub range: TextRange,
    pub text: String,
}

impl TextEdit {
    pub fn insert(offset: usize, text: impl Into<String>) -> Self {
        Self {
            range: TextRange::caret(offset),
            text: text.into(),
        }
    }

    pub fn replace(range: TextRange, text: impl Into<String>) -> Self {
        Self {
            range,
            text: text.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditError {
    EmptySelection,
    InvalidBoundary,
    InvalidRange,
    OverlappingEdits,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LineIndex {
    line_starts: Vec<usize>,
}

impl LineIndex {
    fn replace(&mut self, edit: &TextEdit) {
        let start = edit.range.start;
        let first = self.line_starts.partition_point(|&s| s <= start);
        let last = self.line_starts.partition_point(|&s| s <= edit.range.end);
        if edit.text.len() != edit.range.len() {
            for offset in &mut self.line_starts[last..] {
                *offset = *offset - edit.range.len() + edit.text.len();
            }
        }
        let new_starts = edit.text.match_indices('\n').map(|(i, _)| start + i + 1);
        self.line_starts.splice(first..last, new_starts);
    }

    fn new(text: &str) -> Self {
        let mut line_starts = vec![0];

        for (offset, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                line_starts.push(offset + 1);
            }
        }

        Self { line_starts }
    }

    fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    fn line_range(&self, text_len: usize, line_index: usize) -> Option<TextRange> {
        let start = *self.line_starts.get(line_index)?;
        let end = self
            .line_starts
            .get(line_index + 1)
            .map(|next_start| next_start - 1)
            .unwrap_or(text_len);

        Some(TextRange::new(start, end))
    }

    fn line_index_at_offset(&self, offset: usize) -> usize {
        self.line_starts.partition_point(|start| *start <= offset) - 1
    }

    fn line_start(&self, line_index: usize) -> Option<usize> {
        self.line_starts.get(line_index).copied()
    }
}

fn validate_edits(text: &str, edits: &[TextEdit]) -> Result<(), EditError> {
    let mut ranges: Vec<TextRange> = edits.iter().map(|edit| edit.range).collect();

    for range in &ranges {
        validate_range(text, *range)?;
    }

    ranges.sort_by_key(|range| range.start);

    for pair in ranges.windows(2) {
        if pair[1].start < pair[0].end {
            return Err(EditError::OverlappingEdits);
        }
    }

    Ok(())
}

fn validate_range(text: &str, range: TextRange) -> Result<(), EditError> {
    if range.start > range.end || range.end > text.len() {
        return Err(EditError::InvalidRange);
    }

    if !text.is_char_boundary(range.start) || !text.is_char_boundary(range.end) {
        return Err(EditError::InvalidBoundary);
    }

    if !is_grapheme_boundary(text, range.start) || !is_grapheme_boundary(text, range.end) {
        return Err(EditError::InvalidBoundary);
    }

    Ok(())
}

fn is_grapheme_boundary(text: &str, offset: usize) -> bool {
    GraphemeCursor::new(offset, text.len(), true)
        .is_boundary(text, 0)
        .unwrap_or(false)
}

fn previous_grapheme_offset(text: &str, offset: usize) -> Option<usize> {
    if offset == 0 {
        return None;
    }

    text[..offset]
        .grapheme_indices(true)
        .next_back()
        .map(|(offset, _)| offset)
}

fn next_grapheme_offset(text: &str, offset: usize) -> Option<usize> {
    if offset >= text.len() {
        return None;
    }

    text[offset..]
        .grapheme_indices(true)
        .nth(1)
        .map(|(next_offset, _)| offset + next_offset)
        .or(Some(text.len()))
}

fn previous_word_offset(text: &str, offset: usize) -> Option<usize> {
    if offset == 0 {
        return None;
    }

    let mut cursor = offset;
    while let Some((start, grapheme)) = previous_grapheme(text, cursor) {
        if is_word_grapheme(grapheme) {
            break;
        }
        cursor = start;
    }

    while let Some((start, grapheme)) = previous_grapheme(text, cursor) {
        if !is_word_grapheme(grapheme) {
            break;
        }
        cursor = start;
    }

    Some(cursor)
}

fn next_word_offset(text: &str, offset: usize) -> Option<usize> {
    if offset >= text.len() {
        return None;
    }

    let mut cursor = offset;
    while let Some((start, grapheme)) = current_grapheme(text, cursor) {
        if is_word_grapheme(grapheme) {
            break;
        }
        cursor = start + grapheme.len();
    }

    while let Some((start, grapheme)) = current_grapheme(text, cursor) {
        if !is_word_grapheme(grapheme) {
            break;
        }
        cursor = start + grapheme.len();
    }

    Some(cursor)
}

fn word_range_at_offset(text: &str, offset: usize) -> Option<TextRange> {
    let (mut start, mut end) = current_grapheme(text, offset)
        .filter(|(_, grapheme)| is_word_grapheme(grapheme))
        .map(|(start, grapheme)| (start, start + grapheme.len()))
        .or_else(|| {
            previous_grapheme(text, offset)
                .filter(|(_, grapheme)| is_word_grapheme(grapheme))
                .map(|(start, grapheme)| (start, start + grapheme.len()))
        })?;

    while let Some((previous_start, grapheme)) = previous_grapheme(text, start) {
        if !is_word_grapheme(grapheme) {
            break;
        }

        start = previous_start;
    }

    while let Some((current_start, grapheme)) = current_grapheme(text, end) {
        if current_start != end || !is_word_grapheme(grapheme) {
            break;
        }

        end += grapheme.len();
    }

    Some(TextRange::new(start, end))
}

fn previous_grapheme(text: &str, offset: usize) -> Option<(usize, &str)> {
    text[..offset].grapheme_indices(true).next_back()
}

fn current_grapheme(text: &str, offset: usize) -> Option<(usize, &str)> {
    text[offset..]
        .grapheme_indices(true)
        .next()
        .map(|(relative_offset, grapheme)| (offset + relative_offset, grapheme))
}

fn is_word_grapheme(grapheme: &str) -> bool {
    grapheme
        .chars()
        .any(|character| character == '_' || character.is_alphanumeric())
}

fn nearest_grapheme_offset(text: &str, offset: usize) -> usize {
    if offset >= text.len() {
        return text.len();
    }

    let mut pos = offset;
    while !text.is_char_boundary(pos) {
        pos -= 1;
    }
    if pos == offset && is_grapheme_boundary(text, pos) {
        return pos;
    }
    let mut cursor = GraphemeCursor::new(pos, text.len(), true);
    let previous = if is_grapheme_boundary(text, pos) {
        pos
    } else {
        cursor.prev_boundary(text, 0).ok().flatten().unwrap_or(0)
    };
    let next = next_grapheme_offset(text, previous).unwrap_or(text.len());
    nearest_boundary(previous, next, offset)
}

fn nearest_boundary(previous: usize, next: usize, offset: usize) -> usize {
    if offset - previous <= next - offset {
        previous
    } else {
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_index_matches_rebuild_for_every_ascii_edit() {
        let source = "a\r\nb\ncd\n";
        for start in 0..=source.len() {
            for end in start..=source.len() {
                for value in ["", "x", "\n", "ab\r\n\n"] {
                    let mut text = TextBuffer::new(source);
                    let edits = [TextEdit::replace(TextRange::new(start, end), value)];
                    let snapshot = text.edited(&edits);
                    let result = text.apply_edits(&edits);
                    assert_eq!(snapshot.as_ref(), result.as_ref().map(|_| &text));
                    if result.is_ok() {
                        assert_eq!(text, TextBuffer::new(text.as_str()));
                    }
                }
            }
        }
    }

    #[test]
    fn cursor_matches_unicode_segmentation_at_all_offsets() {
        let text = "a\u{301} 👩‍💻 🇫🇷 🏳️‍🌈 \r\n \u{1100}\u{1161}!";
        let boundaries: Vec<_> = text
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain([text.len()])
            .collect();
        for i in 0..=text.len() {
            let nearest = boundaries.iter().min_by_key(|b| b.abs_diff(i)).unwrap();
            assert_eq!(nearest_grapheme_offset(text, i), *nearest);
            if text.is_char_boundary(i) {
                assert_eq!(is_grapheme_boundary(text, i), boundaries.contains(&i));
            }
        }
    }

    #[test]
    fn crlf_is_one_boundary_and_neither_byte_is_line_content() {
        let buffer = TextBuffer::new("one\r\n\r\ntwo");
        assert_eq!(buffer.line_range(0), Some(TextRange::new(0, 3)));
        assert_eq!(buffer.line_range(1), Some(TextRange::caret(5)));
        assert_eq!(buffer.next_grapheme_offset(3), Ok(Some(5)));
        assert_eq!(buffer.previous_grapheme_offset(5), Ok(Some(3)));
    }

    #[test]
    fn reports_line_ranges_without_newlines() {
        let buffer = TextBuffer::new("one\ntwo\nthree");

        assert_eq!(buffer.line_count(), 3);
        assert_eq!(buffer.line_range(0), Some(TextRange::new(0, 3)));
        assert_eq!(buffer.line_range(1), Some(TextRange::new(4, 7)));
        assert_eq!(buffer.line_range(2), Some(TextRange::new(8, 13)));
        assert_eq!(buffer.line_range(3), None);
    }

    #[test]
    fn reports_empty_trailing_line() {
        let buffer = TextBuffer::new("one\n");

        assert_eq!(buffer.line_count(), 2);
        assert_eq!(buffer.line_range(0), Some(TextRange::new(0, 3)));
        assert_eq!(buffer.line_range(1), Some(TextRange::new(4, 4)));
        assert_eq!(buffer.line_index_at_offset(4), Ok(1));
    }

    #[test]
    fn finds_line_index_for_mixed_utf8_offsets() {
        let buffer = TextBuffer::new("안녕 abc\n\ndfg");

        assert_eq!(buffer.line_index_at_offset(0), Ok(0));
        assert_eq!(buffer.line_index_at_offset("안녕 abc".len()), Ok(0));
        assert_eq!(buffer.line_index_at_offset("안녕 abc\n".len()), Ok(1));
        assert_eq!(buffer.line_index_at_offset("안녕 abc\n\n".len()), Ok(2));
        assert_eq!(buffer.line_index_at_offset("안녕 abc\n\ndfg".len()), Ok(2));
    }

    #[test]
    fn rejects_line_index_lookup_inside_utf8_character() {
        let buffer = TextBuffer::new("한지");

        assert_eq!(
            buffer.line_index_at_offset(1),
            Err(EditError::InvalidBoundary)
        );
    }

    #[test]
    fn rebuilds_line_index_after_edits() {
        let mut buffer = TextBuffer::new("one");

        buffer.apply_edits(&[TextEdit::insert(3, "\ntwo")]).unwrap();

        assert_eq!(buffer.line_count(), 2);
        assert_eq!(buffer.line_range(1), Some(TextRange::new(4, 7)));
    }

    #[test]
    fn converts_offsets_to_grapheme_positions() {
        let buffer = TextBuffer::new("안녕 abc\n\ndfg");

        assert_eq!(buffer.position_at_offset(0), Ok(TextPosition::new(0, 0)));
        assert_eq!(
            buffer.position_at_offset("안".len()),
            Ok(TextPosition::new(0, 1))
        );
        assert_eq!(
            buffer.position_at_offset("안녕 abc".len()),
            Ok(TextPosition::new(0, 6))
        );
        assert_eq!(
            buffer.position_at_offset("안녕 abc\n".len()),
            Ok(TextPosition::new(1, 0))
        );
        assert_eq!(
            buffer.position_at_offset("안녕 abc\n\nd".len()),
            Ok(TextPosition::new(2, 1))
        );
    }

    #[test]
    fn converts_grapheme_positions_to_offsets() {
        let buffer = TextBuffer::new("안녕 abc\n\ndfg");

        assert_eq!(buffer.offset_at_position(TextPosition::new(0, 0)), Ok(0));
        assert_eq!(
            buffer.offset_at_position(TextPosition::new(0, 1)),
            Ok("안".len())
        );
        assert_eq!(
            buffer.offset_at_position(TextPosition::new(0, 6)),
            Ok("안녕 abc".len())
        );
        assert_eq!(
            buffer.offset_at_position(TextPosition::new(1, 0)),
            Ok("안녕 abc\n".len())
        );
        assert_eq!(
            buffer.offset_at_position(TextPosition::new(2, 3)),
            Ok("안녕 abc\n\ndfg".len())
        );
    }

    #[test]
    fn rejects_positions_outside_existing_lines() {
        let buffer = TextBuffer::new("Hanji");

        assert_eq!(
            buffer.offset_at_position(TextPosition::new(1, 0)),
            Err(EditError::InvalidRange)
        );
        assert_eq!(
            buffer.offset_at_position(TextPosition::new(0, 6)),
            Err(EditError::InvalidRange)
        );
    }

    #[test]
    fn rejects_position_lookup_inside_utf8_character() {
        let buffer = TextBuffer::new("한지");

        assert_eq!(
            buffer.position_at_offset(1),
            Err(EditError::InvalidBoundary)
        );
    }

    #[test]
    fn rejects_position_lookup_inside_grapheme_cluster() {
        let buffer = TextBuffer::new("🇰🇷");

        assert_eq!(
            buffer.position_at_offset("🇰".len()),
            Err(EditError::InvalidBoundary)
        );
        assert_eq!(
            buffer.line_index_at_offset("🇰".len()),
            Err(EditError::InvalidBoundary)
        );
    }

    #[test]
    fn treats_flag_emoji_as_one_text_position() {
        let buffer = TextBuffer::new("A🇰🇷B");
        let after_flag = "A🇰🇷".len();

        assert_eq!(
            buffer.position_at_offset(after_flag),
            Ok(TextPosition::new(0, 2))
        );
        assert_eq!(
            buffer.offset_at_position(TextPosition::new(0, 2)),
            Ok(after_flag)
        );
    }

    #[test]
    fn finds_adjacent_grapheme_offsets() {
        let buffer = TextBuffer::new("A🇰🇷B");
        let before_flag = "A".len();
        let after_flag = "A🇰🇷".len();

        assert_eq!(
            buffer.previous_grapheme_offset(after_flag),
            Ok(Some(before_flag))
        );
        assert_eq!(
            buffer.next_grapheme_offset(before_flag),
            Ok(Some(after_flag))
        );
    }

    #[test]
    fn finds_word_offsets_across_punctuation() {
        let buffer = TextBuffer::new("Capture **thought** with `code`.");

        assert_eq!(
            buffer.previous_word_offset("Capture **thought**".len()),
            Ok(Some("Capture **".len()))
        );
        assert_eq!(
            buffer.previous_word_offset("Capture **thought** with".len()),
            Ok(Some("Capture **thought** ".len()))
        );
        assert_eq!(
            buffer.next_word_offset("Capture ".len()),
            Ok(Some("Capture **thought".len()))
        );
        assert_eq!(
            buffer.next_word_offset("Capture **thought** ".len()),
            Ok(Some("Capture **thought** with".len()))
        );
        assert_eq!(
            buffer.next_word_offset("Capture **thought** with `".len()),
            Ok(Some("Capture **thought** with `code".len()))
        );
    }

    #[test]
    fn finds_word_offsets_without_splitting_graphemes() {
        let buffer = TextBuffer::new("A🇰🇷B");
        let after_a = "A".len();
        let after_flag = "A🇰🇷".len();
        let end = "A🇰🇷B".len();

        assert_eq!(buffer.next_word_offset(0), Ok(Some(after_a)));
        assert_eq!(buffer.next_word_offset(after_a), Ok(Some(end)));
        assert_eq!(buffer.previous_word_offset(end), Ok(Some(after_flag)));
        assert_eq!(buffer.previous_word_offset(after_flag), Ok(Some(0)));
    }

    #[test]
    fn finds_word_range_at_offsets() {
        let buffer = TextBuffer::new("Capture **thought** with 한지_note");

        assert_eq!(
            buffer.word_range_at_offset("Capture **tho".len()),
            Ok(Some(TextRange::new(
                "Capture **".len(),
                "Capture **thought".len()
            )))
        );
        assert_eq!(
            buffer.word_range_at_offset("Capture **thought".len()),
            Ok(Some(TextRange::new(
                "Capture **".len(),
                "Capture **thought".len()
            )))
        );
        assert_eq!(
            buffer.word_range_at_offset("Capture **".len()),
            Ok(Some(TextRange::new(
                "Capture **".len(),
                "Capture **thought".len()
            )))
        );
        assert_eq!(buffer.word_range_at_offset("Capture ".len()), Ok(None));
        assert_eq!(
            buffer.word_range_at_offset("Capture **thought** with 한지".len()),
            Ok(Some(TextRange::new(
                "Capture **thought** with ".len(),
                "Capture **thought** with 한지_note".len()
            )))
        );
    }

    #[test]
    fn snaps_offsets_to_nearest_grapheme_boundary() {
        let buffer = TextBuffer::new("A🇰🇷B");
        let before_flag = "A".len();
        let middle_of_flag = "A🇰".len();
        let after_flag = "A🇰🇷".len();

        assert_eq!(
            buffer.nearest_grapheme_offset(middle_of_flag),
            Ok(before_flag)
        );
        assert_eq!(
            buffer.nearest_grapheme_offset(middle_of_flag + 1),
            Ok(after_flag)
        );
        assert_eq!(
            buffer.nearest_grapheme_offset("A🇰🇷B".len() + 1),
            Err(EditError::InvalidRange)
        );
    }

    #[test]
    fn rejects_edits_inside_grapheme_cluster() {
        let mut buffer = TextBuffer::new("A🇰🇷B");
        let middle_of_flag = "A🇰".len();

        let error = buffer
            .apply_edits(&[TextEdit::insert(middle_of_flag, "x")])
            .unwrap_err();

        assert_eq!(error, EditError::InvalidBoundary);
        assert_eq!(buffer.as_str(), "A🇰🇷B");
    }

    #[test]
    fn applies_multiple_edits_against_original_offsets() {
        let mut buffer = TextBuffer::new("alpha beta gamma");

        buffer
            .apply_edits(&[
                TextEdit::replace(TextRange::new(0, 5), "one"),
                TextEdit::replace(TextRange::new(11, 16), "three"),
            ])
            .unwrap();

        assert_eq!(buffer.as_str(), "one beta three");
    }

    #[test]
    fn rejects_overlapping_edits() {
        let mut buffer = TextBuffer::new("Hanji");

        let error = buffer
            .apply_edits(&[
                TextEdit::replace(TextRange::new(0, 3), "A"),
                TextEdit::replace(TextRange::new(2, 5), "B"),
            ])
            .unwrap_err();

        assert_eq!(error, EditError::OverlappingEdits);
        assert_eq!(buffer.as_str(), "Hanji");
    }
}
