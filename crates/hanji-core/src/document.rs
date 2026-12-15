use crate::{EditError, Selection, TextBuffer, TextEdit, TextPosition, TextRange, Transaction};
use std::ops::Range;
use std::sync::Arc;

/// A text identity that can outlive a snapshot without retaining its buffer.
/// Distinct branches of a cloned document always receive distinct identities.
#[derive(Debug, Clone)]
pub struct TextRevision(Arc<()>);

impl PartialEq for TextRevision {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for TextRevision {}

#[derive(Debug, Clone)]
pub struct Document {
    buffer: Arc<TextBuffer>,
    revision: TextRevision,
    last_edit: Option<(TextRevision, Range<usize>)>,
    selection: Selection,
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
}

// An invalidation hint is not part of document identity.
impl PartialEq for Document {
    fn eq(&self, other: &Self) -> bool {
        self.buffer == other.buffer
            && self.selection == other.selection
            && self.undo_stack == other.undo_stack
            && self.redo_stack == other.redo_stack
    }
}

impl Eq for Document {}

impl Document {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            buffer: Arc::new(TextBuffer::new(text)),
            revision: TextRevision(Arc::new(())),
            last_edit: None,
            selection: Selection::caret(0),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// Share the immutable buffer without retaining editor history.
    pub fn snapshot(&self) -> Self {
        Self {
            buffer: self.buffer.clone(),
            revision: self.revision.clone(),
            last_edit: self.last_edit.clone(),
            selection: self.selection.clone(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn same_text(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.buffer, &other.buffer) || self.text() == other.text()
    }

    pub fn text_revision(&self) -> TextRevision {
        self.revision.clone()
    }

    /// Rows in the previous snapshot touched by the last transaction.
    pub fn changed_lines_since(&self, previous: &Self) -> Option<Range<usize>> {
        self.changed_lines_since_revision(&previous.revision)
    }

    /// Skipped and unrelated revisions cannot reuse the latest edit bounds.
    pub fn changed_lines_since_revision(&self, previous: &TextRevision) -> Option<Range<usize>> {
        let (base, lines) = self.last_edit.as_ref()?;
        (base == previous).then(|| lines.clone())
    }

    fn advance_revision(&mut self, lines: Range<usize>) {
        let previous = std::mem::replace(&mut self.revision, TextRevision(Arc::new(())));
        self.last_edit = Some((previous, lines));
    }

    /// Share just the source bytes, independent of line starts and history.
    pub fn shared_text(&self) -> Arc<String> {
        self.buffer.shared_text()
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
        self.revision = TextRevision(Arc::new(()));
        self.last_edit = None;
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
        let selection_after = selection_after.unwrap_or_else(|| self.selection.clone());
        let changed = edits
            .iter()
            .map(|edit| edit.range)
            .reduce(|a, b| TextRange::new(a.start.min(b.start), a.end.max(b.end)));
        let lines = changed.map(|range| self.buffer.touched_lines(range));
        let text_changed;
        let mut group = self
            .undo_stack
            .last_mut()
            .filter(|_| join && self.redo_stack.is_empty());
        let mut fresh = TextEdit::insert(0, "");
        let continuing = group.is_some();
        let inverse = group
            .as_deref_mut()
            .map_or(&mut fresh, |entry| &mut entry.inverse);

        // A replacement inside the active group only moves its end. Extending
        // beyond it needs the original gap bytes, as do disjoint batch edits.
        if let [edit] = edits.as_slice()
            && (!continuing
                || (inverse.range.start <= edit.range.start && edit.range.end <= inverse.range.end))
            && let Some(buffer) = Arc::get_mut(&mut self.buffer)
        {
            let rollback = buffer.replace_checked(edit, &selection_after)?;
            text_changed = rollback.text != edit.text;
            if continuing {
                inverse.range.end = inverse.range.end - edit.range.len() + edit.text.len();
            } else {
                *inverse = rollback;
            }
        } else {
            let after_text = Arc::new(self.buffer.edited(&edits)?);
            selection_after.validate_for_buffer(&after_text)?;
            text_changed = self.buffer.as_str() != after_text.as_str();
            HistoryEntry::record(inverse, changed, self.buffer.as_str(), after_text.len());
            self.buffer = after_text;
        }
        let before_selection = std::mem::replace(&mut self.selection, selection_after);
        let canceled = if let Some(entry) = group {
            entry.after_selection = self.selection.clone();
            entry.is_canceled(self.buffer.as_str())
        } else {
            self.undo_stack.push(HistoryEntry {
                inverse: fresh,
                before_selection,
                after_selection: self.selection.clone(),
            });
            self.redo_stack.clear();
            false
        };
        if canceled {
            self.undo_stack.pop();
        }
        if text_changed && let Some(lines) = lines {
            self.advance_revision(lines);
        }
        Ok(!canceled)
    }

    pub fn undo(&mut self) -> Option<DocumentChange> {
        let mut entry = self.undo_stack.pop()?;

        self.reverse(&mut entry);
        self.selection = entry.before_selection.clone();
        self.redo_stack.push(entry);

        Some(DocumentChange::Undone)
    }

    pub fn redo(&mut self) -> Option<DocumentChange> {
        let mut entry = self.redo_stack.pop()?;

        self.reverse(&mut entry);
        self.selection = entry.after_selection.clone();
        self.undo_stack.push(entry);

        Some(DocumentChange::Redone)
    }

    fn reverse(&mut self, entry: &mut HistoryEntry) {
        let edit = &entry.inverse;
        if self.text()[edit.range.start..edit.range.end] != edit.text {
            self.advance_revision(self.buffer.touched_lines(edit.range));
            entry.reverse(Arc::make_mut(&mut self.buffer));
        }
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
    fn record(edit: &mut TextEdit, changed: Option<TextRange>, before: &str, after_len: usize) {
        let Some(changed) = changed else {
            return;
        };
        // The previous inverse already holds the original bytes inside its range.
        // Only the edges newly covered by this transaction need to be saved.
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
    fn revisions_release_storage_and_distinguish_diverging_edits() {
        let mut doc = Document::new("abc\ndef");
        let initial = doc.text_revision();
        assert_eq!(Arc::strong_count(&doc.buffer), 1);
        doc.apply(Transaction::replace(TextRange::new(0, 3), "abc"))
            .unwrap();
        assert_eq!(doc.text_revision(), initial);
        doc.undo().unwrap();
        assert_eq!(doc.text_revision(), initial);
        doc.apply(Transaction::insert(3, "\n")).unwrap();
        assert_eq!(doc.changed_lines_since_revision(&initial), Some(0..1));
        let branch = doc.clone();
        doc.apply(Transaction::insert(2, "x")).unwrap();
        let mut other = branch.clone();
        other.apply(Transaction::insert(2, "y")).unwrap();
        assert_ne!(doc.text_revision(), other.text_revision());
        assert_eq!(doc.changed_lines_since(&other), None);
        assert_eq!(doc.changed_lines_since_revision(&initial), None);
        let base = doc.text_revision();
        doc.undo().unwrap();
        assert_eq!(doc.changed_lines_since_revision(&base), Some(0..1));
        assert_eq!(doc.text(), branch.text());
    }

    #[test]
    fn typing_reuses_storage_until_a_snapshot_must_be_preserved() {
        let mut text = String::with_capacity(100_000);
        text.push_str(&"abc\n".repeat(20_000));
        let mut doc = Document::new(text);
        let storage = doc.text().as_ptr();
        for i in 0..32 {
            doc.apply_grouped(Transaction::insert(40_000 + i, "x"), i > 0)
                .unwrap();
            assert_eq!(doc.text().as_ptr(), storage);
        }
        let saved = doc.snapshot();
        doc.apply_grouped(Transaction::insert(40_032, "y"), true)
            .unwrap();
        assert_ne!(doc.text().as_ptr(), storage);
        assert_eq!(&saved.text()[40_032..40_035], "abc");
        assert_eq!(saved.line_range(10_001).unwrap().start, 40_036);
        doc.undo().unwrap();
        assert_eq!(doc.text(), "abc\n".repeat(20_000));
        doc.redo().unwrap();
        assert_eq!(&doc.text()[40_032..40_036], "yabc");
    }

    #[test]
    fn failed_in_place_edits_restore_lines_graphemes_and_history() {
        let mut doc = Document::new("abc\ndef");
        doc.apply(Transaction::insert(1, "XY")).unwrap();
        for (range, text, caret, join) in [
            (TextRange::new(1, 3), "\n\n", 100, true),
            (TextRange::new(2, 3), "\u{301}", 2, true),
            (TextRange::new(4, 5), "\r", 5, false),
        ] {
            let before = (
                doc.text().to_owned(),
                doc.selection.clone(),
                doc.undo_stack.clone(),
            );
            let transaction =
                Transaction::replace(range, text).with_selection_after(Selection::caret(caret));
            assert!(doc.apply_grouped(transaction, join).is_err());
            assert_eq!(*doc.buffer, TextBuffer::new(before.0));
            assert_eq!(doc.selection, before.1);
            assert_eq!(doc.undo_stack, before.2);
        }
    }

    #[test]
    fn edit_bounds_belong_only_to_the_direct_predecessor() {
        let mut document = Document::new("one\ntwo\nthree");
        let first = document.snapshot();
        document.apply(Transaction::insert(4, "new\n")).unwrap();
        let next = document.snapshot();
        assert_eq!(next.changed_lines_since(&first), Some(1..2));
        assert_eq!(next.changed_lines_since(&Document::new(first.text())), None);
        document.apply(Transaction::insert(0, "A")).unwrap();
        assert_eq!(document.changed_lines_since(&first), None);
        assert_eq!(document.changed_lines_since(&next), Some(0..1));
        document.replace_all("reset");
        assert_eq!(document.changed_lines_since(&next), None);
    }

    #[test]
    fn a_group_tracks_each_transaction_then_the_whole_undo_and_redo() {
        let mut document = Document::new("one\ntwo\nthree");
        let original = document.snapshot();
        document.apply(Transaction::insert(0, "start\n")).unwrap();
        let middle = document.snapshot();
        document
            .apply_grouped(Transaction::insert(document.len(), "!"), true)
            .unwrap();
        assert_eq!(document.changed_lines_since(&middle), Some(3..4));
        let edited = document.snapshot();
        document.undo().unwrap();
        assert_eq!(document.changed_lines_since(&edited), Some(0..4));
        assert_eq!(document.snapshot(), original);
        let restored = document.snapshot();
        document.redo().unwrap();
        assert_eq!(document.changed_lines_since(&restored), Some(0..3));
        assert_eq!(document.snapshot(), edited);
    }

    #[test]
    fn a_batch_covers_the_outermost_edits_in_original_coordinates() {
        let mut document = Document::new("one\ntwo\nthree\nfour");
        let before = document.snapshot();
        document
            .apply(Transaction::new(
                vec![
                    TextEdit::replace(TextRange::new(8, 14), ""),
                    TextEdit::insert(4, "new\n"),
                ],
                None,
            ))
            .unwrap();
        assert_eq!(document.changed_lines_since(&before), Some(1..4));
        assert!(document.apply(Transaction::insert(100, "x")).is_err());
        assert_eq!(document.changed_lines_since(&before), Some(1..4));
    }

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
