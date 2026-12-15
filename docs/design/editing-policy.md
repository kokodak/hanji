# Editing Policy

Status: Current

Editing policy translates user intent into deterministic source edits. The same policy must run for the GPUI app and future web adapters.

## Input Origins

Text replacement distinguishes three origins:

- `Typing` is interactive input and may apply Markdown completion, wrapping, or marker skipping.
- `Literal` preserves the supplied source exactly and is used for paste.
- `Composition` replaces the current marked range literally and groups intermediate versions for Undo.

Adjacent typing is grouped until a command, paste, selection change, marker operation, save, or explicit break. The desktop adapter breaks a run after one second of inactivity.

This distinction prevents paste or intermediate composition text from triggering autocomplete. A new input mode should be added only when it changes engine-owned semantics such as history grouping.

## Logical Commands

Commands express intent independently of keys or widgets:

- deletion by grapheme, word, or line;
- newline;
- list indentation and outdentation;
- strong, emphasis, inline code, and link formatting;
- task toggling at a source offset;
- undo and redo.

Text insertion is not a command. All inserted platform text uses `TextInput`, keeping typing policy on the only insertion path.

## Marker Input

Typing policy currently supports:

- inserting a closing strong marker after a completed opening marker;
- inserting a matching closing backtick or tilde fence;
- moving over a complete strong, strong-emphasis or strikethrough closer on the first matching keystroke;
- removing an empty generated strong pair with Backspace;
- wrapping a selection with supported delimiter input while preserving the selection;
- leaving ambiguous, malformed, or unsupported marker input as literal source.

Marker matching is confined to the current line and skips inline code and escaped stars. Inside fenced code, Enter keeps the indentation and Tab or Shift Tab changes it by two spaces. List and quote continuation are inactive there.

Autocomplete must preserve unrelated Markdown. A typing run can finish spelling a closer it just crossed without inserting those characters again. Only the remaining matching characters at that caret are consumed. Moving the selection, ending the run, issuing a command, pasting, or starting composition clears this allowance. It never changes the saved document or creates an undo entry.

## Structural Newline Policy

Generated newlines follow the first line ending in the document (LF or CRLF), defaulting to LF. Neither byte of CRLF is part of the projected line. Pasted source keeps its own line endings.

- A non-empty blockquote continues with the same marker.
- An empty blockquote marker exits the blockquote.
- A non-empty list item continues with the corresponding marker.
- Ordered lists advance the displayed number.
- Task list items continue as unchecked tasks.
- An empty nested list item first removes one indentation level.
- An empty top-level list marker exits the list.
- A table cell newline inserts the source representation used for an in-cell line break rather than splitting the Markdown row.

## Formatting Commands

Inline formatting stays on one source line. For a multiline selection, both shortcuts and typed inline markers target the nonempty selected content of each eligible line. Block prefixes, surrounding whitespace, and line endings stay outside the wrappers. Literal blocks, reference definitions, rules, and tables are skipped. The resulting multiline selection includes the wrappers so a second typed star can extend each pair. Explicit fence input still wraps the whole selection.

Formatting commands carry stronger semantic intent than raw delimiter typing. They may replace an equivalent recognized wrapper while preserving other syntax. Bold and italic toggle independently on an exact projected span, including combined triple markers. A multiline shortcut removes a style if every target has it. Otherwise it adds the style to the remaining targets. Separate spans at opposite ends of a line do not form a single wrapper.

The link command wraps selected single-line source with a placeholder destination. Inside an existing link it selects the destination without changing source.

## Tables and Source-Aware Interaction

Table policy uses projected cell ranges to:

- keep deletion and caret movement within valid cell boundaries;
- represent an in-cell line break as `<br>` source;
- navigate across cells without treating hidden separators as ordinary visible text;
- expand copy ranges when a visual cell selection must include its structural source.

The renderer supplies hit-tested intent; `hanji-markdown` plans source edits; `hanji-editor` coordinates selection and mutation.

## Selection, Navigation, and Clipboard

- Horizontal movement crosses line breaks at grapheme boundaries. Table navigation skips in-cell breaks and confines word movement to the cell in preview.
- Pixel-based vertical movement remains a platform responsibility because it depends on wrapping and layout.
- Select all covers the entire Markdown source, including hidden syntax.
- Copy and cut return selected Markdown source, including markers and destinations.
- Paste uses literal input and preserves clipboard source exactly.

## Policy Ownership

Syntax-agnostic buffer rules belong in `hanji-core`. Syntax-dependent planning belongs in `hanji-markdown`. Operation coordination belongs in `hanji-editor`. IME lifecycle, key bindings, pixels, and clipboard delivery belong to the platform adapter.

A policy function should be deterministic and independently testable from source, selection, and intent. It should return an explicit edit plan or transaction rather than mutate UI state.
