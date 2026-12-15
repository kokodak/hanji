use hanji_core::{Document, EditError, Selection, TextEdit, TextRange, Transaction};

use crate::projection::{MarkdownIndex, MarkdownInline, MarkdownMarkerRanges, project_document};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkdownCommand {
    ToggleStrong,
    ToggleEmphasis,
    ToggleCode,
    InsertLink,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkdownCommandError {
    Edit(EditError),
    MultipleSelectionsUnsupported,
}

impl From<EditError> for MarkdownCommandError {
    fn from(error: EditError) -> Self {
        Self::Edit(error)
    }
}

pub fn execute_markdown_command(
    document: &mut Document,
    command: MarkdownCommand,
) -> Result<bool, MarkdownCommandError> {
    let plan = MarkdownIndex::new(document, false).plan_command(document, command)?;
    plan.apply(document)
}

/// The owned result of inspecting a selection. Apply it to the unchanged
/// document after releasing any projections that borrow its text.
#[derive(Debug, PartialEq, Eq)]
pub enum MarkdownCommandPlan {
    Ignore,
    Select(Selection),
    Edit(Transaction),
}

impl MarkdownCommandPlan {
    fn apply(self, document: &mut Document) -> Result<bool, MarkdownCommandError> {
        match self {
            Self::Ignore => return Ok(false),
            Self::Select(selection) => document.set_selection(selection)?,
            Self::Edit(transaction) => {
                document.apply(transaction)?;
            }
        }
        Ok(true)
    }
}

impl MarkdownIndex {
    pub fn execute_command(
        &self,
        document: &mut Document,
        command: MarkdownCommand,
    ) -> Result<bool, MarkdownCommandError> {
        self.plan_command(document, command)?.apply(document)
    }

    pub fn plan_command(
        &self,
        document: &Document,
        command: MarkdownCommand,
    ) -> Result<MarkdownCommandPlan, MarkdownCommandError> {
        if !self.matches_markdown(document) {
            return Self::new(document, false).plan_command(document, command);
        }
        match command {
            MarkdownCommand::ToggleStrong => toggle_delimited(document, "**", self),
            MarkdownCommand::ToggleEmphasis => toggle_delimited(document, "*", self),
            MarkdownCommand::ToggleCode => toggle_delimited(document, "`", self),
            MarkdownCommand::InsertLink => insert_link_at_selection(document, self),
        }
    }
}

pub fn toggle_strong(document: &mut Document) -> Result<bool, MarkdownCommandError> {
    execute_markdown_command(document, MarkdownCommand::ToggleStrong)
}

pub fn toggle_emphasis(document: &mut Document) -> Result<bool, MarkdownCommandError> {
    execute_markdown_command(document, MarkdownCommand::ToggleEmphasis)
}

pub fn toggle_code(document: &mut Document) -> Result<bool, MarkdownCommandError> {
    execute_markdown_command(document, MarkdownCommand::ToggleCode)
}

pub fn insert_link(document: &mut Document) -> Result<bool, MarkdownCommandError> {
    execute_markdown_command(document, MarkdownCommand::InsertLink)
}

fn insert_link_at_selection(
    document: &Document,
    index: &MarkdownIndex,
) -> Result<MarkdownCommandPlan, MarkdownCommandError> {
    let range = single_selection_range(document)?;
    if let Some(destination) = existing_link_destination_range(index, range) {
        return Ok(MarkdownCommandPlan::Select(Selection::single(destination)));
    }
    if range.is_empty() {
        return Ok(MarkdownCommandPlan::Edit(
            Transaction::replace(range, "[](https://)")
                .with_selection_after(Selection::caret(range.start + 1)),
        ));
    }
    let Some((replacement, selection_after)) = link_replacement(document.text(), range) else {
        return Ok(MarkdownCommandPlan::Ignore);
    };
    Ok(MarkdownCommandPlan::Edit(
        Transaction::replace(range, replacement)
            .with_selection_after(Selection::single(selection_after)),
    ))
}

fn toggle_delimited(
    document: &Document,
    marker: &'static str,
    index: &MarkdownIndex,
) -> Result<MarkdownCommandPlan, MarkdownCommandError> {
    let range = single_selection_range(document)?;
    if range.is_empty() {
        let pos = range.start;
        let before = &document.text()[..pos];
        let after = &document.text()[pos..];
        if before.ends_with(marker) && after.starts_with(marker) {
            return Ok(MarkdownCommandPlan::Edit(
                Transaction::replace(TextRange::new(pos - marker.len(), pos + marker.len()), "")
                    .with_selection_after(Selection::caret(pos - marker.len())),
            ));
        }
        if after.starts_with(marker) && before.rsplit('\n').next().unwrap_or("").contains(marker) {
            return Ok(MarkdownCommandPlan::Select(Selection::caret(
                pos + marker.len(),
            )));
        }
        return Ok(MarkdownCommandPlan::Edit(
            Transaction::replace(range, marker.repeat(2))
                .with_selection_after(Selection::caret(pos + marker.len())),
        ));
    }
    if document.text()[range.start..range.end].contains('\n') {
        return format_lines(document, range, marker, index);
    }

    let transaction = if let Some(toggle) = marker_toggle(document, range, marker, index) {
        let start = toggle.outer.start + toggle.marker.len();
        let selected = TextRange::new(start, start + toggle.inner.len());
        Transaction::replace(toggle.outer, toggle.replacement(document))
            .with_selection_after(Selection::single(selected))
    } else {
        let Some((replacement, selection_after)) =
            wrapped_selection_replacement(document.text(), range, marker)
        else {
            return Ok(MarkdownCommandPlan::Ignore);
        };
        Transaction::replace(range, replacement)
            .with_selection_after(Selection::single(selection_after))
    };
    Ok(MarkdownCommandPlan::Edit(transaction))
}

fn format_lines(
    document: &Document,
    selection: TextRange,
    marker: &str,
    index: &MarkdownIndex,
) -> Result<MarkdownCommandPlan, MarkdownCommandError> {
    let mut targets = Vec::new();
    for range in index.formatting_ranges(selection)? {
        let toggle = marker_toggle(document, range, marker, index);
        targets.push((range, toggle));
    }
    if targets.is_empty() {
        return Ok(MarkdownCommandPlan::Ignore);
    }
    let remove = targets
        .iter()
        .all(|(_, toggle)| toggle.is_some_and(|t| t.active));
    let mut end = selection.end;
    let mut edits = Vec::new();
    for (range, toggle) in targets {
        let replacement = if let Some(toggle) = toggle {
            if toggle.active && !remove {
                continue;
            }
            toggle.replacement(document)
        } else {
            wrapped_selection_replacement(document.text(), range, marker)
                .unwrap()
                .0
        };
        end = end - range.len() + replacement.len();
        edits.push(TextEdit::replace(range, replacement));
    }
    Ok(MarkdownCommandPlan::Edit(Transaction::new(
        edits,
        Some(Selection::single(TextRange::new(selection.start, end))),
    )))
}

fn wrapped_selection_replacement(
    text: &str,
    range: TextRange,
    marker: &str,
) -> Option<(String, TextRange)> {
    if range.is_empty() {
        return None;
    }

    let selected = text.get(range.start..range.end)?;
    let content = if should_flatten_inner_markers(marker) && selected.contains(marker) {
        flatten_inner_markers(selected, marker)
    } else {
        selected.to_string()
    };
    let marker = if marker == "`" && content.contains('`') {
        let longest = content.split(|c| c != '`').map(str::len).max().unwrap_or(0);
        "`".repeat(longest + 1)
    } else {
        marker.to_owned()
    };
    let replacement = format!("{marker}{content}{marker}");
    let selection_start = range.start + marker.len();
    let selection_end = selection_start + content.len();

    Some((replacement, TextRange::new(selection_start, selection_end)))
}

fn should_flatten_inner_markers(marker: &str) -> bool {
    matches!(marker, "*" | "**" | "***" | "~~")
}

fn flatten_inner_markers(source: &str, marker: &str) -> String {
    let document = Document::new(source);
    let projection = project_document(&document);
    let mut ranges = Vec::new();

    for line in projection.lines() {
        for markers in line.style_marker_ranges() {
            push_matching_marker_ranges(source, marker, markers, &mut ranges);
        }

        for inline in &line.inlines {
            if let Some(markers) = inline_marker_ranges(inline.kind, marker) {
                push_matching_marker_ranges(source, marker, markers, &mut ranges);
            }

            if let Some(markers) = inline.style_markers {
                push_matching_marker_ranges(source, marker, markers, &mut ranges);
            }
        }
    }

    remove_ranges(source, ranges)
}

fn inline_marker_ranges(kind: MarkdownInline, marker: &str) -> Option<MarkdownMarkerRanges> {
    match (marker, kind) {
        ("*", MarkdownInline::Emphasis { markers })
        | ("**", MarkdownInline::Strong { markers })
        | ("~~", MarkdownInline::Strikethrough { markers }) => Some(markers),
        _ => None,
    }
}

fn push_matching_marker_ranges(
    source: &str,
    marker: &str,
    markers: MarkdownMarkerRanges,
    ranges: &mut Vec<TextRange>,
) {
    if source.get(markers.opening.start..markers.opening.end) == Some(marker)
        && source.get(markers.closing.start..markers.closing.end) == Some(marker)
    {
        ranges.push(markers.opening);
        ranges.push(markers.closing);
    }
}

fn remove_ranges(source: &str, mut ranges: Vec<TextRange>) -> String {
    if ranges.is_empty() {
        return source.to_string();
    }

    ranges.sort_by_key(|range| (range.start, range.end));
    ranges.dedup();

    let mut text = String::with_capacity(source.len());
    let mut copied_until = 0;
    for range in ranges {
        if range.start < copied_until {
            continue;
        }

        text.push_str(&source[copied_until..range.start]);
        copied_until = range.end;
    }
    text.push_str(&source[copied_until..]);

    text
}

fn existing_link_destination_range(index: &MarkdownIndex, range: TextRange) -> Option<TextRange> {
    let line = index.line_at_offset(range.start)?;
    for inline in &line.inlines {
        let (MarkdownInline::Link { markers } | MarkdownInline::Image { markers }) = inline.kind
        else {
            continue;
        };
        let link_range = TextRange::new(markers.opening.start, markers.closing.end);
        if range_targets_source(range, link_range) {
            return Some(
                line.reference_destination_range(inline.content_range.start)
                    .unwrap_or(markers.destination),
            );
        }
    }
    None
}

fn range_targets_source(range: TextRange, source: TextRange) -> bool {
    if range.is_empty() {
        source.start <= range.start && range.start <= source.end
    } else {
        source.start <= range.start && range.end <= source.end
    }
}

fn link_replacement(text: &str, range: TextRange) -> Option<(String, TextRange)> {
    const PLACEHOLDER_DESTINATION: &str = "https://";

    let selected = text.get(range.start..range.end)?;
    if selected.contains('\n') {
        return None;
    }

    let replacement = format!("[{selected}]({PLACEHOLDER_DESTINATION})");
    let destination_start = range.start + "[".len() + selected.len() + "](".len();
    let destination_end = destination_start + PLACEHOLDER_DESTINATION.len();

    Some((
        replacement,
        TextRange::new(destination_start, destination_end),
    ))
}

fn single_selection_range(document: &Document) -> Result<TextRange, MarkdownCommandError> {
    let ranges = document.selection().ranges();

    if ranges.len() != 1 {
        return Err(MarkdownCommandError::MultipleSelectionsUnsupported);
    }

    Ok(ranges[0])
}

#[derive(Clone, Copy)]
struct MarkerToggle {
    outer: TextRange,
    inner: TextRange,
    marker: &'static str,
    active: bool,
}

impl MarkerToggle {
    fn replacement(self, document: &Document) -> String {
        let text = &document.text()[self.inner.start..self.inner.end];
        format!("{}{text}{}", self.marker, self.marker)
    }
}

fn marker_toggle(
    document: &Document,
    range: TextRange,
    marker: &str,
    index: &MarkdownIndex,
) -> Option<MarkerToggle> {
    let line = index.line_at_offset(range.start)?;
    let pairs = line
        .style_marker_ranges()
        .chain(line.inlines.iter().filter_map(|inline| match inline.kind {
            MarkdownInline::Strong { markers }
            | MarkdownInline::Emphasis { markers }
            | MarkdownInline::Code { markers } => Some(markers),
            _ => None,
        }));
    for pair in pairs {
        let current = &document.text()[pair.opening.start..pair.opening.end];
        if current != marker
            && !(current.starts_with(['*', '_']) && marker.starts_with('*'))
            && !(marker == "`" && current.starts_with('`'))
        {
            continue;
        }
        let outer = TextRange::new(pair.opening.start, pair.closing.end);
        let inner = TextRange::new(pair.opening.end, pair.closing.start);
        if range == outer || range == inner {
            let (marker, active) = match (current, marker) {
                ("__", "*") | ("_", "**") => ("___", false),
                ("___", "*") => ("__", true),
                ("___", "**") => ("_", true),
                ("**", "*") | ("*", "**") => ("***", false),
                ("***", "*") => ("**", true),
                ("***", "**") => ("*", true),
                _ => ("", true),
            };
            return Some(MarkerToggle {
                outer,
                inner,
                marker,
                active,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiline_formatting_preserves_lists_and_line_endings() {
        let source = "- one\r\n- two\r\n\r\n> three";
        let mut d = Document::new(source);
        d.set_selection(Selection::single(TextRange::new(0, d.len())))
            .unwrap();
        toggle_strong(&mut d).unwrap();
        assert_eq!(d.text(), "- **one**\r\n- **two**\r\n\r\n> **three**");
        toggle_strong(&mut d).unwrap();
        assert_eq!(d.text(), source);
    }

    #[test]
    fn multiline_toggles_keep_other_styles_and_respect_distinct_pairs() {
        for (source, command, formatted, cleared) in [
            (
                "**one**\n__two__",
                MarkdownCommand::ToggleEmphasis,
                "***one***\n___two___",
                "**one**\n__two__",
            ),
            (
                "*one*\n_two_",
                MarkdownCommand::ToggleStrong,
                "***one***\n___two___",
                "*one*\n_two_",
            ),
            (
                "**one** and **two**\n**three**",
                MarkdownCommand::ToggleStrong,
                "**one and two**\n**three**",
                "one and two\nthree",
            ),
            (
                "__one__\nplain\n*three*",
                MarkdownCommand::ToggleStrong,
                "__one__\n**plain**\n***three***",
                "one\nplain\n*three*",
            ),
        ] {
            let mut d = Document::new(source);
            d.set_selection(Selection::single(TextRange::new(0, d.len())))
                .unwrap();
            execute_markdown_command(&mut d, command).unwrap();
            assert_eq!(d.text(), formatted);
            assert_eq!(d.selection().primary(), TextRange::new(0, formatted.len()));
            execute_markdown_command(&mut d, command).unwrap();
            assert_eq!(d.text(), cleared);
            d.undo().unwrap();
            assert_eq!(d.text(), formatted);
            d.undo().unwrap();
            assert_eq!(d.text(), source);
        }
    }

    #[test]
    fn toggling_emphasis_and_strong_commutes_and_preserves_selection() {
        for first in [
            MarkdownCommand::ToggleStrong,
            MarkdownCommand::ToggleEmphasis,
        ] {
            let second = if first == MarkdownCommand::ToggleStrong {
                MarkdownCommand::ToggleEmphasis
            } else {
                MarkdownCommand::ToggleStrong
            };
            let mut d = Document::new("note");
            d.set_selection(Selection::single(TextRange::new(0, 4)))
                .unwrap();
            for command in [first, second] {
                execute_markdown_command(&mut d, command).unwrap();
            }
            assert_eq!(d.text(), "***note***");
            assert_eq!(d.selection().primary(), TextRange::new(3, 7));
            for command in [first, second] {
                execute_markdown_command(&mut d, command).unwrap();
            }
            assert_eq!(d.text(), "note");
        }
    }

    #[test]
    fn separate_spans_do_not_form_one_outer_pair() {
        let mut d = Document::new("**one** and **two**");
        d.set_selection(Selection::single(TextRange::new(0, d.len())))
            .unwrap();
        toggle_strong(&mut d).unwrap();
        assert_eq!(d.text(), "**one and two**");
    }

    #[test]
    fn toggle_strong_wraps_selection() {
        let mut document = Document::new("Hanji notes");
        document
            .set_selection(Selection::single(TextRange::new(6, 11)))
            .unwrap();

        toggle_strong(&mut document).unwrap();

        assert_eq!(document.text(), "Hanji **notes**");
        assert_eq!(document.selection().primary(), TextRange::new(8, 13));
    }

    #[test]
    fn toggle_strong_flattens_inner_strong_spans() {
        let source = "Capture **the** **thought** with Hanji.";
        let expected = "**Capture the thought with Hanji.**";
        let mut document = Document::new(source);
        document
            .set_selection(Selection::single(TextRange::new(0, source.len())))
            .unwrap();

        toggle_strong(&mut document).unwrap();

        assert_eq!(document.text(), expected);
        assert_eq!(
            document.selection().primary(),
            TextRange::new("**".len(), expected.len() - "**".len())
        );
    }

    #[test]
    fn toggle_strong_flattens_inner_strong_spans_without_touching_code() {
        let source = "Capture **the** **thought** with `Hanji` and `**literal**`.";
        let expected = "**Capture the thought with `Hanji` and `**literal**`.**";
        let mut document = Document::new(source);
        document
            .set_selection(Selection::single(TextRange::new(0, source.len())))
            .unwrap();

        toggle_strong(&mut document).unwrap();

        assert_eq!(document.text(), expected);
        assert_eq!(
            document.selection().primary(),
            TextRange::new("**".len(), expected.len() - "**".len())
        );
    }

    #[test]
    fn toggle_strong_unwraps_when_selection_is_inside_markers() {
        let mut document = Document::new("Hanji **notes**");
        document
            .set_selection(Selection::single(TextRange::new(8, 13)))
            .unwrap();

        toggle_strong(&mut document).unwrap();

        assert_eq!(document.text(), "Hanji notes");
        assert_eq!(document.selection().primary(), TextRange::new(6, 11));
    }

    #[test]
    fn toggle_strong_unwraps_when_selection_includes_markers() {
        let mut document = Document::new("Hanji **notes**");
        document
            .set_selection(Selection::single(TextRange::new(6, 15)))
            .unwrap();

        toggle_strong(&mut document).unwrap();

        assert_eq!(document.text(), "Hanji notes");
        assert_eq!(document.selection().primary(), TextRange::new(6, 11));
    }

    #[test]
    fn toggle_strong_handles_korean_selection() {
        let mut document = Document::new("한지 노트");
        document
            .set_selection(Selection::single(TextRange::new(
                "한지 ".len(),
                "한지 노트".len(),
            )))
            .unwrap();

        toggle_strong(&mut document).unwrap();

        assert_eq!(document.text(), "한지 **노트**");
    }

    #[test]
    fn toggle_strong_starts_and_cancels_an_empty_span() {
        let mut document = Document::new("Hanji");
        assert!(toggle_strong(&mut document).unwrap());
        assert_eq!(document.text(), "****Hanji");
        assert_eq!(document.selection().primary(), TextRange::caret(2));
        toggle_strong(&mut document).unwrap();
        assert_eq!(document.text(), "Hanji");
    }

    #[test]
    fn execute_markdown_command_dispatches_toggle_strong() {
        let mut document = Document::new("Hanji notes");
        document
            .set_selection(Selection::single(TextRange::new(6, 11)))
            .unwrap();

        execute_markdown_command(&mut document, MarkdownCommand::ToggleStrong).unwrap();

        assert_eq!(document.text(), "Hanji **notes**");
    }

    #[test]
    fn toggle_emphasis_wraps_selection() {
        let mut document = Document::new("Hanji notes");
        document
            .set_selection(Selection::single(TextRange::new(6, 11)))
            .unwrap();

        toggle_emphasis(&mut document).unwrap();

        assert_eq!(document.text(), "Hanji *notes*");
        assert_eq!(document.selection().primary(), TextRange::new(7, 12));
    }

    #[test]
    fn toggle_emphasis_flattens_inner_emphasis_spans() {
        let source = "Capture *the* *thought* with Hanji.";
        let expected = "*Capture the thought with Hanji.*";
        let mut document = Document::new(source);
        document
            .set_selection(Selection::single(TextRange::new(0, source.len())))
            .unwrap();

        toggle_emphasis(&mut document).unwrap();

        assert_eq!(document.text(), expected);
        assert_eq!(
            document.selection().primary(),
            TextRange::new("*".len(), expected.len() - "*".len())
        );
    }

    #[test]
    fn toggle_emphasis_unwraps_when_selection_is_inside_markers() {
        let mut document = Document::new("Hanji *notes*");
        document
            .set_selection(Selection::single(TextRange::new(7, 12)))
            .unwrap();

        toggle_emphasis(&mut document).unwrap();

        assert_eq!(document.text(), "Hanji notes");
        assert_eq!(document.selection().primary(), TextRange::new(6, 11));
    }

    #[test]
    fn toggle_emphasis_unwraps_when_selection_includes_markers() {
        let mut document = Document::new("Hanji *notes*");
        document
            .set_selection(Selection::single(TextRange::new(6, 13)))
            .unwrap();

        toggle_emphasis(&mut document).unwrap();

        assert_eq!(document.text(), "Hanji notes");
        assert_eq!(document.selection().primary(), TextRange::new(6, 11));
    }

    #[test]
    fn execute_markdown_command_dispatches_toggle_emphasis() {
        let mut document = Document::new("Hanji notes");
        document
            .set_selection(Selection::single(TextRange::new(6, 11)))
            .unwrap();

        execute_markdown_command(&mut document, MarkdownCommand::ToggleEmphasis).unwrap();

        assert_eq!(document.text(), "Hanji *notes*");
    }

    #[test]
    fn toggle_code_wraps_selection() {
        let mut document = Document::new("Use code");
        document
            .set_selection(Selection::single(TextRange::new(4, 8)))
            .unwrap();

        toggle_code(&mut document).unwrap();

        assert_eq!(document.text(), "Use `code`");
        assert_eq!(document.selection().primary(), TextRange::new(5, 9));
    }

    #[test]
    fn toggle_code_unwraps_when_selection_is_inside_markers() {
        let mut document = Document::new("Use `code`");
        document
            .set_selection(Selection::single(TextRange::new(5, 9)))
            .unwrap();

        toggle_code(&mut document).unwrap();

        assert_eq!(document.text(), "Use code");
        assert_eq!(document.selection().primary(), TextRange::new(4, 8));
    }

    #[test]
    fn toggle_code_unwraps_when_selection_includes_markers() {
        let mut document = Document::new("Use `code`");
        document
            .set_selection(Selection::single(TextRange::new(4, 10)))
            .unwrap();

        toggle_code(&mut document).unwrap();

        assert_eq!(document.text(), "Use code");
        assert_eq!(document.selection().primary(), TextRange::new(4, 8));
    }

    #[test]
    fn toggle_code_handles_korean_selection() {
        let mut document = Document::new("한지 코드");
        document
            .set_selection(Selection::single(TextRange::new(
                "한지 ".len(),
                "한지 코드".len(),
            )))
            .unwrap();

        toggle_code(&mut document).unwrap();

        assert_eq!(document.text(), "한지 `코드`");
    }

    #[test]
    fn toggle_code_handles_emoji_selection() {
        let text = "Flag 🇰🇷";
        let mut document = Document::new(text);
        let selection_start = "Flag ".len();
        let selection_end = text.len();
        document
            .set_selection(Selection::single(TextRange::new(
                selection_start,
                selection_end,
            )))
            .unwrap();

        toggle_code(&mut document).unwrap();

        assert_eq!(document.text(), "Flag `🇰🇷`");
        assert_eq!(
            document.selection().primary(),
            TextRange::new(selection_start + 1, selection_end + 1)
        );
    }

    #[test]
    fn toggle_code_starts_and_cancels_an_empty_span() {
        let mut document = Document::new("Hanji");
        assert!(toggle_code(&mut document).unwrap());
        assert_eq!(document.text(), "``Hanji");
        assert_eq!(document.selection().primary(), TextRange::caret(1));
        toggle_code(&mut document).unwrap();
        assert_eq!(document.text(), "Hanji");
    }

    #[test]
    fn execute_markdown_command_dispatches_toggle_code() {
        let mut document = Document::new("Use code");
        document
            .set_selection(Selection::single(TextRange::new(4, 8)))
            .unwrap();

        execute_markdown_command(&mut document, MarkdownCommand::ToggleCode).unwrap();

        assert_eq!(document.text(), "Use `code`");
    }

    #[test]
    fn insert_link_wraps_selection_and_selects_destination_placeholder() {
        let mut document = Document::new("Read Hanji");
        document
            .set_selection(Selection::single(TextRange::new(5, 10)))
            .unwrap();

        insert_link(&mut document).unwrap();

        assert_eq!(document.text(), "Read [Hanji](https://)");
        assert_eq!(
            document.selection().primary(),
            TextRange::new("Read [Hanji](".len(), "Read [Hanji](https://".len())
        );
    }

    #[test]
    fn insert_link_handles_korean_selection() {
        let text = "Read 한지";
        let mut document = Document::new(text);
        document
            .set_selection(Selection::single(TextRange::new("Read ".len(), text.len())))
            .unwrap();

        insert_link(&mut document).unwrap();

        assert_eq!(document.text(), "Read [한지](https://)");
    }

    #[test]
    fn insert_link_selects_existing_link_destination_without_changing_text() {
        let source = "Read [Hanji](https://hanji.local) today";
        let mut document = Document::new(source);
        document
            .set_selection(Selection::single(TextRange::new(
                "Read [".len(),
                "Read [Hanji".len(),
            )))
            .unwrap();

        insert_link(&mut document).unwrap();

        assert_eq!(document.text(), source);
        assert_eq!(
            document.selection().primary(),
            TextRange::new(
                "Read [Hanji](".len(),
                "Read [Hanji](https://hanji.local".len()
            )
        );
    }

    #[test]
    fn insert_link_starts_a_label_but_rejects_multiline_selection() {
        let mut document = Document::new("Read Hanji");
        document.set_selection(Selection::caret(5)).unwrap();

        assert!(insert_link(&mut document).unwrap());
        assert_eq!(document.text(), "Read [](https://)Hanji");
        assert_eq!(document.selection().primary(), TextRange::caret(6));

        let mut multiline = Document::new("Read\nHanji");
        multiline
            .set_selection(Selection::single(TextRange::new(0, "Read\nHanji".len())))
            .unwrap();

        assert!(!insert_link(&mut multiline).unwrap());
        assert_eq!(multiline.text(), "Read\nHanji");
    }

    #[test]
    fn execute_markdown_command_dispatches_insert_link() {
        let mut document = Document::new("Read Hanji");
        document
            .set_selection(Selection::single(TextRange::new(5, 10)))
            .unwrap();

        execute_markdown_command(&mut document, MarkdownCommand::InsertLink).unwrap();

        assert_eq!(document.text(), "Read [Hanji](https://)");
    }

    #[test]
    fn rejects_multiple_selections_for_now() {
        let mut document = Document::new("Hanji");
        document
            .set_selection(
                Selection::new(vec![TextRange::caret(0), TextRange::caret(5)], 0).unwrap(),
            )
            .unwrap();

        let error = toggle_strong(&mut document).unwrap_err();

        assert_eq!(error, MarkdownCommandError::MultipleSelectionsUnsupported);
        assert_eq!(document.text(), "Hanji");
    }
}
