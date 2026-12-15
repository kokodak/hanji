# Projection and Rendering

Status: Current

Hanji separates semantic projection from pixel rendering. `hanji-markdown` decides how Markdown source maps to visible content; the GPUI app decides how that content is measured, placed, hit-tested, and painted.

## Pipeline

```text
UTF-8 Markdown source
    -> hanji-markdown::MarkdownIndex
    -> requested ProjectedLine values
    -> GPUI document measurement
    -> request_layout
    -> prepaint snapshots and hitboxes
    -> paint
```

`Editor::projection_index()` shares an immutable text snapshot across image discovery, layout, hit testing, and painting. The snapshot holds no undo history. The [block index](../../crates/hanji-markdown/src/projection/blocks.rs) records relative row positions within tables, fences, and comments. The [line cache](../../crates/hanji-markdown/src/projection/index.rs) allocates slots in pages of 128 lines on demand. It parses inline syntax only for requested rows. A selection change reuses those results. Source mode shares one literal row descriptor across all lines and skips the block index. A mode switch discards the current index.

## Changes to the source

Each text revision has a shared identity independent of buffer ownership. The editor keeps this identity and the selection when checking for changes. The core records the previous identity and the affected line range in the original text for transactions, undo and redo. For adjacent snapshots, the block index uses these bounds to skip the unchanged prefix and suffix. It compares source lines when snapshots are unrelated or a revision was skipped. Parsing starts at the block containing the preceding line because a table can consume a new row or acquire a delimiter. Parsing stops at the first common block boundary in the unchanged suffix. Removing a closing fence or comment can extend the affected region to the end of the file.

Before a text edit, the editor releases the source cache. The Markdown index retains its revision and owned block metadata and drops its borrowed lines, targets and source snapshot. The core can then reuse the text allocation and line starts for ordinary single edits. If another reader holds a snapshot, the core preserves it by editing a copy. An invalid resulting selection rolls back the replacement before the document publishes a new revision.

After the edit, detached metadata requires either the same revision or the direct successor. A missing transition forces a fresh block parse. The block index replaces just the repaired rows in its existing storage. Sorted positions for headings, image candidates and definitions change in the same span. Later positions shift only if the line count changes. New source ranges and reference destinations always borrow from the current snapshot. Rebuilding the definition map from the indexed definition rows in source order keeps the first definition authoritative and permits forward references. A change to a distant definition therefore updates visible links and images. `Editor::cached_projection()` materializes all lines only when requested.

## Projection Responsibilities

`hanji-markdown` owns:

- classifying lines and inline syntax;
- identifying content and marker ranges;
- producing visible text segments backed by source ranges;
- mapping visible offsets back to source offsets with explicit affinity;
- exposing table, task, link, and code-fence structure without creating a second document model.

Projection uses source coordinates only. It knows nothing about fonts, wrapping widths, scroll positions, mouse coordinates, or GPUI elements.

## GPUI Responsibilities

`apps/hanji` owns:

- font shaping and soft wrapping;
- line and document measurements;
- pixel bounds, scrolling, and viewport state;
- marker reveal presentation;
- caret and selection painting;
- link and task hitboxes;
- mouse hit testing and vertical caret targeting;
- transient snapshots required by GPUI's layout and paint phases.

The app may read `hanji-markdown` projection types directly for rendering. This is a read-only adapter dependency, not a mutation path.

## Viewport and measurement

The [viewport cache](../../apps/hanji/src/renderer/viewport.rs) keeps cumulative row heights for scrolling. Distant rows start with estimates based on line type, length, and width. A binary search locates the first row to measure. GPUI shapes the visible region and about one window of extra rows above and below. Measuring a row replaces its estimate. The renderer adjusts the scroll offset when rows above the visible anchor change height.

The cache retains shaped lines only around the viewport. It drops them when the document revision, source mode, text style, or wrap width changes. Moving a selection invalidates intersecting rows and affected code blocks. Image rows are measured again so loading and live resizing stay visible. Prepaint builds snapshots and hitboxes for the measured range. Navigation to a distant caret requests the target row and refines the scroll position with measured bounds.

Height estimates use block kinds and source lengths. Image discovery consults candidate rows across the document, including images outside the viewport. Changing the number of lines can move the remaining rows and shift later candidate positions. Rebuilding borrowed reference targets costs time proportional to the definition count. A single very long paragraph is measured as one source line.

## Image Previews

Image spans retain their label and destination ranges. A background GPUI asset loads relative files. The [remote image loader](../../apps/hanji/src/images/remote.rs) starts automatically in live preview, with up to four requests in flight. Only failed requests show a retry control. The editor keeps request state and decoded previews per URL for the current document. Replacing the document drops that state. See [Remote Image Requests](../design/live-preview.md#remote-image-requests).

Local and remote images share a still-image decoder. It reads at most 32 MiB plus one overflow byte and accepts images up to 20 million pixels with each dimension at most 8192. The renderer excludes preview source ranges from text shaping and hit testing unless a selection endpoint lies inside a span. An image-only row takes the height of its previews and spacing. The image bounds map back to source edges. Source mode suppresses the preview.

[Image sizing](../../apps/hanji/src/images/resize.rs) uses the decoded aspect ratio and available line width. The preview reads the optional width from the Markdown projection. A drag overrides that width for one source range during layout. Releasing the mouse commits one text edit if the document revision still matches.

## Derived State Rule

Layout snapshots, hitboxes, and projections are caches. They must be invalidated or rebuilt when their source, selection, viewport, wrap width, or style inputs change. They are never serialized as document state.

The durable behavior of hidden markers and visible/source mapping is documented in [Source-Backed WYSIWYG](../design/source-backed-wysiwyg.md). Known scaling risks and the proposed viewport architecture are tracked in [Large Document Performance](../plans/large-document-performance.md).
