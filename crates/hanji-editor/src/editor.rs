use hanji_core::{Document, EditorCommand as CoreCommand, Selection, TextEdit, Transaction};
use hanji_markdown::{
    ListIndentDirection, MarkdownCommand, MarkdownIndex, MarkdownLine, MarkdownProjection,
    blockquote_newline_edit_for_line, list_newline_edit_for_line, project_document,
    table_cell_at_offset, table_cell_line_start_for_offset, table_line_break_delete_edit,
    table_newline_edit, task_marker_state_char_range,
};

use crate::{
    Command, Error, TextInput, TextInputMode, TextPosition, TextRange, TextSelection, Update,
};

/// A navigable ATX heading in source order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub level: u8,
    pub title: String,
    pub anchor: String,
    pub offset: usize,
}

/// The standard, platform-independent Hanji editor.
#[derive(Debug)]
pub struct Editor {
    document: Document,
    source_mode: bool,
    projection_cache: std::sync::OnceLock<MarkdownIndex>,
    source_cache: std::sync::OnceLock<MarkdownIndex>,
    group: Option<(TextInputMode, TextRange)>,
    // Unconsumed bytes of a closer already crossed by this typing run.
    skipped_closer: Option<TextRange>,
    selection: TextSelection,
}

impl Editor {
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            document: Document::new(source),
            source_mode: false,
            projection_cache: Default::default(),
            source_cache: Default::default(),
            group: None,
            skipped_closer: None,
            selection: TextSelection::caret(0),
        }
    }

    pub fn source(&self) -> &str {
        self.document.text()
    }

    /// Retain the current source without keeping line metadata or history.
    pub fn source_snapshot(&self) -> std::sync::Arc<String> {
        self.document.shared_text()
    }

    pub fn len(&self) -> usize {
        self.document.len()
    }

    pub fn is_empty(&self) -> bool {
        self.document.is_empty()
    }

    /// Non-overlapping, case-sensitive matches aligned to complete graphemes.
    pub fn find_all(&self, query: &str) -> Vec<TextRange> {
        use unicode_segmentation::UnicodeSegmentation;
        if query.is_empty() {
            return Vec::new();
        }
        let mut boundaries = self
            .source()
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain(std::iter::once(self.len()))
            .peekable();
        let mut boundary = |offset| {
            while boundaries.peek().is_some_and(|&i| i < offset) {
                boundaries.next();
            }
            boundaries.peek() == Some(&offset)
        };
        self.source()
            .match_indices(query)
            .filter_map(|(start, _)| {
                let end = start + query.len();
                (boundary(start) && boundary(end)).then_some(TextRange::new(start, end))
            })
            .collect()
    }

    /// Plan one undoable literal replacement without rescanning inserted text.
    pub fn replace_all_input(&self, query: &str, replacement: &str) -> Option<TextInput> {
        let matches = self.find_all(query);
        let first = matches.first()?.start;
        let mut result = String::new();
        let mut pos = 0;
        for r in matches {
            result.push_str(&self.source()[pos..r.start]);
            result.push_str(replacement);
            pos = r.end;
        }
        result.push_str(&self.source()[pos..]);
        let offset = first + replacement.len();
        let caret = hanji_core::TextBuffer::new(&result)
            .nearest_grapheme_offset(offset)
            .ok()?;
        Some(
            TextInput::literal(result)
                .replacing(TextRange::new(0, self.len()))
                .selecting_after(TextSelection::caret(caret)),
        )
    }

    pub fn selected_source(&self) -> Option<&str> {
        let range = self.selection.range();
        if range.is_empty() {
            return None;
        }

        if self.source_mode {
            return self.source().get(range.start..range.end);
        }
        let projection = self.projection_index();
        let mut expanded = range.start..range.end;
        if let Some(cell) = projection
            .line_at_offset(range.start)?
            .table_cells()
            .iter()
            .find(|cell| {
                cell.content_range.start == range.start && range.end >= cell.content_range.end
            })
        {
            expanded.start = cell.source_outer_range.start;
        }
        if let Some(cell) = projection
            .line_at_offset(range.end)?
            .table_cells()
            .iter()
            .rev()
            .find(|cell| {
                cell.content_range.end == range.end && range.start <= cell.content_range.start
            })
        {
            expanded.end = cell.source_outer_range.end;
        }

        self.source().get(expanded)
    }

    pub const fn selection(&self) -> TextSelection {
        self.selection
    }

    pub fn end_undo_group(&mut self) {
        self.group = None;
        self.skipped_closer = None;
    }

    pub fn set_selection(&mut self, selection: TextSelection) -> Result<Update, Error> {
        let before = self.state();
        self.document
            .set_selection(Selection::single(selection.range()))?;
        self.selection = selection;
        self.end_undo_group();
        Ok(self.update_since(before))
    }

    pub fn replace_text(&mut self, input: TextInput) -> Result<Update, Error> {
        let before = self.state();
        let (mode, text, range, selection_after) = input.into_parts();
        let range = range.unwrap_or_else(|| self.selection.range());
        if range != self.selection.range() {
            self.document.validate_range(range)?;
        }
        let previous = self.group.take();
        let skipped = self.skipped_closer.take();
        let source_range = range.start..range.end;

        if !self.source_mode
            && matches!(mode, TextInputMode::Typing)
            && hanji_markdown::is_marker_input(&text)
        {
            if let Some(rest) = skipped
                && range == TextRange::caret(rest.end)
                && range == self.selection.range()
                && !text.is_empty()
                && self.source()[rest.start..rest.end].starts_with(&text)
            {
                let start = rest.start + text.len();
                self.skipped_closer = (start < rest.end).then(|| TextRange::new(start, rest.end));
                return Ok(Update::default());
            }
            if let Some(offset) = self
                .markdown_index()
                .marker_skip_offset(&source_range, &text)
            {
                self.document.set_selection(Selection::caret(offset))?;
                self.selection = TextSelection::caret(offset);
                let start = range.start + text.len();
                self.skipped_closer = (start < offset).then(|| TextRange::new(start, offset));
                return Ok(self.update_since(before));
            }

            if let Some((range, replacement, selection_after)) = self
                .markdown_index()
                .marker_autocomplete_edit(&source_range, &text)
            {
                if range == selection_after && self.source()[range.clone()] == replacement {
                    return Ok(Update::default());
                }
                self.apply_replacement(range, replacement, selection_after)?;
                return Ok(self.update_since(before));
            }
        }

        let selection_after = selection_after.unwrap_or_else(|| {
            let caret = range.start + text.len();
            TextSelection::caret(caret)
        });
        let next_group = match mode {
            TextInputMode::Composition if !text.is_empty() => {
                Some(TextRange::new(range.start, range.start + text.len()))
            }
            TextInputMode::Typing
                if range.is_empty()
                    && !text.is_empty()
                    && !text.contains(['\r', '\n'])
                    && selection_after.range().is_empty() =>
            {
                Some(selection_after.range())
            }
            _ => None,
        };
        let join = previous == Some((mode, range))
            && (next_group.is_some() || mode == TextInputMode::Composition);
        let has_group = if self.source().get(source_range) == Some(text.as_str()) {
            self.document
                .set_selection(Selection::single(selection_after.range()))?;
            join
        } else {
            let transaction = Transaction::replace(range, text)
                .with_selection_after(Selection::single(selection_after.range()));
            self.edit_document(|doc| doc.apply_grouped(transaction, join))?
        };
        self.selection = selection_after;
        if has_group {
            self.group = next_group.map(|next| (mode, next));
        }

        Ok(self.update_since(before))
    }

    pub fn execute(&mut self, command: Command) -> Result<Update, Error> {
        let before = self.state();

        self.end_undo_group();
        let structural = !self.source_mode
            && matches!(
                command,
                Command::Indent
                    | Command::Outdent
                    | Command::InsertNewline
                    | Command::DeleteBackward
                    | Command::DeleteForward
                    | Command::DeleteLineBackward
            );
        let old_range = self.selection.range();
        let old_count = self.document.line_count();
        let old_item = if structural {
            let line = self
                .document
                .line_range(self.document.line_index_at_offset(old_range.start)?)
                .unwrap();
            let source = &self.source()[line.start..line.end];
            let quote = hanji_markdown::blockquote_content_start(source).unwrap_or(0);
            hanji_markdown::list_item(&source[quote..])
        } else {
            None
        };
        match command {
            Command::DeleteBackward if self.source_mode => {
                self.execute_core(CoreCommand::DeleteBackward)?;
            }
            Command::DeleteForward if self.source_mode => {
                self.execute_core(CoreCommand::DeleteForward)?;
            }
            Command::InsertNewline if self.source_mode => {
                self.execute_core(CoreCommand::insert_text(hanji_core::line_ending(
                    self.source(),
                )))?;
            }
            Command::Indent if self.source_mode && self.selection.range().is_empty() => {
                self.execute_core(CoreCommand::insert_text("\t"))?;
            }
            Command::Indent | Command::Outdent if self.source_mode => {}
            Command::DeleteBackward => self.delete_backward()?,
            Command::DeleteWordBackward => self.delete_word_backward()?,
            Command::DeleteLineBackward => self.delete_line_backward()?,
            Command::DeleteForward => self.delete_forward()?,
            Command::InsertNewline => self.insert_newline()?,
            Command::Indent => self.change_list_indent(ListIndentDirection::Increase)?,
            Command::Outdent => self.change_list_indent(ListIndentDirection::Decrease)?,
            Command::ToggleStrong => {
                self.format(MarkdownCommand::ToggleStrong)?;
            }
            Command::ToggleEmphasis => {
                self.format(MarkdownCommand::ToggleEmphasis)?;
            }
            Command::ToggleCode => {
                self.format(MarkdownCommand::ToggleCode)?;
            }
            Command::InsertLink => {
                self.format(MarkdownCommand::InsertLink)?;
            }
            Command::SelectCodeLanguage => {
                let offset = self.selection.head();
                let projection = self.markdown_index();
                if let Some(language) = projection
                    .line_at_offset(offset)
                    .and_then(|line| line.code_block_range)
                    .and_then(|block| projection.line_at_offset(block.start))
                    .and_then(|line| line.language_range())
                {
                    self.document.set_selection(Selection::single(language))?;
                }
            }
            Command::ToggleTaskAt(offset) => self.toggle_task_at(offset)?,
            Command::Undo => {
                self.edit_document(Document::undo);
            }
            Command::Redo => {
                self.edit_document(Document::redo);
            }
        }

        if let Some(item) = old_item
            && self.document.text_revision() != before.revision
        {
            let removed_line = self.document.line_count() < old_count;
            if removed_line
                || matches!(
                    command,
                    Command::Indent | Command::Outdent | Command::InsertNewline
                )
            {
                let first = match item.marker {
                    hanji_markdown::MarkdownListMarker::Ordered { number, .. } if removed_line => {
                        Some(number)
                    }
                    _ => None,
                };
                if let Some(update) = self
                    .markdown_index()
                    .renumber_list(self.document.selection().primary(), first)
                {
                    self.edit_document(|doc| doc.apply_grouped(update, true))?;
                }
            }
        }
        self.sync_selection_from_document();
        Ok(self.update_since(before))
    }

    fn format(&mut self, command: MarkdownCommand) -> Result<(), Error> {
        let plan = self
            .markdown_index()
            .plan_command(&self.document, command)?;
        match plan {
            hanji_markdown::MarkdownCommandPlan::Ignore => {}
            hanji_markdown::MarkdownCommandPlan::Select(selection) => {
                self.document.set_selection(selection)?
            }
            hanji_markdown::MarkdownCommandPlan::Edit(transaction) => {
                self.apply_transaction(transaction)?
            }
        }
        Ok(())
    }

    pub fn outline(&self) -> Vec<Heading> {
        use std::collections::HashSet;
        let mut anchors = HashSet::new();
        self.markdown_index()
            .heading_lines()
            .filter_map(|line| {
                let MarkdownLine::Heading { level } = line.kind else {
                    return None;
                };
                let title = line.visible_text().trim().to_owned();
                if title.is_empty() {
                    return None;
                }
                let base: String = title
                    .to_lowercase()
                    .chars()
                    .filter(|c| c.is_alphanumeric() || c.is_whitespace() || matches!(c, '-' | '_'))
                    .map(|c| if c.is_whitespace() { '-' } else { c })
                    .collect();
                let mut anchor = base.clone();
                let mut i = 0;
                while !anchors.insert(anchor.clone()) {
                    i += 1;
                    anchor = format!("{base}-{i}");
                }
                Some(Heading {
                    level,
                    title,
                    anchor,
                    offset: line.range.start,
                })
            })
            .collect()
    }

    pub fn source_mode(&self) -> bool {
        self.source_mode
    }

    pub fn set_source_mode(&mut self, enabled: bool) {
        self.end_undo_group();
        if self.source_mode != enabled {
            self.projection_cache.take();
            self.source_cache.take();
            self.source_mode = enabled;
        }
    }

    pub fn projection(&self) -> MarkdownProjection<'_> {
        if self.source_mode {
            hanji_markdown::project_source(&self.document)
        } else {
            project_document(&self.document)
        }
    }

    /// Read individual rows without expanding inline syntax in unrelated paragraphs.
    pub fn projection_index(&self) -> &MarkdownIndex {
        if self.source_mode {
            self.source_cache
                .get_or_init(|| MarkdownIndex::new(&self.document, true))
        } else {
            self.markdown_index()
        }
    }

    fn markdown_index(&self) -> &MarkdownIndex {
        self.projection_cache
            .get_or_init(|| MarkdownIndex::new(&self.document, false))
    }

    /// Materialize the complete snapshot for whole-document commands.
    pub fn cached_projection(&self) -> &MarkdownProjection<'_> {
        self.projection_index().complete()
    }

    pub fn can_undo(&self) -> bool {
        self.document.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.document.can_redo()
    }

    pub fn line_count(&self) -> usize {
        self.document.line_count()
    }

    pub fn line_range(&self, line_index: usize) -> Option<TextRange> {
        self.document.line_range(line_index)
    }

    pub fn line_index_at_offset(&self, offset: usize) -> Result<usize, Error> {
        self.document
            .line_index_at_offset(offset)
            .map_err(Into::into)
    }

    pub fn position_at_offset(&self, offset: usize) -> Result<TextPosition, Error> {
        self.document.position_at_offset(offset).map_err(Into::into)
    }

    pub fn offset_at_position(&self, position: TextPosition) -> Result<usize, Error> {
        self.document
            .offset_at_position(position)
            .map_err(Into::into)
    }

    pub fn nearest_grapheme_offset(&self, offset: usize) -> Result<usize, Error> {
        self.document
            .nearest_grapheme_offset(offset)
            .map_err(Into::into)
    }

    pub fn previous_grapheme_offset(&self, offset: usize) -> Result<Option<usize>, Error> {
        self.document
            .previous_grapheme_offset(offset)
            .map_err(Into::into)
    }

    pub fn next_grapheme_offset(&self, offset: usize) -> Result<Option<usize>, Error> {
        self.document
            .next_grapheme_offset(offset)
            .map_err(Into::into)
    }

    pub fn previous_word_offset(&self, offset: usize) -> Result<Option<usize>, Error> {
        self.document
            .previous_word_offset(offset)
            .map_err(Into::into)
    }

    pub fn next_word_offset(&self, offset: usize) -> Result<Option<usize>, Error> {
        self.document.next_word_offset(offset).map_err(Into::into)
    }

    pub fn word_range_at_offset(&self, offset: usize) -> Result<Option<TextRange>, Error> {
        self.document
            .word_range_at_offset(offset)
            .map_err(Into::into)
    }

    fn delete_backward(&mut self) -> Result<(), Error> {
        let range = self.selection.range();
        let source_range = range.start..range.end;
        let cell = self.table_cell_at_offset(range.start);

        if range.is_empty()
            && let Some(line) = self.projection_index().line_at_offset(range.start)
            && let Some(prefix) = hanji_markdown::block_prefix_before(line, range.start)
        {
            let start = prefix.start;
            return self.apply_replacement(prefix, String::new(), start..start);
        }
        if range.is_empty() && cell.is_some_and(|cell| range.start <= cell.content_range.start) {
            return Ok(());
        }
        if cell.is_some()
            && let Some((range, replacement, selection_after)) =
                table_line_break_delete_edit(self.source(), &source_range, -1)
        {
            self.apply_replacement(range, replacement, selection_after)?;
            return Ok(());
        }
        if let Some((range, replacement, selection_after)) = self
            .markdown_index()
            .empty_marker_pair_delete_backward_edit(&source_range)
        {
            self.apply_replacement(range, replacement, selection_after)?;
            return Ok(());
        }

        self.execute_core(CoreCommand::DeleteBackward)?;
        Ok(())
    }

    fn delete_word_backward(&mut self) -> Result<(), Error> {
        let range = self.selection.range();
        if range.is_empty()
            && let Some(cell) = self.table_cell_at_offset(range.start)
        {
            let boundary = self
                .document
                .previous_word_offset(range.start)?
                .map_or(cell.content_range.start, |offset| {
                    offset.max(cell.content_range.start)
                });
            if boundary < range.start {
                self.apply_replacement(boundary..range.start, String::new(), boundary..boundary)?;
            }
            return Ok(());
        }

        self.execute_core(CoreCommand::DeleteWordBackward)?;
        Ok(())
    }

    fn delete_line_backward(&mut self) -> Result<(), Error> {
        let range = self.selection.range();
        if range.is_empty()
            && let Some(cell) = self.table_cell_at_offset(range.start)
        {
            let boundary = table_cell_line_start_for_offset(self.source(), cell, range.start);
            if boundary < range.start {
                self.apply_replacement(boundary..range.start, String::new(), boundary..boundary)?;
            }
            return Ok(());
        }

        self.execute_core(CoreCommand::DeleteLineBackward)?;
        Ok(())
    }

    fn delete_forward(&mut self) -> Result<(), Error> {
        let range = self.selection.range();
        let source_range = range.start..range.end;
        let cell = self.table_cell_at_offset(range.end);

        if range.is_empty() && cell.is_some_and(|cell| range.end >= cell.content_range.end) {
            return Ok(());
        }
        if cell.is_some()
            && let Some((range, replacement, selection_after)) =
                table_line_break_delete_edit(self.source(), &source_range, 1)
        {
            self.apply_replacement(range, replacement, selection_after)?;
            return Ok(());
        }

        self.execute_core(CoreCommand::DeleteForward)?;
        Ok(())
    }

    fn insert_newline(&mut self) -> Result<(), Error> {
        let range = self.selection.range();
        let source_range = range.start..range.end;

        let eol = hanji_core::line_ending(self.source());
        let projection = self.projection_index();
        let index = self.document.line_index_at_offset(range.start)?;
        let line = projection.line(index).ok_or(Error::InvalidRange)?;
        if matches!(line.kind, MarkdownLine::ListItem { .. })
            && range.is_empty()
            && line
                .marker_range
                .is_some_and(|marker| marker.end == range.start)
            && range.start == line.range.end
            && line.source[hanji_markdown::blockquote_content_start(line.source).unwrap_or(0)..]
                .starts_with(' ')
        {
            return self.change_list_indent(ListIndentDirection::Decrease);
        }
        if range.is_empty()
            && range.start == line.range.end
            && line.language_range().is_some()
            && let Some(next) = projection.line(index + 1)
            && next.source.is_empty()
        {
            self.document
                .set_selection(Selection::caret(next.range.start))?;
            return Ok(());
        }
        if matches!(line.kind, MarkdownLine::CodeBlock { .. }) {
            let prefix = &self.source()[line.range.start..range.start];
            let indent = &prefix[..prefix.len() - prefix.trim_start_matches([' ', '\t']).len()];
            let replacement = format!("{eol}{indent}");
            let caret = range.start + replacement.len();
            return self.apply_replacement(source_range, replacement, caret..caret);
        }
        if let Some((range, replacement, selection_after)) =
            table_newline_edit(line.table_cells(), &source_range)
        {
            return self.apply_replacement(range, replacement, selection_after);
        }

        if matches!(
            line.kind,
            MarkdownLine::ListItem { .. } | MarkdownLine::Blockquote
        ) && let Some((range, replacement, selection_after)) =
            blockquote_newline_edit_for_line(line.source, line.range, &source_range)
                .or_else(|| list_newline_edit_for_line(line.source, line.range, &source_range))
        {
            if let Some(rest) = replacement.strip_prefix('\n') {
                let text = format!("{eol}{rest}");
                let caret = range.start + text.len();
                self.apply_replacement(range, text, caret..caret)?;
            } else {
                self.apply_replacement(range, replacement, selection_after)?;
            }
            return Ok(());
        }

        let caret = range.start + eol.len();
        self.apply_replacement(source_range, eol.to_string(), caret..caret)?;
        Ok(())
    }

    fn table_cell_at_offset(&self, offset: usize) -> Option<hanji_markdown::ProjectedTableCell> {
        let line = self.projection_index().line_at_offset(offset)?;
        table_cell_at_offset(line.table_cells(), offset)
    }

    fn change_list_indent(&mut self, direction: ListIndentDirection) -> Result<(), Error> {
        let range = self.selection.range();
        let source_range = range.start..range.end;
        let Some((edits, selection_after)) = self
            .markdown_index()
            .list_indent_edit(&source_range, direction)
        else {
            return Ok(());
        };
        let selection_after =
            Selection::single(TextRange::new(selection_after.start, selection_after.end));
        self.apply_transaction(Transaction::new(edits, Some(selection_after)))?;
        Ok(())
    }

    fn toggle_task_at(&mut self, offset: usize) -> Result<(), Error> {
        let marker = self
            .markdown_index()
            .line_at_offset(offset)
            .filter(|line| matches!(line.kind, MarkdownLine::ListItem { task: Some(_), .. }))
            .and_then(|line| line.marker_range);
        let Some(marker) = marker else {
            return Ok(());
        };
        let state_range =
            task_marker_state_char_range(self.source(), marker).ok_or(Error::Internal)?;
        let replacement = match self.source().get(state_range.clone()) {
            Some(" ") => "x",
            Some("x" | "X") => " ",
            _ => return Err(Error::Internal),
        };
        let selection_after = self.document.selection().clone();
        self.apply_transaction(Transaction::new(
            vec![TextEdit::replace(
                TextRange::new(state_range.start, state_range.end),
                replacement,
            )],
            Some(selection_after),
        ))?;
        Ok(())
    }

    fn apply_replacement(
        &mut self,
        range: std::ops::Range<usize>,
        replacement: String,
        selection_after: std::ops::Range<usize>,
    ) -> Result<(), Error> {
        let selection = TextSelection::new(selection_after.start, selection_after.end);
        self.apply_transaction(
            Transaction::replace(TextRange::new(range.start, range.end), replacement)
                .with_selection_after(Selection::single(selection.range())),
        )?;
        self.selection = selection;
        Ok(())
    }

    fn edit_document<R>(&mut self, edit: impl FnOnce(&mut Document) -> R) -> R {
        self.source_cache.take();
        let Some(index) = self.projection_cache.take() else {
            return edit(&mut self.document);
        };
        let (index, result) = index.edit(&mut self.document, edit);
        self.projection_cache = index.into();
        result
    }

    fn apply_transaction(&mut self, transaction: Transaction) -> Result<(), Error> {
        self.edit_document(|doc| doc.apply(transaction))?;
        Ok(())
    }

    fn execute_core(&mut self, command: CoreCommand) -> Result<(), Error> {
        self.edit_document(|doc| doc.execute(command))?;
        Ok(())
    }

    fn sync_selection_from_document(&mut self) {
        let range = self.document.selection().primary();
        self.selection = TextSelection::new(range.start, range.end);
    }

    fn state(&self) -> State {
        State {
            revision: self.document.text_revision(),
            selection: self.selection,
        }
    }

    fn update_since(&self, before: State) -> Update {
        let text_changed = self.document.text_revision() != before.revision;
        Update::new(
            text_changed,
            self.selection != before.selection,
            text_changed,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct State {
    revision: hanji_core::TextRevision,
    selection: TextSelection,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warm_projections_release_the_buffer_for_input_and_history() {
        for source_mode in [false, true] {
            let mut text = String::with_capacity(32_768);
            text.push_str(&"**text**\n".repeat(512));
            let mut editor = Editor::new(text);
            editor.set_source_mode(source_mode);
            editor.set_selection(TextSelection::caret(9 * 256)).unwrap();
            let storage = editor.source().as_ptr();
            let check = |editor: &Editor| {
                assert_eq!(editor.source().as_ptr(), storage);
                assert_eq!(editor.cached_projection(), &editor.projection());
            };
            check(&editor);
            editor.replace_text(TextInput::typing("a")).unwrap();
            check(&editor);
            editor.replace_text(TextInput::typing("b")).unwrap();
            check(&editor);
            for command in [
                Command::DeleteBackward,
                Command::InsertNewline,
                Command::Undo,
                Command::Redo,
            ] {
                editor.execute(command).unwrap();
                check(&editor);
            }
            let before = editor.source().to_owned();
            let invalid =
                TextInput::literal("x").selecting_after(TextSelection::caret(editor.len() + 2));
            assert_eq!(editor.replace_text(invalid), Err(Error::InvalidRange));
            assert_eq!(editor.source(), before);
            check(&editor);
        }
    }

    #[test]
    fn formatting_one_selection_reuses_the_live_buffer() {
        let mut text = String::with_capacity(1024);
        text.push_str("title\nsample");
        let mut editor = Editor::new(text);
        let storage = editor.source().as_ptr();
        editor.set_selection(TextSelection::new(6, 12)).unwrap();
        for command in [
            Command::ToggleStrong,
            Command::ToggleStrong,
            Command::InsertLink,
        ] {
            editor.cached_projection();
            editor.execute(command).unwrap();
            assert_eq!(editor.source().as_ptr(), storage);
            assert_eq!(editor.cached_projection(), &editor.projection());
        }
        assert!(editor.source().starts_with("title\n[sample]("));
    }

    #[test]
    fn indexed_rows_follow_shifted_offsets_references_undo_and_source_mode() {
        let mut editor = Editor::new("intro\n![alt][logo]\n[logo]: a.png\n[logo]: b.png");
        let check = |editor: &Editor, expected| {
            let index = editor.projection_index();
            let row = index.image_lines().next().unwrap();
            let inline = &row.inlines[0];
            assert_eq!(
                row.reference_destination(inline.content_range.start),
                Some(expected)
            );
            assert_eq!(row.source, &editor.source()[row.range.start..row.range.end]);
            assert_eq!(editor.projection(), *index.complete());
        };
        check(&editor, "a.png");
        editor.replace_text(TextInput::literal("new\n")).unwrap();
        check(&editor, "a.png");
        let first = editor.line_range(3).unwrap();
        editor
            .replace_text(TextInput::literal("").replacing(first))
            .unwrap();
        check(&editor, "b.png");
        editor.execute(Command::Undo).unwrap();
        check(&editor, "a.png");
        editor.execute(Command::Redo).unwrap();
        check(&editor, "b.png");
        editor.set_source_mode(true);
        assert_eq!(editor.projection_index().image_lines().count(), 0);
        editor.replace_text(TextInput::typing("x")).unwrap();
        assert_eq!(*editor.cached_projection(), editor.projection());
        editor.set_source_mode(false);
        check(&editor, "b.png");
    }

    #[test]
    fn cached_projection_survives_selection_and_tracks_text_history_and_mode() {
        let mut e = Editor::new("**one**");
        assert_eq!(e.cached_projection().lines()[0].visible_text(), "one");
        e.set_selection(TextSelection::caret(7)).unwrap();
        assert!(e.projection_cache.get().is_some());
        e.replace_text(e.replace_all_input("one", "two").unwrap())
            .unwrap();
        assert_eq!(e.cached_projection().lines()[0].visible_text(), "two");
        e.execute(Command::Undo).unwrap();
        assert_eq!(e.cached_projection().lines()[0].visible_text(), "one");
        e.execute(Command::Redo).unwrap();
        e.set_source_mode(true);
        assert_eq!(e.cached_projection().lines()[0].visible_text(), "**two**");
        e.set_source_mode(false);
        assert_eq!(e.cached_projection().lines()[0].visible_text(), "two");
    }

    #[test]
    fn outline_ignores_code_and_disambiguates_repeated_headings_in_both_modes() {
        let mut e = Editor::new("# **First** page!\n```\n# hidden\n```\n## First page!");
        let headings = e.outline();
        assert_eq!(headings.len(), 2);
        assert_eq!(headings[0].anchor, "first-page");
        assert_eq!(headings[1].anchor, "first-page-1");
        assert_eq!(headings[1].level, 2);
        assert_eq!(headings[1].offset, e.source().find("##").unwrap());
        e.set_source_mode(true);
        assert_eq!(e.outline(), headings);
    }

    #[test]
    fn find_and_replace_uses_literal_grapheme_safe_source_matches() {
        let source = "a\u{301} a [a](./a)";
        let mut e = Editor::new(source);
        assert!(e.find_all("").is_empty());
        assert_eq!(e.find_all("a").len(), 3);
        e.replace_text(e.replace_all_input("a", "**a**").unwrap())
            .unwrap();
        assert_eq!(e.source(), "a\u{301} **a** [**a**](./**a**)");
        e.execute(Command::Undo).unwrap();
        assert_eq!(e.source(), source);
    }

    #[test]
    fn source_mode_exposes_every_line_without_implicit_edits() {
        let source = "# **Title**\n| A | B |\n| --- | --- |\n- item";
        let mut e = Editor::new(source);
        e.set_selection(TextSelection::caret(e.len())).unwrap();
        e.set_source_mode(true);
        assert!(!e.can_undo());
        for line in e.projection().lines() {
            assert_eq!(line.visible_text(), line.source);
            assert!(line.table_cells().is_empty());
        }
        e.execute(Command::InsertNewline).unwrap();
        e.replace_text(TextInput::typing("**")).unwrap();
        assert_eq!(e.source(), format!("{source}\n**"));
        e.set_source_mode(false);
        e.execute(Command::Undo).unwrap();
        e.execute(Command::Undo).unwrap();
        assert_eq!(e.source(), source);
        assert_eq!(e.selection().head(), source.len());
    }

    #[test]
    fn grouped_typing_stops_at_paste_selection_changes_and_explicit_breaks() {
        let mut e = Editor::new("");
        for c in ["a", "b", "c"] {
            e.replace_text(TextInput::typing(c)).unwrap();
        }
        e.end_undo_group();
        e.replace_text(TextInput::typing("d")).unwrap();
        e.set_selection(TextSelection::caret(4)).unwrap();
        e.replace_text(TextInput::typing("e")).unwrap();
        e.replace_text(TextInput::literal("paste")).unwrap();
        for expected in ["abcde", "abcd", "abc", ""] {
            e.execute(Command::Undo).unwrap();
            assert_eq!(e.source(), expected);
        }
        e.execute(Command::Redo).unwrap();
        assert_eq!(e.source(), "abc");
    }

    #[test]
    fn repeated_or_reverted_marked_text_cannot_merge_with_an_earlier_edit() {
        for updates in [vec!["x", "z"], vec!["y", "x", "z"]] {
            let mut e = Editor::new("");
            e.replace_text(TextInput::literal("x")).unwrap();
            for update in updates {
                e.replace_text(TextInput::composition(update).replacing(TextRange::new(0, 1)))
                    .unwrap();
            }
            e.execute(Command::Undo).unwrap();
            assert_eq!(e.source(), "x");
            e.execute(Command::Undo).unwrap();
            assert_eq!(e.source(), "");
        }
    }

    #[test]
    fn identical_replacements_still_require_valid_grapheme_ranges() {
        let mut e = Editor::new("a\u{301}");
        let invalid = TextInput::literal("a")
            .replacing(TextRange::new(0, 1))
            .selecting_after(TextSelection::caret(0));
        assert_eq!(e.replace_text(invalid), Err(Error::InvalidBoundary));
        assert!(!e.can_undo());
    }

    #[test]
    fn korean_composition_undo_does_not_restore_partial_syllables() {
        let mut e = Editor::new("");
        for value in ["ㅎ", "하", "한", "한"] {
            e.replace_text(TextInput::composition(value).replacing(TextRange::new(0, e.len())))
                .unwrap();
        }
        e.execute(Command::Undo).unwrap();
        assert_eq!(e.source(), "");
        assert!(!e.can_undo());
        e.execute(Command::Redo).unwrap();
        assert_eq!(e.source(), "한");
    }

    #[test]
    fn code_is_literal_and_does_not_affect_later_markers() {
        for (source, pos) in [("```py\n\n```", 6), ("``", 1)] {
            let mut editor = Editor::new(source);
            editor.set_selection(TextSelection::caret(pos)).unwrap();
            for ch in "2 ** 3".chars() {
                editor
                    .replace_text(TextInput::typing(ch.to_string()))
                    .unwrap();
            }
            assert_eq!(&editor.source()[pos..], format!("2 ** 3{}", &source[pos..]));
        }
        for source in ["`2 ** 3` ", "```py\n2 ** 3\n```\n", "unfinished **\n"] {
            let mut e = Editor::new(source);
            e.set_selection(TextSelection::caret(e.len())).unwrap();
            e.replace_text(TextInput::typing("**")).unwrap();
            e.execute(Command::DeleteBackward).unwrap();
            assert_eq!(e.source(), source);
            for ch in "**note*".chars() {
                e.replace_text(TextInput::typing(ch.to_string())).unwrap();
            }
            assert_eq!(e.source(), format!("{source}**note**"));
            assert_eq!(e.selection().head(), e.len());
        }
    }

    #[test]
    fn crlf_documents_preserve_fences_lists_and_generated_line_endings() {
        let mut e = Editor::new("```py\r\n**literal**\r\n```\r\n- one");
        assert_eq!(e.projection().lines()[1].visible_text(), "**literal**");
        e.set_selection(TextSelection::caret(e.len())).unwrap();
        e.execute(Command::InsertNewline).unwrap();
        assert!(e.source().ends_with("- one\r\n- "));
        e.execute(Command::InsertNewline).unwrap();
        e.replace_text(TextInput::typing("```")).unwrap();
        assert!(e.source().ends_with("\r\n```\r\n\r\n```"));
        e.set_source_mode(true);
        e.execute(Command::InsertNewline).unwrap();
        assert!(e.source().ends_with("\r\n```\r\n\r\n\r\n```"));
    }

    #[test]
    fn code_language_can_be_edited_without_replacing_fences_or_metadata() {
        let mut e = Editor::new("~~~ rust extra\nlet n = 2;\n~~~");
        e.set_selection(TextSelection::caret(18)).unwrap();
        e.execute(Command::SelectCodeLanguage).unwrap();
        assert_eq!(e.selected_source(), Some("rust"));
        e.replace_text(TextInput::typing("js")).unwrap();
        assert_eq!(e.source(), "~~~ js extra\nlet n = 2;\n~~~");
        let mut e = Editor::new("");
        e.replace_text(TextInput::typing("```")).unwrap();
        e.execute(Command::SelectCodeLanguage).unwrap();
        e.replace_text(TextInput::typing("python")).unwrap();
        e.execute(Command::InsertNewline).unwrap();
        assert_eq!(e.source(), "```python\n\n```");
        assert_eq!(e.selection().head(), "```python\n".len());
    }

    #[test]
    fn fenced_lines_keep_indentation_without_list_or_quote_continuation() {
        let mut e = Editor::new("```\n  - item\n> text\n```");
        e.set_selection(TextSelection::caret(12)).unwrap();
        e.execute(Command::InsertNewline).unwrap();
        assert_eq!(e.source(), "```\n  - item\n  \n> text\n```");
        e.execute(Command::Indent).unwrap();
        assert_eq!(e.source(), "```\n  - item\n    \n> text\n```");
        e.execute(Command::Outdent).unwrap();
        assert_eq!(e.source(), "```\n  - item\n  \n> text\n```");
    }

    #[test]
    fn executes_text_and_markdown_commands_through_one_facade() {
        let mut editor = Editor::new("Hanji notes");
        editor.set_selection(TextSelection::new(6, 11)).unwrap();

        let update = editor.execute(Command::ToggleStrong).unwrap();

        assert!(update.text_changed());
        assert_eq!(editor.source(), "Hanji **notes**");
        assert_eq!(editor.selection(), TextSelection::new(8, 13));
    }

    #[test]
    fn distinguishes_typing_policy_from_literal_input() {
        let mut typing = Editor::new("*");
        typing.set_selection(TextSelection::caret(1)).unwrap();
        typing.replace_text(TextInput::typing("*")).unwrap();

        let mut literal = Editor::new("*");
        literal.set_selection(TextSelection::caret(1)).unwrap();
        literal.replace_text(TextInput::literal("*")).unwrap();

        assert_eq!(typing.source(), "****");
        assert_eq!(typing.selection(), TextSelection::caret(2));
        assert_eq!(literal.source(), "**");
        assert_eq!(literal.selection(), TextSelection::caret(2));
    }

    #[test]
    fn inserts_markdown_aware_newlines() {
        let mut editor = Editor::new("- item");
        editor.set_selection(TextSelection::caret(6)).unwrap();

        editor.execute(Command::InsertNewline).unwrap();

        assert_eq!(editor.source(), "- item\n- ");
        assert_eq!(editor.selection(), TextSelection::caret(9));
    }

    #[test]
    fn preserves_directional_selection_until_an_edit_resolves_it() {
        let mut editor = Editor::new("Hanji");

        editor.set_selection(TextSelection::new(5, 0)).unwrap();

        assert!(editor.selection().is_reversed());
        assert_eq!(editor.selection().range(), TextRange::new(0, 5));
    }

    #[test]
    fn exposes_projection_and_history_without_core_document_access() {
        let mut editor = Editor::new("# Hanji");
        editor.set_selection(TextSelection::caret(7)).unwrap();
        editor.replace_text(TextInput::typing(" editor")).unwrap();

        assert_eq!(
            editor.projection().lines()[0].visible_text(),
            "Hanji editor"
        );
        assert!(editor.can_undo());

        editor.execute(Command::Undo).unwrap();
        assert_eq!(editor.source(), "# Hanji");
        assert!(editor.can_redo());
    }

    #[test]
    fn keeps_deletion_inside_a_table_cell() {
        let mut editor = Editor::new("| Hanji | Ready |\n| --- | --- |");
        let cell = editor.projection().lines()[0].table_cells()[0];
        editor
            .set_selection(TextSelection::caret(cell.content_range.start))
            .unwrap();

        let update = editor.execute(Command::DeleteBackward).unwrap();

        assert!(!update.text_changed());
        assert_eq!(editor.source(), "| Hanji | Ready |\n| --- | --- |");
    }

    #[test]
    fn deletes_a_table_line_break_as_one_unit() {
        let mut editor = Editor::new("| Hanji<br>Editor | Ready |\n| --- | --- |");
        let caret = editor.source().find("<br>").unwrap() + "<br>".len();
        editor.set_selection(TextSelection::caret(caret)).unwrap();

        editor.execute(Command::DeleteBackward).unwrap();

        assert_eq!(editor.source(), "| HanjiEditor | Ready |\n| --- | --- |");
        assert_eq!(
            editor.selection(),
            TextSelection::caret(caret - "<br>".len())
        );
    }

    #[test]
    fn toggles_a_task_from_a_source_position() {
        let mut editor = Editor::new("- [ ] Task");

        editor.execute(Command::ToggleTaskAt(3)).unwrap();

        assert_eq!(editor.source(), "- [x] Task");
    }

    #[test]
    fn copies_complete_markdown_source_for_selected_table_cells() {
        let source = "| Name | Status |\n| --- | --- |\n| Hanji | Ready |";
        let mut editor = Editor::new(source);
        let projection = editor.projection();
        let first_cell = projection.lines()[0].table_cells()[0];
        let last_cell = projection.lines()[2].table_cells()[1];
        editor
            .set_selection(TextSelection::new(
                first_cell.content_range.start,
                last_cell.content_range.end,
            ))
            .unwrap();

        assert_eq!(editor.selected_source(), Some(source));
    }

    #[test]
    fn copies_only_partial_table_cell_source() {
        let mut editor = Editor::new("| Hanji | Ready |\n| --- | --- |");
        let cell = editor.projection().lines()[0].table_cells()[0];
        editor
            .set_selection(TextSelection::new(
                cell.content_range.start + 1,
                cell.content_range.end,
            ))
            .unwrap();

        assert_eq!(editor.selected_source(), Some("anji"));
    }

    #[test]
    fn maps_internal_errors_to_editor_owned_errors() {
        let mut editor = Editor::new("한지");

        assert_eq!(
            editor.set_selection(TextSelection::caret(1)),
            Err(Error::InvalidBoundary)
        );
        assert_eq!(
            editor.set_selection(TextSelection::caret(99)),
            Err(Error::InvalidRange)
        );
    }
}

#[cfg(test)]
mod pairing_tests {
    use super::*;
    fn type_keys(editor: &mut Editor, keys: &str) {
        for key in keys.chars() {
            editor
                .replace_text(TextInput::typing(key.to_string()))
                .unwrap();
        }
    }

    #[test]
    fn typed_stars_wrap_the_selected_content_of_each_line() {
        let source = "skip one  \r\n\r\n- [ ] task\r\n> two\r\n# heading rest";
        let mut editor = Editor::new(source);
        let end = source.find(" rest").unwrap();
        editor.set_selection(TextSelection::new(5, end)).unwrap();
        type_keys(&mut editor, "**");
        assert_eq!(
            editor.source(),
            "skip **one**  \r\n\r\n- [ ] **task**\r\n> **two**\r\n# **heading** rest"
        );
        assert_eq!(editor.selection(), TextSelection::new(5, end + 16));
        editor.execute(Command::Undo).unwrap();
        assert_eq!(
            editor.source(),
            "skip *one*  \r\n\r\n- [ ] *task*\r\n> *two*\r\n# *heading* rest"
        );
        editor.execute(Command::Undo).unwrap();
        assert_eq!(editor.source(), source);
        assert_eq!(editor.selection(), TextSelection::new(5, end));
    }

    #[test]
    fn multiline_wrapping_leaves_literal_and_structural_rows_alone() {
        let protected =
            "~~~md\nexample\n~~~\n<!-- draft -->\n[ref]: file.md\n---\n| a | b |\n| --- | --- |\n";
        for typed in [false, true] {
            let source = format!("{protected}one\n\ntwo");
            let mut editor = Editor::new(&source);
            editor
                .set_selection(TextSelection::new(0, source.len()))
                .unwrap();
            if typed {
                editor.replace_text(TextInput::typing("**")).unwrap();
            } else {
                editor.execute(Command::ToggleStrong).unwrap();
            }
            assert_eq!(editor.source(), format!("{protected}**one**\n\n**two**"));
            editor.execute(Command::Undo).unwrap();
            assert_eq!(editor.source(), source);
        }
        let mut editor = Editor::new(protected);
        editor
            .set_selection(TextSelection::new(0, protected.len()))
            .unwrap();
        editor.replace_text(TextInput::typing("*")).unwrap();
        assert_eq!(editor.source(), protected);
        assert!(!editor.document.can_undo());
    }

    #[test]
    fn typing_the_complete_closer_matches_literal_markdown() {
        for source in [
            "**bold**",
            "~~done~~",
            "***both***",
            "**one** and **two**.",
            "~~strike~~ then ***both***!",
            "before **🦀** after",
        ] {
            let mut editor = Editor::new("");
            type_keys(&mut editor, source);
            assert_eq!(editor.source(), source);
            assert_eq!(editor.selection(), TextSelection::caret(source.len()));
        }
    }

    #[test]
    fn skipping_a_closer_is_limited_to_the_current_typing_run() {
        for marker in ["**", "~~", "***"] {
            let source = format!("{marker}text{marker}");
            let mut editor = Editor::new(&source);
            editor
                .set_selection(TextSelection::caret(source.len() - marker.len()))
                .unwrap();
            type_keys(&mut editor, &marker[..1]);
            assert_eq!(editor.selection().head(), source.len());
            type_keys(&mut editor, &marker[1..]);
            assert_eq!(editor.source(), source);
            assert!(!editor.can_undo());
            type_keys(&mut editor, &marker[..1]);
            assert_eq!(editor.source(), format!("{source}{}", &marker[..1]));
        }
        for interrupt in [true, false] {
            let mut e = Editor::new("");
            type_keys(&mut e, "**bold*");
            if interrupt {
                e.set_selection(e.selection()).unwrap();
            } else {
                e.end_undo_group();
            }
            type_keys(&mut e, "*");
            assert_eq!(e.source(), "**bold***");
        }
    }

    #[test]
    fn paired_typing_and_deletion_respect_literal_rows() {
        for input in [
            "<!--\n|\n-->",
            "```md\n|\n```",
            "~~~\n|",
            "    |",
            "<!--\n```\n|\n-->",
        ] {
            let pos = input.find('|').unwrap();
            let mut e = Editor::new(input.replace('|', ""));
            e.set_selection(TextSelection::caret(pos)).unwrap();
            type_keys(&mut e, "![");
            assert_eq!(e.source(), input.replace('|', "!["));
            e.replace_text(TextInput::literal("]")).unwrap();
            e.set_selection(TextSelection::caret(pos + 2)).unwrap();
            e.execute(Command::DeleteBackward).unwrap();
            assert_eq!(e.source(), input.replace('|', "!]"));
        }
        let mut e = Editor::new("<!--\n```\n-->\n");
        e.set_selection(TextSelection::caret(e.len())).unwrap();
        type_keys(&mut e, "![");
        assert!(e.source().ends_with("![]()"));
    }

    #[test]
    fn a_third_star_extends_an_empty_pair_and_backspace_clears_it() {
        let mut e = Editor::new("");
        type_keys(&mut e, "***");
        assert_eq!(e.source(), "******");
        assert_eq!(e.selection().head(), 3);
        e.execute(Command::DeleteBackward).unwrap();
        assert_eq!(e.source(), "");
        e.execute(Command::Undo).unwrap();
        assert_eq!(e.source(), "******");
        assert_eq!(e.selection().head(), 3);
    }
    #[test]
    fn link_command_selects_only_the_shared_destination() {
        for label in ["[go]", "[go][]", "[here][go]", "![chart][go]"] {
            let s = format!("{label}\n\n[go]: <a b.md> \"Title\"");
            let mut e = Editor::new(&s);
            e.set_selection(TextSelection::caret(2)).unwrap();
            e.execute(Command::InsertLink).unwrap();
            assert_eq!(e.selected_source(), Some("a b.md"));
            assert_eq!(e.source(), s);
        }
    }

    #[test]
    fn pairs_skip_closers_and_keep_fence_completion() {
        for (input, expected) in [
            ("![x](a.png)", "![x](a.png)"),
            ("![alt][id]", "![alt][id]"),
            ("![alt][]", "![alt][]"),
            ("[a](b)", "[a](b)"),
            ("`x`", "`x`"),
            ("~~a~", "~~a~~"),
            ("```", "```\n\n```"),
            ("~~~", "~~~\n\n~~~"),
            (r"\[", r"\["),
        ] {
            let mut e = Editor::new("");
            type_keys(&mut e, input);
            assert_eq!(e.source(), expected, "{input}");
        }
        for keys in ["![", "[", "(", "~~", "`"] {
            let mut e = Editor::new("");
            type_keys(&mut e, keys);
            e.execute(Command::DeleteBackward).unwrap();
            assert_eq!(e.source(), "", "{keys}");
        }
    }
}

#[cfg(test)]
mod list_tests {
    use super::*;
    #[test]
    fn indent_follows_parent_width_and_keeps_children_attached() {
        for (src, nested) in [
            (
                "10. first\r\n11. second\r\n12. third",
                "10. first\r\n    1. second\r\n11. third",
            ),
            (
                "- first\n- second\n  - sub\n- third",
                "- first\n  - second\n    - sub\n- third",
            ),
            (
                "> 1. first\n> 2. second\n> 3. third",
                "> 1. first\n>    1. second\n> 2. third",
            ),
            (
                "- [ ] first\n- second\n  - sub",
                "- [ ] first\n  - second\n    - sub",
            ),
        ] {
            let mut e = Editor::new(src);
            let p = src.find("second").unwrap();
            e.set_selection(TextSelection::caret(p)).unwrap();
            e.execute(Command::Indent).unwrap();
            assert_eq!(e.source(), nested);
            assert_eq!(e.selection().head(), nested.find("second").unwrap());
            e.execute(Command::Outdent).unwrap();
            assert_eq!(e.source(), src);
            e.execute(Command::Undo).unwrap();
            assert_eq!(e.source(), nested);
            e.execute(Command::Undo).unwrap();
            assert_eq!(e.source(), src);
        }
    }

    #[test]
    fn empty_ordered_item_returns_to_its_parent_column() {
        let mut e = Editor::new("10. first\n    1. ");
        e.set_selection(TextSelection::caret(e.len())).unwrap();
        e.execute(Command::InsertNewline).unwrap();
        assert_eq!(e.source(), "10. first\n11. ");
    }
    #[test]
    fn enter_respects_prefix_boundaries_and_literal_rows() {
        for src in [
            "- task",
            "1. ordered",
            "> item",
            "> 3) quoted",
            "- [x] done",
        ] {
            let mut e = Editor::new(src);
            e.execute(Command::InsertNewline).unwrap();
            assert_eq!(e.source(), format!("\n{src}"));
            e.execute(Command::Undo).unwrap();
            assert_eq!(e.source(), src);
        }
        for src in ["```md\n- example", "<!--\n> example"] {
            let mut e = Editor::new(src);
            e.set_selection(TextSelection::caret(e.len())).unwrap();
            e.execute(Command::InsertNewline).unwrap();
            assert_eq!(e.source(), format!("{src}\n"));
        }
    }

    #[test]
    fn backspace_removes_one_marker_at_the_content_boundary() {
        for (prefix, expected) in [
            ("## ", ""),
            ("> > ", "> "),
            ("> 1. ", "> "),
            ("- [x] ", "- "),
            ("- ", ""),
        ] {
            let mut e = Editor::new(format!("{prefix}item"));
            e.set_selection(TextSelection::caret(prefix.len())).unwrap();
            e.execute(Command::DeleteBackward).unwrap();
            assert_eq!(e.source(), format!("{expected}item"));
            assert_eq!(e.selection().head(), expected.len());
            e.execute(Command::Undo).unwrap();
            assert_eq!(e.source(), format!("{prefix}item"));
            e.set_source_mode(true);
            e.execute(Command::DeleteBackward).unwrap();
            assert_eq!(e.source(), format!("{}item", &prefix[..prefix.len() - 1]));
        }
    }

    #[test]
    fn quoted_numbering_stops_at_the_quote_boundary() {
        let src = "1. a\r\n> 8. b\r\n> 9. c\r\n> > 4. d\r\n2. e";
        let mut e = Editor::new(src);
        e.set_selection(TextSelection::caret(src.find('b').unwrap() + 1))
            .unwrap();
        e.execute(Command::InsertNewline).unwrap();
        assert_eq!(
            e.source(),
            "1. a\r\n> 8. b\r\n> 9. \r\n> 10. c\r\n> > 4. d\r\n2. e"
        );
        e.execute(Command::Undo).unwrap();
        assert_eq!(e.source(), src);
    }
    #[test]
    fn renumber_siblings_in_one_undo_across_nested_items() {
        let s = "8. a\r\n9. b\r\n  1. sub\r\n10. c\r\n\r\n7. other";
        let mut e = Editor::new(s);
        e.set_selection(TextSelection::caret(4)).unwrap();
        e.execute(Command::InsertNewline).unwrap();
        assert_eq!(
            e.source(),
            "8. a\r\n9. \r\n10. b\r\n  1. sub\r\n11. c\r\n\r\n7. other"
        );
        e.execute(Command::Undo).unwrap();
        assert_eq!(e.source(), s);
        let mut e = Editor::new("1) a\n2) b\n3) c");
        e.set_selection(TextSelection::caret(9)).unwrap();
        e.execute(Command::Indent).unwrap();
        assert_eq!(e.source(), "1) a\n   1) b\n2) c");
        e.execute(Command::Outdent).unwrap();
        assert_eq!(e.source(), "1) a\n2) b\n3) c");
        e.set_selection(TextSelection::new(5, 10)).unwrap();
        e.execute(Command::DeleteForward).unwrap();
        assert_eq!(e.source(), "1) a\n2) c");
    }
}

#[test]
fn quoted_tasks_continue_then_exit_one_level_at_a_time() {
    let mut e = Editor::new("> > - [x] done");
    assert_eq!(e.projection().lines()[0].visible_text(), "done");
    e.set_selection(TextSelection::caret(e.len())).unwrap();
    for expected in ["> > - [ ] ", "> > ", "> ", ""] {
        e.execute(Command::InsertNewline).unwrap();
        assert_eq!(e.source(), format!("> > - [x] done\n{expected}"));
    }
}
