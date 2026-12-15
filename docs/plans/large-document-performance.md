# Large Document Performance

Status: Proposed

Progress: Viewport rendering, incremental block repair, on-demand inline projection, reversible history entries, single-edit line indexing, and local benchmarks have landed. The remaining work focuses on invalidation, memory use, and long paragraphs.

Hanji should stay responsive when editing long local Markdown files. Large document work should protect the source-backed WYSIWYG model while avoiding full-document work during ordinary interaction.

This note records the likely bottlenecks and the next optimization tasks. It is a planning document, not a benchmark report.

The currently implemented pipeline and cache boundary are documented in [Projection and Rendering](../architecture/rendering.md).

## Remaining Risks

- Adjacent edits repair affected blocks in place. Skipped revisions can still require a full source comparison. Long unclosed fences and comments can force parsing through the end of the document.
- Single edits can still move the trailing bytes and shift line offsets. Retained snapshots, batch transactions and changes extending outside an active undo group can require a full copy. A history entry spanning distant edits can retain a large unchanged region.
- Changing the line count can move the remaining block rows and shift later heading, image, and definition positions. Each new snapshot rebuilds borrowed reference targets and allocates a directory of cache pages.
- Prefix sums may need updates for every following row when a measured height changes.
- A single long source line has to be shaped as a unit.
- Image discovery still visits all candidate rows. Some structural operations can visit the entire document.

## Optimization Principles

- Do work proportional to the visible viewport whenever possible.
- Keep source text as the durable coordinate space.
- Keep projection data disposable, but cache it when the source line and rendering context are unchanged.
- Preserve stable visual positions when Markdown markers reveal or hide.
- Prefer measurable improvements over large rewrites.
- Keep the first pass compatible with the existing `String`-backed document model unless measurement shows it is the dominant bottleneck.
- Keep implementation and dependency choices deliberate.

## Workstreams

### 1. Add Performance Instrumentation

Start with lightweight timing around the major stages:

- Clipboard read and paste transaction creation.
- Text edit application.
- Line index rebuild.
- Markdown projection.
- Layout measurement.
- Prepaint preparation.
- Paint.
- Mouse hit testing and vertical caret movement.

The timings should be hidden behind a development flag or environment variable. The goal is to compare changes against a repeatable large-document scenario before committing to deeper architecture changes.

Useful scenarios:

- Paste a 1 MB Markdown document.
- Paste a 5 MB Markdown document.
- Scroll continuously through a document with many paragraphs.
- Scroll through a document with many fenced code blocks.
- Move the caret vertically through soft-wrapped long lines.
- Edit a single character near the top, middle, and end of a large document.

### 2. Extend Viewport Coverage

Test fast scrolling and distant caret jumps with mixed images, nested lists, large tables, and long code blocks. Investigate partial layout for unusually long paragraphs and the cost of repeated image discovery.

### 3. Refine Height Updates

Viewport rendering needs a source-backed vertical layout index.

Expected shape:

- Store per-line or per-block height metadata.
- Mark entries as estimated, measured, or invalid.
- Support source offset to vertical bounds lookup.
- Support y coordinate to source line lookup.
- Preserve scroll anchors when estimates are corrected.
- Keep total content height available without shaping every line.

### 4. Narrow Measurement and Projection Invalidation

The inline cache allocates slots in pages of 128 lines on demand. Projected lines borrow the current source and expire when it changes. Investigate reusing shaping or source-independent inline data outside the repaired range.

Cache keys should account for:

- Source line range or line revision.
- The line source text.
- Active reveal range or selection intersection.
- Wrap width.
- Text style and line presentation.

Invalidation should be narrow:

- Editing one paragraph should not invalidate unrelated paragraphs.
- Editing a line inside a fenced code block may invalidate the whole fence range.
- Editing a fence marker may invalidate following lines until the matching fence state is known.
- Changing wrap width invalidates shaped layout, but should not require reparsing unchanged Markdown source.

### 5. Add Change-Set Driven Invalidation

Derived editor state should be mapped through edits before falling back to recomputation.

Expected shape:

- Transactions expose changed source ranges and length deltas.
- Selection and reveal ranges map through the transaction.
- Projection, height, link, task marker, and syntax range caches map or invalidate narrowly.
- Undo and redo store inverse edit data rather than full text snapshots.

### 6. Replace Linear Interaction Lookups

Interactive lookup structures should avoid scanning every line:

- Find line by vertical position with binary search over line top offsets.
- Find line by source offset with binary search over source ranges.
- Track wrapped visual rows with prefix counts or cached row metadata.
- Keep visible hitboxes small and viewport-scoped.

This matters after viewport rendering because `last_lines` will no longer represent the whole document.

### 7. Reduce Edit-Time Full Copies

[Undo and redo](../design/editor-core.md#history) now store one reversible source range per group. A single insertion retains no text in undo history. The redo entry saves the inserted bytes when undo removes them.

Single edits reuse uniquely owned storage after the projection releases its borrowed data. Measure the remaining cost of moving the suffix, especially for edits near the beginning of large documents. Consider separate ranges for sparse transactions if profiling shows substantial retained text.

### 8. Make Line Index Updates Incremental

Single edits replace affected line starts and adjust following offsets by the byte-length delta. Multi-edit transactions still rebuild the line index. Measure the cost of shifting line starts before introducing a different storage structure.

### 9. Keep Paste Responsive

Large paste should not monopolize the UI longer than necessary.

Possible improvements:

- Apply the source edit once, then defer expensive projection and layout work to the next frame.
- Avoid marker autocomplete during paste, as paste should remain source-preserving.
- Avoid rebuilding non-visible render caches immediately after paste.
- Consider showing a minimal responsive state while visible layout catches up.

## Measurement

Implementation work should be gated by repeatable measurements at the core, Markdown, renderer, and app interaction boundaries. Fixtures, metrics, baselines, and the proposed app harness are specified separately in [Performance Benchmarking](performance-benchmarking.md).

## Success Criteria

Hanji should eventually satisfy these targets on a typical local development machine:

- Pasting a 1 MB Markdown document should not feel frozen.
- Scrolling a long document should stay visually continuous.
- Editing a single character in a large document should not require visible full-document recomputation.
- Moving the caret through soft-wrapped lines should stay predictable and responsive.
- Source-backed WYSIWYG behavior should remain unchanged for hidden markers, reveal policy, links, lists, headings, and fenced code blocks.

## Suggested Next Steps

1. Record repeated application measurements for mixed documents and long unbroken lines.
2. Use transaction ranges to reduce snapshot comparisons and investigate retaining unaffected inline layouts across revisions.
3. Evaluate edit-based history entries and incremental indexing for batches.
4. Revisit the text buffer representation only if measurement still points to the core model as the dominant bottleneck.
