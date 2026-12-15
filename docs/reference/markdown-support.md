# Markdown Support

Status: Current

Hanji implements a focused, source-backed subset of Markdown. This is a behavior reference, not a claim of full CommonMark compliance.

## Inline Syntax

| Syntax | Recognition and preview |
| --- | --- |
| Emphasis | Single asterisks or underscores such as `*text*` and `_text_`; markers hide when inactive. |
| Strong | Double asterisks or underscores such as `**text**` and `__text__`; markers hide when inactive. |
| Strong emphasis | Triple asterisks or underscores combine both styles. Nested styles on one line may share an opening or closing run, as in `**one *two***` or `***one** two*`. |
| Strikethrough | Exact double-tilde delimiters such as `~~text~~`. |
| Inline code | Content enclosed by matching backtick runs; Markdown-looking content inside stays literal. |
| Inline images | `![alt](path)` or `![](path)`. Show relative files and HTTPS images in place of image syntax. Supported formats are PNG, JPEG, GIF, WebP, BMP, and TIFF. |
| Inline links | `[label](destination)` with an optional quoted title, or angle-bracket paths containing spaces. Full, collapsed and shortcut references (`[label][id]`, `[id][]`, `[id]`) work for links and images, including in table cells. Matching ignores case and collapses whitespace. |
| Autolinks | Angle-bracket `http://` and `https://` URLs. |
| Raw URLs | Plain HTTP and HTTPS URLs without source rewriting; common trailing punctuation is excluded. |
| Escapes | Backslash before supported ASCII punctuation; the backslash hides when inactive. |

Inline styles are confined to one source line. Unmatched delimiters stay visible, including across blank lines. Styled wrappers can compose over text, links, autolinks, raw URLs, and inline code while inline-code content retains literal precedence.

## Line and Block Syntax

| Syntax | Recognition and preview |
| --- | --- |
| ATX headings | Hash run followed by whitespace; inactive marker hides and heading typography remains. |
| Horizontal rules | At least three matching hyphens, asterisks or underscores with optional spaces; inactive source becomes a divider. |
| Blockquotes | Nested `>` markers with optional spaces and quoted list items. Enter continues quoted tasks and exits empty levels individually. |
| Unordered lists | Supported bullet marker followed by whitespace; marker moves to the gutter. |
| Ordered lists | Number and supported delimiter followed by whitespace; marker moves to the gutter. |
| Task lists | `[ ]`, `[x]`, or `[X]` at list-content start followed by whitespace; checkbox preview is interactive. |
| Fenced code blocks | Closed backtick or tilde fences using at least three matching markers; content stays literal. |
| Pipe tables | Rows with a valid delimiter row. Cells render inline styles, code, links and images. Colons on the delimiter select left, center or right alignment. Pipes inside recognized links, images and code spans stay in the cell. |

Unclosed fences, four-space indented non-list lines and HTML comment lines are kept literal, including embedded image examples. An escaped comment opener or one inside inline code leaves subsequent lines unaffected. Pending headings, incomplete tasks, mismatched fence characters, and unsupported structures remain visible source.

## Live Preview Interaction

- A caret or selection inside recognized syntax reveals its source markers.
- Hover does not reveal markers.
- Relative images load from the document directory. Click a preview to select its Markdown as a unit or double-click to edit the label and destination. Arrow keys move past the image. Backspace immediately after an image selects it before deletion. Source mode shows the original Markdown.
- Drag the bottom-right handle to resize a preview. Press Escape to cancel. Default sizing fits the image within the text area and 320 px of height without upscaling. The range is 25% to 200% of that size, limited by the available width.
- Hanji stores the width in pixels as a final `|number` in the label, for example `![chart|320](plot.png)` or `![|180](plot.png)`. Remove the suffix to restore default sizing. Escape a literal suffix as `\|320`. Other Markdown readers may show the suffix as part of the alternative text.
- HTTPS images load automatically in live preview, including in untitled documents. Opening a document can reveal your IP address and the requested URL to image hosts. The URL can include a query and need not have a file extension. The preview requires a direct HTTPS response on the default port from a domain name. Credentials, IP literals, local hostnames, private addresses, and redirects are unsupported. A failed request offers a retry.
- Paste an image or drop raster files into a named document to insert relative links to new `assets/` files. Clipboard text takes precedence when present.
- Links reveal their complete source when active.
- Command+K in a reference selects the destination in its shared definition. Resizing an image with an implicit key makes the key explicit, for example `![chart|180][chart]`.
- Relative `.md` links open against the saved document directory. A `#heading` fragment navigates within the current or linked document. Heading anchors are lowercase with punctuation removed, whitespace replaced by hyphens, and repeated anchors suffixed `-1`, `-2`, and so on.
- Clicking supported HTTP or HTTPS link previews opens the system browser.
- Raw URLs are styled and clickable without changing source.
- Code fences reveal together when the caret or selection is inside the block.
- List and blockquote gutters map back to their hidden source ranges.
- Task checkbox clicks toggle only the state character.

The semantic reveal rules are defined in [Live Preview](../design/live-preview.md).

## Editing Assistance

- Select a fenced block language with ⌘ Shift L. Enter at the end of the opening fence moves into an existing empty first line. The desktop app applies line-local keyword, string, number and comment colors for Rust, JavaScript, TypeScript, Python, Go, JSON, and shell code. Multiline tokens are not tracked.
- Bracket, parenthesis, inline code, strikethrough, strong and fenced-code completion outside literal code. Typing `![` at a boundary inserts `![]()`. New remote image requests wait until the caret leaves the destination. Fenced code preserves indentation on Enter.
- Typing inline style markers over a multiline selection wraps the selected content of each line. Typing `*` twice makes each line bold. Blank lines, surrounding whitespace, block prefixes, comments, reference definitions, code blocks, rules, and tables stay intact.
- Closing-marker skipping and paired Backspace cleanup. Type the first closing character or the whole closer in one typing run for `**bold**`, `***both***`, and `~~strike~~`. A third star inside an empty strong pair extends it to strong emphasis.
- Enter continues lists and blockquotes from within their content. At the start of the source line it leaves the marker on the original item. Numbering stays within the same quote prefix.
- Backspace at the start of heading, quote, or list content removes one marker in live preview. A task first becomes a regular list item.
- Renumber consecutive ordered siblings on Enter, indentation changes and line deletion. A blank line starts a separate list.
- Tab indents a list item under the previous sibling's content column, including the width of a numbered marker. Shift Tab returns it to the parent column. Contiguous child items move with their parent.
- Task continuation as unchecked and source-backed task toggling.
- Table-aware newline, deletion, horizontal movement, and copy behavior.
- With no selection, formatting shortcuts insert a pair around the caret. Multiline formatting works on each nonempty line and preserves list markers. Pasting an HTTP(S) URL over a plain single-line selection creates a link in live preview.

Paste and IME updates use literal insertion and do not invoke marker completion.

## Known Scope

Parser-grade CommonMark coverage, arbitrary nested block structures, and a general block-widget system are not implemented as stable behavior. Unsupported input must remain editable Markdown source.

Focused cases are tested in `crates/hanji-markdown` and GPUI interaction tests. New syntax support should add source-mapping tests before expanding the preview.
