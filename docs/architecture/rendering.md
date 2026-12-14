# Projection and Rendering

Status: Current

Hanji separates semantic projection from pixel rendering. `hanji-markdown` decides how Markdown source maps to visible content; the GPUI app decides how that content is measured, placed, hit-tested, and painted.

## Pipeline

```text
UTF-8 Markdown source
    -> hanji-markdown::MarkdownProjection
    -> GPUI document measurement
    -> request_layout
    -> prepaint snapshots and hitboxes
    -> paint
```

`Editor::cached_projection()` shares a projection across image discovery, layout, hit testing, and painting. Its snapshot shares immutable source bytes with the editor and holds no undo history. A text edit or source mode switch invalidates it. A selection change reuses the projection and updates which markers are visible. The projection contains line classification, source ranges, visible segments, inline styles, Markdown marker ranges, links, tasks, and table cells.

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

## Image Previews

Image spans retain their label and destination ranges. A background GPUI asset loads relative files. The [remote image loader](../../apps/hanji/src/images/remote.rs) starts automatically in live preview, with up to four requests in flight. Only failed requests show a retry control. The editor keeps request state and decoded previews per URL for the current document. Replacing the document drops that state. See [Remote Image Requests](../design/live-preview.md#remote-image-requests).

Local and remote images share a still-image decoder. It reads at most 32 MiB plus one overflow byte and accepts images up to 20 million pixels with each dimension at most 8192. The renderer excludes preview source ranges from text shaping and hit testing unless a selection endpoint lies inside a span. An image-only row takes the height of its previews and spacing. The image bounds map back to source edges. Source mode suppresses the preview.

[Image sizing](../../apps/hanji/src/images/resize.rs) uses the decoded aspect ratio and available line width. The preview reads the optional width from the Markdown projection. A drag overrides that width for one source range during layout. Releasing the mouse commits one text edit if the document revision still matches.

## Derived State Rule

Layout snapshots, hitboxes, and projections are caches. They must be invalidated or rebuilt when their source, selection, viewport, wrap width, or style inputs change. They are never serialized as document state.

The durable behavior of hidden markers and visible/source mapping is documented in [Source-Backed WYSIWYG](../design/source-backed-wysiwyg.md). Known scaling risks and the proposed viewport architecture are tracked in [Large Document Performance](../plans/large-document-performance.md).
