use crate::{EditError, Selection, TextBuffer, TextEdit, TextPosition, TextRange, Transaction};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    buffer: Arc<TextBuffer>,
    selection: Selection,
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
}

impl Document {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            buffer: Arc::new(TextBuffer::new(text)),
            selection: Selection::caret(0),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// Share the immutable buffer without retaining editor history.
    pub fn snapshot(&self) -> Self {
        Self {
            buffer: self.buffer.clone(),
            selection: self.selection.clone(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn same_text(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.buffer, &other.buffer) || self.text() == other.text()
    }

    pub fn text(&self) -> &str {
        self.buffer.as_str()
    }

    pub fn len(&self) -> usize {
        self.buffer.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    pub fn line_count(&self) -> usize {
        self.buffer.line_count()
    }

    pub fn line_range(&self, line_index: usize) -> Option<TextRange> {
        self.buffer.line_range(line_index)
    }

    pub fn line_index_at_offset(&self, offset: usize) -> Result<usize, EditError> {
        self.buffer.line_index_at_offset(offset)
    }

    pub fn position_at_offset(&self, offset: usize) -> Result<TextPosition, EditError> {
        self.buffer.position_at_offset(offset)
    }

    pub fn offset_at_position(&self, position: TextPosition) -> Result<usize, EditError> {
        self.buffer.offset_at_position(position)
    }

    pub fn previous_grapheme_offset(&self, offset: usize) -> Result<Option<usize>, EditError> {
        self.buffer.previous_grapheme_offset(offset)
    }

    pub fn next_grapheme_offset(&self, offset: usize) -> Result<Option<usize>, EditError> {
        self.buffer.next_grapheme_offset(offset)
    }

    pub fn previous_word_offset(&self, offset: usize) -> Result<Option<usize>, EditError> {
        self.buffer.previous_word_offset(offset)
    }

    pub fn next_word_offset(&self, offset: usize) -> Result<Option<usize>, EditError> {
        self.buffer.next_word_offset(offset)
    }

    pub fn word_range_at_offset(&self, offset: usize) -> Result<Option<TextRange>, EditError> {
        self.buffer.word_range_at_offset(offset)
    }

    pub fn nearest_grapheme_offset(&self, offset: usize) -> Result<usize, EditError> {
        self.buffer.nearest_grapheme_offset(offset)
    }

    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    pub fn validate_range(&self, range: TextRange) -> Result<(), EditError> {
        self.buffer.validate_range(range)
    }

    pub fn set_selection(&mut self, selection: Selection) -> Result<(), EditError> {
        selection.validate_for_buffer(&self.buffer)?;
        self.selection = selection;
        Ok(())
    }

    pub fn replace_all(&mut self, text: impl Into<String>) {
        self.buffer = Arc::new(TextBuffer::new(text));
        self.selection = Selection::caret(0);
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub fn apply(&mut self, transaction: Transaction) -> Result<DocumentChange, EditError> {
        self.apply_grouped(transaction, false)?;
        Ok(DocumentChange::Applied)
    }

    /// Continue a logical edit, retaining the original undo boundary.
    /// Returns false if the group canceled itself and no longer has an undo entry.
    pub fn apply_grouped(
        &mut self,
        transaction: Transaction,
        join: bool,
    ) -> Result<bool, EditError> {
        let (edits, selection_after) = transaction.into_parts();
        let mut after_text = self.buffer.clone();

        Arc::make_mut(&mut after_text).apply_edits(&edits)?;

        let selection_after = selection_after.unwrap_or_else(|| self.selection.clone());
        selection_after.validate_for_buffer(&after_text)?;

        let before_text = std::mem::replace(&mut self.buffer, after_text);
        let before_selection = std::mem::replace(&mut self.selection, selection_after);
        if join
            && self.redo_stack.is_empty()
            && let Some(entry) = self.undo_stack.last_mut()
        {
            entry.record(&edits, before_text.as_str(), self.buffer.len());
            entry.after_selection = self.selection.clone();
            if entry.is_canceled(self.buffer.as_str()) {
                self.undo_stack.pop();
                return Ok(false);
            }
            return Ok(true);
        }
        let mut entry = HistoryEntry {
            inverse: TextEdit::insert(0, ""),
            before_selection,
            after_selection: self.selection.clone(),
        };
        entry.record(&edits, before_text.as_str(), self.buffer.len());
        self.undo_stack.push(entry);
        self.redo_stack.clear();
        Ok(true)
    }

    pub fn undo(&mut self) -> Option<DocumentChange> {
        let mut entry = self.undo_stack.pop()?;

        entry.reverse(Arc::make_mut(&mut self.buffer));
        self.selection = entry.before_selection.clone();
        self.redo_stack.push(entry);

        Some(DocumentChange::Undone)
    }

    pub fn redo(&mut self) -> Option<DocumentChange> {
        let mut entry = self.redo_stack.pop()?;

        entry.reverse(Arc::make_mut(&mut self.buffer));
        self.selection = entry.after_selection.clone();
        self.undo_stack.push(entry);

        Some(DocumentChange::Redone)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentChange {
    Applied,
    Undone,
    Redone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HistoryEntry {
    inverse: TextEdit,
    before_selection: Selection,
    after_selection: Selection,
}

impl HistoryEntry {
    fn record(&mut self, edits: &[TextEdit], before: &str, after_len: usize) {
        let Some(changed) = edits
            .iter()
            .map(|edit| edit.range)
            .reduce(|a, b| TextRange::new(a.start.min(b.start), a.end.max(b.end)))
        else {
            return;
        };
        // The previous inverse already holds the original bytes inside its range.
        // Only the edges newly covered by this transaction need to be saved.
        let edit = &mut self.inverse;
        if edit.range.is_empty() && edit.text.is_empty() {
            edit.range = TextRange::caret(changed.start);
        }
        if changed.start < edit.range.start {
            edit.text
                .insert_str(0, &before[changed.start..edit.range.start]);
            edit.range.start = changed.start;
        }
        if changed.end > edit.range.end {
            edit.text.push_str(&before[edit.range.end..changed.end]);
            edit.range.end = changed.end;
        }
        let unchanged_suffix = before.len() - edit.range.end;
        edit.range.end = after_len - unchanged_suffix;
    }

    fn is_canceled(&self, current: &str) -> bool {
        let edit = &self.inverse;
        self.before_selection == self.after_selection
            && current[edit.range.start..edit.range.end] == edit.text
    }

    fn reverse(&mut self, buffer: &mut TextBuffer) {
        let edit = &mut self.inverse;
        let replaced = buffer.as_str()[edit.range.start..edit.range.end].to_owned();
        buffer.replace_validated(edit);
        edit.range.end = edit.range.start + edit.text.len();
        edit.text = replaced;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TextRange;

    #[test]
    fn applies_insert_transaction_and_moves_selection() {
        let mut document = Document::new("Hanji");

        let change = document.apply(Transaction::insert(5, " notes")).unwrap();

        assert_eq!(change, DocumentChange::Applied);
        assert_eq!(document.text(), "Hanji notes");
        assert_eq!(document.selection().primary(), TextRange::caret(11));
    }

    #[test]
    fn rejects_non_char_boundary_edits_without_changing_document() {
        let mut document = Document::new("한지");

        let error = document
            .apply(Transaction::replace(TextRange::new(1, 1), "x"))
            .unwrap_err();

        assert_eq!(error, EditError::InvalidBoundary);
        assert_eq!(document.text(), "한지");
        assert!(!document.can_undo());
    }

    #[test]
    fn rejects_invalid_selection_without_changing_document() {
        let mut document = Document::new("Hanji");

        let error = document
            .apply(Transaction::insert(5, " notes").with_selection_after(Selection::caret(99)))
            .unwrap_err();

        assert_eq!(error, EditError::InvalidRange);
        assert_eq!(document.text(), "Hanji");
        assert_eq!(document.selection().primary(), TextRange::caret(0));
        assert!(!document.can_undo());
    }

    #[test]
    fn undo_and_redo_restore_text_and_selection() {
        let mut document = Document::new("Hanji");

        document.set_selection(Selection::caret(5)).unwrap();
        document.apply(Transaction::insert(5, " notes")).unwrap();

        assert_eq!(document.undo(), Some(DocumentChange::Undone));
        assert_eq!(document.text(), "Hanji");
        assert_eq!(document.selection().primary(), TextRange::caret(5));
        assert!(document.can_redo());

        assert_eq!(document.redo(), Some(DocumentChange::Redone));
        assert_eq!(document.text(), "Hanji notes");
        assert_eq!(document.selection().primary(), TextRange::caret(11));
    }

    #[test]
    fn undoing_an_insertion_can_split_a_new_grapheme() {
        for (original, inserted, expected) in [("e", "\u{301}", "e\u{301}"), ("a\n", "\r", "a\r\n")]
        {
            let mut document = Document::new(original);
            document
                .apply(
                    Transaction::insert(1, inserted)
                        .with_selection_after(Selection::caret(expected.len())),
                )
                .unwrap();
            assert_eq!(document.text(), expected);
            assert_eq!(
                document.validate_range(TextRange::new(1, 1 + inserted.len())),
                Err(EditError::InvalidBoundary)
            );
            document.undo().unwrap();
            assert_eq!(document.text(), original);
            document.redo().unwrap();
            assert_eq!(document.text(), expected);
        }
    }

    #[test]
    fn grouped_edits_restore_disjoint_changes_and_line_starts() {
        let mut document = Document::new("abc\ndef\nghi");
        document.set_selection(Selection::caret(4)).unwrap();
        let before = document.snapshot();
        document
            .apply(Transaction::replace(TextRange::new(4, 7), "x"))
            .unwrap();
        document
            .apply_grouped(
                Transaction::new(
                    vec![
                        TextEdit::replace(TextRange::new(5, 8), "!\r\n"),
                        TextEdit::replace(TextRange::new(1, 4), "Z"),
                    ],
                    Some(Selection::caret(3)),
                ),
                true,
            )
            .unwrap();
        let after = document.snapshot();
        assert_eq!(after.text(), "aZx!\r\ni");
        assert_eq!(document.undo_stack[0].inverse.text, "bc\ndef\ngh");
        for _ in 0..2 {
            document.undo().unwrap();
            assert_eq!(document.snapshot(), before);
            assert!(!document.can_undo());
            document.redo().unwrap();
            assert_eq!(document.snapshot(), after);
        }
        assert_eq!(before.text(), "abc\ndef\nghi");
    }

    #[test]
    fn typing_history_only_keeps_the_bytes_needed_to_reverse_an_edit() {
        let mut document = Document::new("x".repeat(1024 * 1024));
        let offset = document.len() / 2;
        for i in 0..50 {
            document
                .apply(Transaction::insert(offset + i, "a"))
                .unwrap();
        }
        assert_eq!(Arc::strong_count(&document.buffer), 1);
        assert!(
            document
                .undo_stack
                .iter()
                .all(|entry| entry.inverse.text.is_empty())
        );
        for _ in 0..50 {
            document.undo().unwrap();
        }
        assert!(
            document
                .redo_stack
                .iter()
                .all(|entry| entry.inverse.text == "a")
        );
        assert_eq!(document.text(), "x".repeat(1024 * 1024));
    }

    #[test]
    fn new_transaction_clears_redo_history() {
        let mut document = Document::new("Hanji");

        document.apply(Transaction::insert(5, " notes")).unwrap();
        document.undo();
        document.apply(Transaction::insert(5, " draft")).unwrap();

        assert_eq!(document.text(), "Hanji draft");
        assert!(!document.can_redo());
    }

    #[test]
    fn exposes_line_lookup() {
        let document = Document::new("Hanji\nnotes");

        assert_eq!(document.line_count(), 2);
        assert_eq!(document.line_range(1), Some(TextRange::new(6, 11)));
        assert_eq!(document.line_index_at_offset(6), Ok(1));
    }

    #[test]
    fn exposes_position_conversion() {
        let document = Document::new("한지\nnotes");

        assert_eq!(
            document.position_at_offset("한지\nno".len()),
            Ok(TextPosition::new(1, 2))
        );
        assert_eq!(
            document.offset_at_position(TextPosition::new(0, 2)),
            Ok("한지".len())
        );
    }
}
