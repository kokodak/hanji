mod viewport;
pub(crate) use viewport::LayoutCache;

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, BorderStyle, Bounds, Element, ElementId, ElementInputHandler, Entity,
    FontWeight, GlobalElementId, InspectorElementId, IntoElement, LayoutId, PaintQuad, Pixels,
    ShapedLine, SharedString, StrikethroughStyle, Style, TextRun, TextStyle, UnderlineStyle,
    Window, WrappedLine, fill, point, px, quad, relative, rgb, rgba, size,
};
use hanji_editor::TextRange;
#[cfg(test)]
use hanji_markdown::project_document;
use hanji_markdown::{
    MarkdownLine, MarkdownListMarker, MarkdownTableLine, MarkdownTaskState, ProjectedInlineStyle,
    ProjectedLine, ProjectedSegmentKind, ProjectedTableCell, ProjectedVisibleSegment,
    ordered_list_delimiter,
};

use crate::snapshot::{LineSnapshot, TableCellLayout, TableCellLineLayout, line_for_offset};
use crate::{Hanji, TableCellSelection, images};

pub(crate) const LINE_HEIGHT: f32 = 24.0;
pub(crate) const FONT_SIZE: f32 = 16.0;

const BLOCKQUOTE_BAR_LEFT_INSET: f32 = 4.0;
const BLOCKQUOTE_BAR_WIDTH: f32 = 3.0;
const BLOCKQUOTE_BAR_TOP_INSET: f32 = 2.0;
const BLOCKQUOTE_BAR_BOTTOM_INSET: f32 = 0.0;
const LIST_BULLET_FONT_SIZE: f32 = 11.0;
const CHECKBOX_MARKER_FONT_SIZE: f32 = 22.0;
const CHECKBOX_BOX_SIZE: f32 = 16.0;
const CHECKBOX_CHECK_FONT_SIZE: f32 = 17.0;
const CHECKBOX_CONTENT_GAP: f32 = 5.0;
pub(crate) const MARKDOWN_MARKER_COLOR: u32 = 0x238636;
const CARET_COLOR: u32 = MARKDOWN_MARKER_COLOR;
pub(crate) const LINK_TEXT_COLOR: u32 = 0xe6c000;
const CODE_BLOCK_BACKGROUND_COLOR: u32 = 0x25231f14;
const CODE_BLOCK_CORNER_RADIUS: f32 = 5.0;
const CODE_BLOCK_TEXT_INSET: f32 = 12.0;
const HORIZONTAL_RULE_COLOR: u32 = 0xd8d3c7;
const HORIZONTAL_RULE_INSET: f32 = 4.0;
const HORIZONTAL_RULE_HEIGHT: f32 = 1.0;
const TABLE_TEXT_HORIZONTAL_INSET: f32 = 8.0;
const TABLE_TEXT_VERTICAL_INSET: f32 = 4.0;
const TABLE_MIN_ROW_HEIGHT: f32 = 32.0;
const TABLE_DELIMITER_HEIGHT: f32 = 0.0;
const TABLE_LINE_BREAK_SOURCE: &str = "<br>";
const TABLE_BORDER_COLOR: u32 = 0xd8d3c7;
const TABLE_HEADER_BACKGROUND_COLOR: u32 = 0x25231f12;
const TABLE_BODY_BACKGROUND_COLOR: u32 = 0x25231f08;
const TABLE_SELECTION_BACKGROUND_COLOR: u32 = 0x23863618;
pub(crate) const EDITOR_SCROLLBAR_WIDTH: f32 = 8.0;
const EDITOR_CHROME_HORIZONTAL_PADDING: f32 = 32.0;
const MIN_WRAP_WIDTH: f32 = 120.0;

pub(crate) struct EditorElement {
    pub(crate) editor: Entity<Hanji>,
}

pub(crate) struct EditorRequestLayoutState(Rc<RefCell<Option<MeasuredDocumentLayout>>>);

#[derive(Clone)]
enum MeasuredLineLayout {
    Text {
        layout: Rc<WrappedLine>,
        text_height: Pixels,
        wrap_width: Pixels,
        previews: Vec<images::Preview>,
    },
    Table(MeasuredTableLineLayout),
}

#[derive(Clone)]
struct MeasuredTableLineLayout {
    column_count: usize,
    row_height: Pixels,
    cells: Vec<MeasuredTableCellLayout>,
}

#[derive(Clone)]
struct MeasuredTableCellLayout {
    alignment: f32,
    source_range: TextRange,
    source_outer_range: TextRange,
    lines: Vec<MeasuredTableCellLineLayout>,
}

#[derive(Clone)]
struct MeasuredTableCellLineLayout {
    previews: Vec<images::Preview>,
    text_height: Pixels,
    source_range: TextRange,
    layout: Rc<WrappedLine>,
    height: Pixels,
}

impl MeasuredLineLayout {
    fn height(&self) -> f32 {
        match self {
            Self::Text {
                text_height,
                previews,
                ..
            } => previews
                .iter()
                .fold(f32::from(*text_height), |height, preview| {
                    height + f32::from(preview.height())
                }),
            Self::Table(row) => f32::from(row.row_height),
        }
    }
}

struct MeasuredDocumentLayout {
    first: usize,
    top: f32,
    lines: Vec<Rc<MeasuredLineLayout>>,
    height: Pixels,
}

pub(crate) struct EditorPrepaintState {
    lines: Vec<LineSnapshot>,
    images: Vec<(Bounds<Pixels>, images::Preview)>,
    blockquote_bars: Vec<PaintQuad>,
    list_markers: Vec<ListMarkerSnapshot>,
    task_marker_hitboxes: Vec<TaskMarkerHitbox>,
    link_hitboxes: Vec<LinkHitbox>,
    code_backgrounds: Vec<PaintQuad>,
    horizontal_rules: Vec<PaintQuad>,
    table_quads: Vec<PaintQuad>,
    table_cell_selection_background: Option<PaintQuad>,
    table_cell_selection_borders: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
}

#[derive(Clone, Copy)]
struct TablePreviewRow {
    table_range: TextRange,
    container_bounds: Bounds<Pixels>,
    column_count: usize,
    role: MarkdownTableLine,
}

enum ListMarkerSnapshot {
    Text(TextListMarkerSnapshot),
    Checkbox(CheckboxMarkerSnapshot),
}

struct TextListMarkerSnapshot {
    layout: ShapedLine,
    origin: gpui::Point<Pixels>,
    height: Pixels,
    bounds: Bounds<Pixels>,
}

struct CheckboxMarkerSnapshot {
    box_quad: PaintQuad,
    check_layout: Option<ShapedLine>,
    check_origin: gpui::Point<Pixels>,
    check_height: Pixels,
    bounds: Bounds<Pixels>,
}

impl ListMarkerSnapshot {
    fn bounds(&self) -> Bounds<Pixels> {
        match self {
            Self::Text(marker) => marker.bounds,
            Self::Checkbox(marker) => marker.bounds,
        }
    }

    fn paint(&self, window: &mut Window, cx: &mut App) {
        match self {
            Self::Text(marker) => {
                marker
                    .layout
                    .paint(marker.origin, marker.height, window, cx)
                    .ok();
            }
            Self::Checkbox(marker) => {
                window.paint_quad(marker.box_quad.clone());
                if let Some(check_layout) = &marker.check_layout {
                    check_layout
                        .paint(marker.check_origin, marker.check_height, window, cx)
                        .ok();
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct HiddenListMarkerGeometry {
    content_offset_width: Pixels,
    marker_bounds: Bounds<Pixels>,
}

#[derive(Clone, Copy)]
pub(crate) struct TaskMarkerHitbox {
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) marker_range: TextRange,
}

#[derive(Clone)]
pub(crate) struct LinkHitbox {
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) url: String,
}

#[derive(Clone, Copy)]
pub(crate) struct LinePresentation {
    pub(crate) font_size: f32,
    pub(crate) line_height: f32,
    pub(crate) is_heading: bool,
    pub(crate) is_blockquote: bool,
    pub(crate) is_code_block: bool,
    pub(crate) is_checked_task: bool,
    pub(crate) is_table_header: bool,
    pub(crate) is_table_preview: bool,
    pub(crate) text_indent: f32,
}

impl IntoElement for EditorElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for EditorElement {
    type RequestLayoutState = EditorRequestLayoutState;
    type PrepaintState = EditorPrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let loaded = images::load(&self.editor, window, cx);
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        let editor = self.editor.clone();
        let measured_layout = Rc::new(RefCell::new(None));
        let request_layout_state = EditorRequestLayoutState(measured_layout.clone());
        let layout_id = window.request_measured_layout(
            style,
            move |known_dimensions, available_space, window, cx| {
                let view = editor.read(cx);
                let container_width = measured_container_width(
                    known_dimensions.width,
                    available_space.width,
                    window.viewport_size().width,
                    view.layout_cache.borrow().previous_width(),
                );
                let document_layout = measure_document(view, container_width, &loaded, window);
                let measured_size = size(container_width, document_layout.height);
                measured_layout.borrow_mut().replace(document_layout);

                measured_size
            },
        );

        (layout_id, request_layout_state)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let editor = self.editor.read(cx);
        let text_style = window.text_style();
        let mut lines = Vec::new();
        let mut images = Vec::new();
        let mut blockquote_bar_runs = Vec::new();
        let mut blockquote_bar_run = None;
        let mut list_markers = Vec::new();
        let mut task_marker_hitboxes = Vec::new();
        let mut link_hitboxes = Vec::new();
        let mut code_backgrounds = Vec::new();
        let mut horizontal_rules = Vec::new();
        let mut table_preview_rows = Vec::new();
        let mut code_block_background_runs = Vec::new();
        let mut code_block_background_run = None;
        let document = editor.session.editor();
        let selection = document.selection().range();

        let projection = document.projection_index();
        let measured_layout = request_layout.0.borrow();
        let measured_document = measured_layout
            .as_ref()
            .expect("editor measurement has not been performed");
        let mut top = measured_document.top;

        for (index, measured) in measured_document.lines.iter().enumerate() {
            let line = projection
                .line(measured_document.first + index)
                .expect("measured line");
            let presentation = projected_presentation(line);
            let mut visible_segments = line.visible_segments_revealing_source_in(Some(selection));
            if let MarkdownLine::Table { role } = line.kind {
                let MeasuredLineLayout::Table(table_layout) = measured.as_ref() else {
                    panic!("measured text layout does not match projected table line");
                };
                let row_layout_bounds = Bounds::new(
                    point(bounds.left(), bounds.top() + px(top)),
                    size(bounds.size.width, px(0.0)),
                );
                let cells = table_cell_layouts(
                    &visible_segments,
                    table_layout,
                    row_layout_bounds,
                    &mut images,
                );
                let column_count = table_layout.column_count;
                let row_height = table_layout.row_height;
                let container_bounds = Bounds::new(
                    row_layout_bounds.origin,
                    size(bounds.size.width, row_height),
                );

                table_preview_rows.push(TablePreviewRow {
                    table_range: line.table_range().unwrap_or(line.range),
                    container_bounds,
                    column_count,
                    role,
                });
                lines.push(LineSnapshot::new_table(
                    line.range,
                    line.table_range().unwrap_or(line.range),
                    WrappedLine::default(),
                    px(presentation.line_height),
                    container_bounds,
                    cells,
                ));
                let snapshot = lines.last().unwrap();
                link_hitboxes.extend(link_hitboxes_for_segments(
                    line,
                    &visible_segments,
                    snapshot,
                ));
                for segment in &visible_segments {
                    if segment.kind == ProjectedSegmentKind::CodeContent {
                        code_backgrounds.extend(
                            snapshot
                                .source_range_bounds(segment.source_range, px(0.))
                                .into_iter()
                                .map(|b| fill(b, rgba(0x25231f2a))),
                        );
                    }
                }
                top += f32::from(row_height);
                continue;
            }
            let marker_container_bounds = Bounds::new(
                point(bounds.left(), bounds.top() + px(top)),
                size(bounds.size.width, px(presentation.line_height)),
            );
            let list_marker_geometry = hidden_list_marker_geometry(
                line.kind,
                line.source,
                line.range,
                line.marker_range,
                &visible_segments,
                marker_container_bounds,
                presentation,
                &text_style,
                window,
            );
            let content_offset_width =
                list_marker_geometry.map_or(px(0.0), |geometry| geometry.content_offset_width);
            // The scroll extent and painted rows must come from the same shaping pass.
            // Re-shaping here against `bounds` can produce more rows than were measured.
            let MeasuredLineLayout::Text {
                layout,
                text_height,
                wrap_width,
                previews,
            } = measured.as_ref()
            else {
                panic!("measured table layout does not match projected text line");
            };
            let layout = layout.clone();
            let wrap_width = *wrap_width;
            images::hide_preview_sources(&mut visible_segments, previews);
            let wrapped_height = *text_height;
            let container_bounds = Bounds::new(
                point(bounds.left(), bounds.top() + px(top)),
                size(bounds.size.width, wrapped_height),
            );
            let mut line_bounds = Bounds::new(
                point(
                    bounds.left() + px(presentation.text_indent) + content_offset_width,
                    bounds.top() + px(top),
                ),
                size(wrap_width, wrapped_height),
            );
            record_blockquote_bar_run(
                &mut blockquote_bar_runs,
                &mut blockquote_bar_run,
                container_bounds,
                presentation.is_blockquote,
            );
            for depth in 1..quote_depth(line) {
                let mut inner = container_bounds;
                inner.origin.x += px(18. * depth as f32);
                blockquote_bar_runs.push(inner);
            }
            record_code_block_background_run(
                &mut code_block_background_runs,
                &mut code_block_background_run,
                container_bounds,
                presentation.is_code_block,
            );
            if let MarkdownLine::ListItem { marker, task } = line.kind
                && !line_marker_is_revealed(&visible_segments)
            {
                let marker_snapshot = list_marker_snapshot(
                    marker,
                    task,
                    list_marker_geometry
                        .map_or(container_bounds, |geometry| geometry.marker_bounds),
                    presentation,
                    &text_style,
                    window,
                );
                if task.is_some()
                    && let Some(marker_range) = line.marker_range
                {
                    task_marker_hitboxes.push(TaskMarkerHitbox {
                        bounds: marker_snapshot.bounds(),
                        marker_range,
                    });
                }
                list_markers.push(marker_snapshot);
            }
            if matches!(line.kind, MarkdownLine::HorizontalRule)
                && !horizontal_rule_source_is_revealed(&visible_segments)
            {
                horizontal_rules.push(horizontal_rule_quad(container_bounds));
            }
            top += f32::from(wrapped_height);
            let image_start = images.len();
            for preview in previews {
                line_bounds.size.height += preview.height();
                let origin = point(line_bounds.left(), bounds.top() + px(top + 6.));
                images.push((Bounds::new(origin, preview.size), preview.clone()));
                top += f32::from(preview.height());
            }
            let visible_len = visible_segments
                .last()
                .map_or(0, |segment| segment.visible_range.end);

            let mut line_snapshot = LineSnapshot::new(
                line.range,
                line.marker_range,
                visible_len,
                visible_segments.clone(),
                layout,
                px(presentation.line_height),
                line_bounds,
            );
            if wrapped_height == px(0.) {
                for (bounds, preview) in &images[image_start..] {
                    line_snapshot.image_bounds.push((preview.range, *bounds));
                }
            }
            code_backgrounds.extend(code_background_quads(&visible_segments, &line_snapshot));
            link_hitboxes.extend(link_hitboxes_for_segments(
                line,
                &visible_segments,
                &line_snapshot,
            ));
            lines.push(line_snapshot);
        }
        debug_assert!(px(top) <= measured_document.height + px(1.));
        flush_blockquote_bar_run(&mut blockquote_bar_runs, &mut blockquote_bar_run);
        flush_code_block_background_run(
            &mut code_block_background_runs,
            &mut code_block_background_run,
        );
        let blockquote_bars = blockquote_bar_runs
            .into_iter()
            .map(blockquote_bar_quad)
            .collect();
        code_backgrounds.extend(
            code_block_background_runs
                .into_iter()
                .map(code_block_background_quad),
        );
        let table_quads = table_preview_quads(&table_preview_rows);
        let (table_cell_selection_background, table_cell_selection_borders) =
            editor.table_cell_selection.map_or_else(
                || (None, Vec::new()),
                |selection| table_cell_selection_quads(&lines, selection),
            );

        let cursor = if selection.is_empty()
            && editor.table_cell_selection.is_none()
            && editor.caret_opacity > 0.0
        {
            caret_quad(&lines, selection.start, editor.caret_opacity)
        } else {
            None
        };
        let selections = selection_quads(&lines, selection);

        EditorPrepaintState {
            lines,
            images,
            blockquote_bars,
            list_markers,
            task_marker_hitboxes,
            link_hitboxes,
            code_backgrounds,
            horizontal_rules,
            table_quads,
            table_cell_selection_background,
            table_cell_selection_borders,
            cursor,
            selections,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.editor.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );

        for bar in prepaint.blockquote_bars.drain(..) {
            window.paint_quad(bar);
        }

        for marker in prepaint.list_markers.drain(..) {
            marker.paint(window, cx);
        }

        for background in prepaint.code_backgrounds.drain(..) {
            window.paint_quad(background);
        }

        for table_quad in prepaint.table_quads.drain(..) {
            window.paint_quad(table_quad);
        }

        if let Some(background) = prepaint.table_cell_selection_background.take() {
            window.paint_quad(background);
        }

        for rule in prepaint.horizontal_rules.drain(..) {
            window.paint_quad(rule);
        }

        for selection in prepaint.selections.drain(..) {
            window.paint_quad(selection);
        }

        let images = prepaint
            .images
            .iter()
            .map(|(bounds, preview)| preview.paint(*bounds, window, cx))
            .collect();
        for line in &prepaint.lines {
            line.paint(window, cx);
        }

        for selection in prepaint.table_cell_selection_borders.drain(..) {
            window.paint_quad(selection);
        }

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }

        let lines = std::mem::take(&mut prepaint.lines);
        let task_markers = std::mem::take(&mut prepaint.task_marker_hitboxes);
        let link_hitboxes = std::mem::take(&mut prepaint.link_hitboxes);
        self.editor.update(cx, |editor, cx| {
            editor.last_images = images;
            editor.last_lines = lines;
            editor.last_task_markers = task_markers;
            editor.last_link_hitboxes = link_hitboxes;
            let reveal = editor.layout_cache.borrow_mut().reveal.take();
            if reveal.is_some() {
                let before = editor.editor_scroll.offset();
                editor.scroll_selection_into_view();
                if editor.editor_scroll.offset() != before {
                    cx.defer_in(window, |_, _, cx| cx.notify());
                }
            }
        });
    }
}

fn visible_text_from_segments(segments: &[ProjectedVisibleSegment<'_>]) -> String {
    let mut text = String::new();

    for segment in segments {
        text.push_str(segment.source);
    }

    text
}

fn measured_container_width(
    known_width: Option<Pixels>,
    available_width: AvailableSpace,
    viewport_width: Pixels,
    previous_width: Option<Pixels>,
) -> Pixels {
    if let Some(width) = known_width {
        return width;
    }

    if let AvailableSpace::Definite(width) = available_width {
        return width;
    }

    // GPUI probes intrinsic size before providing a definite width. Reuse the
    // last measured width so the probe doesn't evict all shaped rows each frame.
    previous_width.unwrap_or_else(|| {
        (viewport_width - px(EDITOR_CHROME_HORIZONTAL_PADDING + EDITOR_SCROLLBAR_WIDTH))
            .max(px(MIN_WRAP_WIDTH))
    })
}

fn measure_document(
    editor: &Hanji,
    container_width: Pixels,
    loaded: &images::LoadedImages,
    window: &mut Window,
) -> MeasuredDocumentLayout {
    let document = editor.session.editor();
    let selection = document.selection().range();
    let text_style = window.text_style();
    let projection = document.projection_index();
    let mut cache = editor.layout_cache.borrow_mut();
    cache.prepare(
        document,
        editor.session.revision(),
        container_width,
        &text_style,
    );
    let span = f32::from(window.viewport_size().height);
    let scroll = -f32::from(editor.editor_scroll.offset().y);
    let (first, top, mut bottom) = cache.window(scroll, span);
    let anchor = cache.anchor(scroll);
    let through = cache.reveal.or_else(|| anchor.map(|(index, _)| index));
    let mut lines = Vec::new();
    let mut y = top;
    let mut pass = MeasurePass {
        editor,
        loaded,
        container_width,
        text_style: &text_style,
        table: TableAlignment::default(),
    };
    for index in first..projection.line_count() {
        if cache.reveal == Some(index) {
            bottom = bottom.max(y + 1.5 * span);
        }
        // Preserve the first visible row as estimates above it become exact.
        if let Some((row, previous)) = anchor
            && index == row
            && y != previous
        {
            let mut offset = editor.editor_scroll.offset();
            offset.y -= px(y - previous);
            editor.editor_scroll.set_offset(offset);
            bottom += y - previous;
        }
        if y >= bottom && through.is_none_or(|target| index > target) {
            break;
        }
        let line = projection.line(index).expect("indexed row");
        let row = cache
            .lookup(index, line, selection)
            .unwrap_or_else(|| Rc::new(measure_line(&mut pass, line, selection, window)));
        y += row.height();
        lines.push(row);
    }
    cache.store(first, &lines, selection);
    // Apply distant jumps before the scroll container clamps its new extent.
    if let Some(y) = cache.reveal.and_then(|index| cache.row_top(index)) {
        let mut offset = editor.editor_scroll.offset();
        let viewport = editor.editor_scroll.bounds().size.height;
        if y < -offset.y || y + px(LINE_HEIGHT) > viewport - offset.y {
            offset.y = (px(crate::CARET_SCROLL_MARGIN) - y).min(px(0.));
            editor.editor_scroll.set_offset(offset);
        }
    }
    MeasuredDocumentLayout {
        first,
        top,
        lines,
        height: px(cache.height().max(LINE_HEIGHT)),
    }
}

struct MeasurePass<'a> {
    editor: &'a Hanji,
    loaded: &'a images::LoadedImages,
    container_width: Pixels,
    text_style: &'a TextStyle,
    table: TableAlignment,
}

fn measure_line(
    pass: &mut MeasurePass<'_>,
    line: &ProjectedLine<'_>,
    selection: TextRange,
    window: &mut Window,
) -> MeasuredLineLayout {
    let editor = pass.editor;
    let document = editor.session.editor();
    let projection = document.projection_index();
    let mut visible_segments = line.visible_segments_revealing_source_in(Some(selection));
    if let Some(range) = line.table_range() {
        pass.table.update(document, range);
        return MeasuredLineLayout::Table(measure_table_line(
            pass,
            line,
            &visible_segments,
            window,
        ));
    }
    let presentation = projected_presentation(line);
    let text_style = pass.text_style;
    let content_offset_width = hidden_list_content_offset_width_for_layout(
        line.kind,
        line.source,
        line.range,
        line.marker_range,
        &visible_segments,
        presentation,
        text_style,
        window,
    );
    let wrap_width = line_wrap_width(pass.container_width, presentation, content_offset_width);
    let previews: Vec<_> = line
        .inlines
        .iter()
        .filter_map(|inline| {
            let image = pass.loaded.get(&inline.source_range.start)?;
            Some(images::Preview::new(
                inline, editor, image, wrap_width, window,
            ))
        })
        .collect();
    images::hide_preview_sources(&mut visible_segments, &previews);
    let line_text: SharedString = visible_text_from_segments(&visible_segments).into();
    let mut runs = line_text_runs(&visible_segments, presentation, text_style);
    if matches!(
        line.kind,
        MarkdownLine::CodeBlock {
            role: hanji_markdown::MarkdownCodeBlockLine::Content
        }
    ) && let Some(block) = line.code_block_range
        && let Ok(index) = document.line_index_at_offset(block.start)
        && let Some(range) = projection
            .line(index)
            .and_then(ProjectedLine::language_range)
        && let Some(lang) = crate::syntax::language(&document.source()[range.start..range.end])
    {
        crate::syntax::highlight(line.source, lang, &mut runs);
    }
    let layout = shape_wrapped_line(line_text, presentation, &runs, wrap_width, window);
    let text_height = if visible_segments.is_empty() && !previews.is_empty() {
        px(0.)
    } else {
        layout.size(px(presentation.line_height)).height
    };
    MeasuredLineLayout::Text {
        layout: Rc::new(layout),
        text_height,
        wrap_width,
        previews,
    }
}

fn line_wrap_width(
    container_width: Pixels,
    presentation: LinePresentation,
    content_offset_width: Pixels,
) -> Pixels {
    (container_width - px(presentation.text_indent) - content_offset_width).max(px(MIN_WRAP_WIDTH))
}

fn shape_wrapped_line(
    text: SharedString,
    presentation: LinePresentation,
    runs: &[TextRun],
    wrap_width: Pixels,
    window: &mut Window,
) -> WrappedLine {
    window
        .text_system()
        .shape_text(
            text,
            px(presentation.font_size),
            runs,
            Some(wrap_width),
            None,
        )
        .ok()
        .and_then(|mut lines| lines.pop())
        .unwrap_or_default()
}

fn line_marker_is_revealed(segments: &[ProjectedVisibleSegment<'_>]) -> bool {
    segments
        .iter()
        .any(|segment| matches!(segment.kind, ProjectedSegmentKind::ListMarker))
}

fn horizontal_rule_source_is_revealed(segments: &[ProjectedVisibleSegment<'_>]) -> bool {
    segments
        .iter()
        .any(|segment| matches!(segment.kind, ProjectedSegmentKind::HorizontalRuleMarker))
}

fn horizontal_rule_quad(bounds: Bounds<Pixels>) -> PaintQuad {
    let line_height = bounds.bottom() - bounds.top();
    let rule_height = px(HORIZONTAL_RULE_HEIGHT);
    let rule_top = bounds.top() + (line_height - rule_height) / 2.0;

    fill(
        Bounds::new(
            point(bounds.left() + px(HORIZONTAL_RULE_INSET), rule_top),
            size(
                (bounds.right() - bounds.left() - px(HORIZONTAL_RULE_INSET * 2.0)).max(px(0.0)),
                rule_height,
            ),
        ),
        rgb(HORIZONTAL_RULE_COLOR),
    )
}

#[derive(Default)]
struct TableAlignment {
    range: Option<TextRange>,
    columns: Vec<f32>,
}

impl TableAlignment {
    fn update(&mut self, document: &hanji_editor::Editor, range: TextRange) {
        if self.range == Some(range) {
            return;
        }
        self.range = Some(range);
        self.columns.clear();
        // The header and delimiter may be outside the viewport.
        let header = document
            .line_index_at_offset(range.start)
            .expect("valid projected table");
        let delimiter = document
            .projection_index()
            .line(header + 1)
            .expect("indexed delimiter");
        self.columns
            .extend(delimiter.table_cells().iter().map(|cell| {
                let marker = &document.source()[cell.content_range.start..cell.content_range.end];
                match (marker.starts_with(':'), marker.ends_with(':')) {
                    (true, true) => 0.5,
                    (false, true) => 1.,
                    _ => 0.,
                }
            }));
    }
}

fn measure_table_line(
    pass: &MeasurePass<'_>,
    line: &ProjectedLine<'_>,
    visible_segments: &[ProjectedVisibleSegment<'_>],
    window: &mut Window,
) -> MeasuredTableLineLayout {
    let column_count = line.table_column_count().unwrap_or(1).max(1);
    let presentation = projected_presentation(line);
    let text_style = pass.text_style;
    if matches!(
        line.kind,
        MarkdownLine::Table {
            role: MarkdownTableLine::Delimiter
        }
    ) {
        return MeasuredTableLineLayout {
            column_count,
            row_height: px(TABLE_DELIMITER_HEIGHT),
            cells: Vec::new(),
        };
    }

    let cell_width = pass.container_width / column_count as f32;
    let content_width = (cell_width - px(TABLE_TEXT_HORIZONTAL_INSET * 2.0)).max(px(1.0));
    let cells = (0..column_count)
        .map(|column| {
            let source_cell =
                line.table_cells()
                    .get(column)
                    .copied()
                    .unwrap_or(ProjectedTableCell {
                        range: TextRange::caret(line.range.end),
                        content_range: TextRange::caret(line.range.end),
                        source_outer_range: TextRange::caret(line.range.end),
                    });
            let lines = table_cell_line_ranges(line, source_cell)
                .into_iter()
                .map(|source_range| {
                    let previews: Vec<_> = line
                        .inlines
                        .iter()
                        .filter(|i| {
                            i.source_range.start >= source_range.start
                                && i.source_range.end <= source_range.end
                        })
                        .filter_map(|i| {
                            let image = pass.loaded.get(&i.source_range.start)?;
                            Some(images::Preview::new(
                                i,
                                pass.editor,
                                image,
                                content_width,
                                window,
                            ))
                        })
                        .collect();
                    let mut line_segments =
                        table_cell_visible_segments(source_range, visible_segments);
                    images::hide_preview_sources(&mut line_segments, &previews);
                    let text: SharedString = visible_text_from_segments(&line_segments).into();
                    let runs = line_text_runs(&line_segments, presentation, text_style);
                    let layout =
                        shape_wrapped_line(text, presentation, &runs, content_width, window);
                    let text_height = if line_segments.is_empty() && !previews.is_empty() {
                        px(0.)
                    } else {
                        layout
                            .size(px(presentation.line_height))
                            .height
                            .max(px(presentation.line_height))
                    };
                    let height = previews.iter().fold(text_height, |sum, p| sum + p.height());
                    MeasuredTableCellLineLayout {
                        previews,
                        text_height,
                        source_range,
                        layout: Rc::new(layout),
                        height,
                    }
                })
                .collect();

            MeasuredTableCellLayout {
                alignment: pass.table.columns.get(column).copied().unwrap_or(0.),
                source_range: source_cell.content_range,
                source_outer_range: source_cell.source_outer_range,
                lines,
            }
        })
        .collect::<Vec<_>>();
    let content_height = cells.iter().fold(px(0.0), |height, cell| {
        height.max(
            cell.lines
                .iter()
                .map(|line| line.height)
                .fold(px(0.0), |total, line_height| total + line_height),
        )
    });

    MeasuredTableLineLayout {
        column_count,
        row_height: table_row_height_for_content_height(content_height),
        cells,
    }
}

fn table_cell_layouts<'a>(
    visible_segments: &[ProjectedVisibleSegment<'a>],
    measured: &MeasuredTableLineLayout,
    row_bounds: Bounds<Pixels>,
    images: &mut Vec<(Bounds<Pixels>, images::Preview)>,
) -> Vec<TableCellLayout<'a>> {
    let cell_width = row_bounds.size.width / measured.column_count as f32;
    let content_width = (cell_width - px(TABLE_TEXT_HORIZONTAL_INSET * 2.0)).max(px(1.0));
    measured
        .cells
        .iter()
        .enumerate()
        .map(|(column, measured_cell)| {
            let cell_left = row_bounds.left() + cell_width * column as f32;
            let content_left = cell_left + px(TABLE_TEXT_HORIZONTAL_INSET);
            let mut line_top = row_bounds.top() + px(TABLE_TEXT_VERTICAL_INSET);
            let lines = measured_cell
                .lines
                .iter()
                .map(|measured_line| {
                    let shift = |width: Pixels| {
                        (content_width - width).max(px(0.)) * measured_cell.alignment
                    };
                    let dx = shift(measured_line.layout.size(px(LINE_HEIGHT)).width);
                    let bounds = Bounds::new(
                        point(content_left + dx, line_top),
                        size(content_width - dx, measured_line.height),
                    );
                    let mut segments =
                        table_cell_visible_segments(measured_line.source_range, visible_segments);
                    images::hide_preview_sources(&mut segments, &measured_line.previews);
                    let mut y = line_top + measured_line.text_height + px(6.);
                    for preview in &measured_line.previews {
                        let origin = point(content_left + shift(preview.size.width), y);
                        images.push((Bounds::new(origin, preview.size), preview.clone()));
                        y += preview.height();
                    }
                    line_top += measured_line.height;
                    TableCellLineLayout {
                        source_range: measured_line.source_range,
                        visible_segments: segments,
                        layout: measured_line.layout.clone(),
                        bounds,
                    }
                })
                .collect();

            TableCellLayout {
                source_range: measured_cell.source_range,
                source_outer_range: measured_cell.source_outer_range,
                lines,
                bounds: Bounds::new(
                    point(
                        content_left,
                        row_bounds.top() + px(TABLE_TEXT_VERTICAL_INSET),
                    ),
                    size(
                        content_width,
                        (measured.row_height - px(TABLE_TEXT_VERTICAL_INSET * 2.0)).max(px(0.0)),
                    ),
                ),
                hit_bounds: Bounds::new(
                    point(cell_left, row_bounds.top()),
                    size(cell_width, measured.row_height),
                ),
            }
        })
        .collect()
}

fn table_row_height_for_content_height(content_height: Pixels) -> Pixels {
    (content_height + px(TABLE_TEXT_VERTICAL_INSET * 2.0)).max(px(TABLE_MIN_ROW_HEIGHT))
}

fn table_cell_line_ranges(line: &ProjectedLine<'_>, cell: ProjectedTableCell) -> Vec<TextRange> {
    let local_start = cell.content_range.start - line.range.start;
    let local_end = cell.content_range.end - line.range.start;
    let cell_source = &line.source[local_start..local_end];
    let mut ranges = Vec::new();
    let mut line_start = cell.content_range.start;

    for (break_start, _) in cell_source.match_indices(TABLE_LINE_BREAK_SOURCE) {
        let break_start = cell.content_range.start + break_start;
        ranges.push(TextRange::new(line_start, break_start));
        line_start = break_start + TABLE_LINE_BREAK_SOURCE.len();
    }
    ranges.push(TextRange::new(line_start, cell.content_range.end));

    ranges
}

fn table_cell_visible_segments<'a>(
    source_range: TextRange,
    visible_segments: &[ProjectedVisibleSegment<'a>],
) -> Vec<ProjectedVisibleSegment<'a>> {
    let mut visible_start = 0;

    visible_segments
        .iter()
        .filter_map(|segment| {
            let start = segment.source_range.start.max(source_range.start);
            let end = segment.source_range.end.min(source_range.end);
            if start >= end {
                return None;
            }

            let source_start = start - segment.source_range.start;
            let source_end = end - segment.source_range.start;
            let len = end - start;
            let clipped = ProjectedVisibleSegment {
                visible_range: TextRange::new(visible_start, visible_start + len),
                source_range: TextRange::new(start, end),
                source_outer_range: TextRange::new(start, end),
                source: &segment.source[source_start..source_end],
                kind: segment.kind,
                style: segment.style,
            };
            visible_start += len;

            Some(clipped)
        })
        .collect()
}

fn table_preview_quads(rows: &[TablePreviewRow]) -> Vec<PaintQuad> {
    let mut quads = Vec::new();
    let mut group_start = 0;

    while group_start < rows.len() {
        let table_range = rows[group_start].table_range;
        let mut group_end = group_start + 1;
        while group_end < rows.len() && rows[group_end].table_range == table_range {
            group_end += 1;
        }

        let group = &rows[group_start..group_end];
        let column_count = group
            .iter()
            .map(|row| row.column_count)
            .max()
            .unwrap_or(1)
            .max(1);
        let table_width = group[0].container_bounds.size.width;
        let left = group[0].container_bounds.left();
        let top = group[0].container_bounds.top();
        let bottom = group[group.len() - 1].container_bounds.bottom();

        for row in group {
            let row_bounds = Bounds::new(
                point(left, row.container_bounds.top()),
                size(table_width, row.container_bounds.size.height),
            );
            match row.role {
                MarkdownTableLine::Header => {
                    quads.push(fill(row_bounds, rgba(TABLE_HEADER_BACKGROUND_COLOR)));
                }
                MarkdownTableLine::Delimiter => {}
                MarkdownTableLine::Body => {
                    quads.push(fill(row_bounds, rgba(TABLE_BODY_BACKGROUND_COLOR)));
                }
            }

            if !matches!(row.role, MarkdownTableLine::Delimiter) {
                quads.push(fill(
                    Bounds::new(
                        point(left, row_bounds.bottom() - px(1.0)),
                        size(table_width, px(1.0)),
                    ),
                    rgb(TABLE_BORDER_COLOR),
                ));
            }
        }

        let outer_bounds =
            Bounds::from_corners(point(left, top), point(left + table_width, bottom));
        quads.push(quad(
            outer_bounds,
            px(0.0),
            rgba(0x00000000),
            px(1.0),
            rgb(TABLE_BORDER_COLOR),
            BorderStyle::Solid,
        ));
        let cell_width = table_width / column_count as f32;
        for column in 1..column_count {
            quads.push(fill(
                Bounds::new(
                    point(left + cell_width * column as f32, top),
                    size(px(1.0), bottom - top),
                ),
                rgb(TABLE_BORDER_COLOR),
            ));
        }

        group_start = group_end;
    }

    quads
}

fn list_marker_snapshot(
    marker: MarkdownListMarker,
    task: Option<MarkdownTaskState>,
    bounds: Bounds<Pixels>,
    presentation: LinePresentation,
    text_style: &TextStyle,
    window: &mut Window,
) -> ListMarkerSnapshot {
    if let Some(task) = task {
        return checkbox_marker_snapshot(task, bounds, text_style, window);
    }

    let marker_text: SharedString = list_marker_preview_text(marker, task).into();
    let mut font = text_style.font();
    font.weight = FontWeight::BOLD;
    let runs = vec![TextRun {
        len: marker_text.len(),
        font,
        color: rgb(0x5f6267).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    let layout = window.text_system().shape_line(
        marker_text,
        px(list_marker_font_size(marker, task, presentation)),
        &runs,
        None,
    );
    let marker_left = if matches!(marker, MarkdownListMarker::Unordered { .. }) {
        bounds.left() + ((bounds.right() - bounds.left() - layout.width) / 2.0).max(px(0.0))
    } else {
        bounds.left()
    };
    let origin = point(marker_left, bounds.top());

    ListMarkerSnapshot::Text(TextListMarkerSnapshot {
        layout,
        origin,
        height: px(presentation.line_height),
        bounds,
    })
}

fn checkbox_marker_snapshot(
    task: MarkdownTaskState,
    bounds: Bounds<Pixels>,
    text_style: &TextStyle,
    window: &mut Window,
) -> ListMarkerSnapshot {
    let box_size = px(CHECKBOX_BOX_SIZE);
    let line_height = bounds.bottom() - bounds.top();
    let bounds_width = bounds.right() - bounds.left();
    let box_left = bounds.left() + ((bounds_width - box_size) / 2.0).max(px(0.0));
    let box_top = bounds.top() + (line_height - box_size) / 2.0;
    let box_bounds = Bounds::new(point(box_left, box_top), size(box_size, box_size));
    let checked = matches!(task, MarkdownTaskState::Checked);
    let box_quad = quad(
        box_bounds,
        px(3.0),
        if checked {
            rgb(0x25231f)
        } else {
            rgb(0xfffefb)
        },
        px(1.4),
        rgb(0x25231f),
        BorderStyle::Solid,
    );
    let (check_layout, check_origin) = if checked {
        let check_text: SharedString = "\u{2713}".into();
        let mut font = text_style.font();
        font.weight = FontWeight::BOLD;
        let runs = vec![TextRun {
            len: check_text.len(),
            font,
            color: rgb(0xfffefb).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
        let layout =
            window
                .text_system()
                .shape_line(check_text, px(CHECKBOX_CHECK_FONT_SIZE), &runs, None);
        let origin = point(
            box_bounds.left() + (box_size - layout.width) / 2.0,
            box_bounds.top(),
        );

        (Some(layout), origin)
    } else {
        (None, box_bounds.origin)
    };

    ListMarkerSnapshot::Checkbox(CheckboxMarkerSnapshot {
        box_quad,
        check_layout,
        check_origin,
        check_height: box_size,
        bounds,
    })
}

fn hidden_list_marker_geometry(
    line_kind: MarkdownLine,
    line_source: &str,
    line_range: TextRange,
    marker_range: Option<TextRange>,
    visible_segments: &[ProjectedVisibleSegment<'_>],
    container_bounds: Bounds<Pixels>,
    presentation: LinePresentation,
    text_style: &TextStyle,
    window: &mut Window,
) -> Option<HiddenListMarkerGeometry> {
    if !matches!(line_kind, MarkdownLine::ListItem { .. })
        || line_marker_is_revealed(visible_segments)
    {
        return None;
    }

    let line_kind = match line_kind {
        MarkdownLine::ListItem { marker, task } => MarkdownLine::ListItem { marker, task },
        _ => return None,
    };
    let marker_range = marker_range?;
    let marker_source = line_source
        .get(marker_range.start - line_range.start..marker_range.end - line_range.start)?;
    let marker_source =
        &marker_source[hanji_markdown::blockquote_content_start(marker_source).unwrap_or(0)..];
    let indent_len = list_marker_indent_len(marker_source);
    let content_marker_source = hidden_list_content_marker_source(marker_source, line_kind);
    let marker_cell_width = text_width(
        content_marker_source,
        presentation.font_size,
        text_style,
        window,
    );
    let content_offset_width = marker_cell_width + px(hidden_list_content_extra_gap(line_kind));
    let indent_width = text_width(
        &marker_source[..indent_len],
        presentation.font_size,
        text_style,
        window,
    );
    let marker_bounds = Bounds::new(
        point(
            container_bounds.left() + px(presentation.text_indent) + indent_width,
            container_bounds.top(),
        ),
        size(
            marker_cell_width - indent_width,
            px(presentation.line_height),
        ),
    );

    Some(HiddenListMarkerGeometry {
        content_offset_width,
        marker_bounds,
    })
}

fn hidden_list_content_offset_width_for_layout(
    line_kind: MarkdownLine,
    line_source: &str,
    line_range: TextRange,
    marker_range: Option<TextRange>,
    visible_segments: &[ProjectedVisibleSegment<'_>],
    presentation: LinePresentation,
    text_style: &TextStyle,
    window: &mut Window,
) -> Pixels {
    if !matches!(line_kind, MarkdownLine::ListItem { .. })
        || line_marker_is_revealed(visible_segments)
    {
        return px(0.0);
    }

    let marker_range = match marker_range {
        Some(marker_range) => marker_range,
        None => return px(0.0),
    };
    let Some(marker_source) =
        line_source.get(marker_range.start - line_range.start..marker_range.end - line_range.start)
    else {
        return px(0.0);
    };
    let marker_source =
        &marker_source[hanji_markdown::blockquote_content_start(marker_source).unwrap_or(0)..];
    let content_marker_source = hidden_list_content_marker_source(marker_source, line_kind);

    text_width(
        content_marker_source,
        presentation.font_size,
        text_style,
        window,
    ) + px(hidden_list_content_extra_gap(line_kind))
}

fn list_marker_indent_len(source: &str) -> usize {
    source.bytes().take_while(|byte| *byte == b' ').count()
}

fn hidden_list_content_marker_source(source: &str, line_kind: MarkdownLine) -> &str {
    if !matches!(line_kind, MarkdownLine::ListItem { task: Some(_), .. }) {
        return source;
    }

    &source[..task_list_base_marker_end(source)]
}

fn hidden_list_content_extra_gap(line_kind: MarkdownLine) -> f32 {
    if matches!(line_kind, MarkdownLine::ListItem { task: Some(_), .. }) {
        CHECKBOX_CONTENT_GAP
    } else {
        0.0
    }
}

fn task_list_base_marker_end(source: &str) -> usize {
    let bytes = source.as_bytes();
    let indent_len = list_marker_indent_len(source);
    let marker_end = match bytes.get(indent_len) {
        Some(b'-' | b'*' | b'+') => indent_len + 1,
        Some(byte) if byte.is_ascii_digit() => {
            let digit_len = bytes[indent_len..]
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            indent_len + digit_len + 1
        }
        _ => return indent_len,
    };
    let padding = bytes[marker_end..]
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();

    marker_end + padding
}

fn text_width(source: &str, font_size: f32, text_style: &TextStyle, window: &mut Window) -> Pixels {
    if source.is_empty() {
        return px(0.0);
    }

    let text: SharedString = source.to_string().into();
    let runs = vec![TextRun {
        len: text.len(),
        font: text_style.font(),
        color: rgb(0x25231f).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }];

    window
        .text_system()
        .shape_line(text, px(font_size), &runs, None)
        .width
}

fn list_marker_font_size(
    marker: MarkdownListMarker,
    task: Option<MarkdownTaskState>,
    presentation: LinePresentation,
) -> f32 {
    if task.is_some() {
        CHECKBOX_MARKER_FONT_SIZE
    } else if matches!(marker, MarkdownListMarker::Unordered { .. }) {
        LIST_BULLET_FONT_SIZE
    } else {
        presentation.font_size
    }
}

fn list_marker_preview_text(marker: MarkdownListMarker, task: Option<MarkdownTaskState>) -> String {
    if let Some(task) = task {
        return task_marker_preview_text(task).to_string();
    }

    match marker {
        MarkdownListMarker::Unordered { .. } => "\u{2022}".to_string(),
        MarkdownListMarker::Ordered { number, delimiter } => {
            format!("{number}{}", ordered_list_delimiter(delimiter))
        }
    }
}

fn task_marker_preview_text(task: MarkdownTaskState) -> &'static str {
    match task {
        MarkdownTaskState::Unchecked => "\u{2610}",
        MarkdownTaskState::Checked => "\u{2611}",
    }
}

fn line_text_runs(
    segments: &[ProjectedVisibleSegment<'_>],
    presentation: LinePresentation,
    text_style: &TextStyle,
) -> Vec<TextRun> {
    let mut runs = Vec::new();

    for segment in segments {
        let style = match segment.kind {
            ProjectedSegmentKind::StrongContent
            | ProjectedSegmentKind::EmphasisContent
            | ProjectedSegmentKind::CodeContent
            | ProjectedSegmentKind::Text => RunStyle::Inline(InlineRunStyle::from(segment.style)),
            ProjectedSegmentKind::StrikethroughContent => {
                RunStyle::Strikethrough(InlineRunStyle::from(segment.style).strikethrough())
            }
            ProjectedSegmentKind::CodeBlockContent => RunStyle::CodeBlock,
            ProjectedSegmentKind::LinkText => {
                RunStyle::Inline(InlineRunStyle::from(segment.style).link())
            }
            ProjectedSegmentKind::LinkDestination => RunStyle::Inline(InlineRunStyle::plain()),
            ProjectedSegmentKind::EscapeMarker => RunStyle::EscapeMarker,
            ProjectedSegmentKind::TableMarker if presentation.is_table_preview => {
                RunStyle::TableBorder
            }
            ProjectedSegmentKind::HeadingMarker
            | ProjectedSegmentKind::HorizontalRuleMarker
            | ProjectedSegmentKind::BlockquoteMarker
            | ProjectedSegmentKind::ListMarker
            | ProjectedSegmentKind::StrongMarker
            | ProjectedSegmentKind::EmphasisMarker
            | ProjectedSegmentKind::StrikethroughMarker
            | ProjectedSegmentKind::CodeMarker
            | ProjectedSegmentKind::CodeBlockFence
            | ProjectedSegmentKind::TableMarker
            | ProjectedSegmentKind::LinkMarker => RunStyle::Marker,
        };

        push_text_run(
            &mut runs,
            segment.source.len(),
            style,
            presentation,
            text_style,
        );
    }

    runs
}

#[derive(Clone, Copy, Default)]
struct InlineRunStyle {
    is_strong: bool,
    is_emphasis: bool,
    is_strikethrough: bool,
    is_link: bool,
}

impl InlineRunStyle {
    fn plain() -> Self {
        Self::default()
    }

    fn from(style: ProjectedInlineStyle) -> Self {
        Self {
            is_strong: style.strong,
            is_emphasis: style.emphasis,
            is_strikethrough: style.strikethrough,
            is_link: false,
        }
    }

    fn strikethrough(mut self) -> Self {
        self.is_strikethrough = true;
        self
    }

    fn link(mut self) -> Self {
        self.is_link = true;
        self
    }
}

#[derive(Clone, Copy)]
enum RunStyle {
    Marker,
    TableBorder,
    Strikethrough(InlineRunStyle),
    CodeBlock,
    EscapeMarker,
    Inline(InlineRunStyle),
}

fn push_text_run(
    runs: &mut Vec<TextRun>,
    len: usize,
    style: RunStyle,
    presentation: LinePresentation,
    text_style: &TextStyle,
) {
    if len == 0 {
        return;
    }

    let mut font = text_style.font();
    let inline = match style {
        RunStyle::Inline(style) => style,
        RunStyle::Strikethrough(style) => style,
        _ => InlineRunStyle::default(),
    };
    // GPUI 0.2.2 clips the left edges of macOS system glyphs at display sizes.
    // Use a fixed face for both the revealed marker and the heading text.
    #[cfg(target_os = "macos")]
    if presentation.is_heading {
        font.family = "Helvetica Neue".into();
    }
    if presentation.is_heading || presentation.is_table_header || inline.is_strong {
        font.weight = if inline.is_strong {
            FontWeight::BLACK
        } else {
            FontWeight::BOLD
        };
    }
    if inline.is_emphasis {
        font = font.italic();
    }
    let color = if matches!(style, RunStyle::EscapeMarker) {
        rgb(0x8f8a82).into()
    } else if matches!(style, RunStyle::TableBorder) {
        rgb(TABLE_BORDER_COLOR).into()
    } else if matches!(style, RunStyle::Marker) {
        rgb(MARKDOWN_MARKER_COLOR).into()
    } else if inline.is_link {
        rgb(LINK_TEXT_COLOR).into()
    } else if presentation.is_heading {
        rgb(0x25231f).into()
    } else if presentation.is_blockquote {
        rgb(0x5f6267).into()
    } else if presentation.is_checked_task && !matches!(style, RunStyle::Marker) {
        rgb(0x8f8a82).into()
    } else {
        text_style.color
    };

    let underline = if inline.is_link {
        Some(link_underline())
    } else if inline.is_strong || inline.is_emphasis {
        Some(font_run_boundary_marker())
    } else {
        None
    };
    let strikethrough = if inline.is_strikethrough || matches!(style, RunStyle::Strikethrough(_)) {
        Some(strikethrough_style())
    } else {
        None
    };

    runs.push(TextRun {
        len,
        font,
        color,
        background_color: None,
        underline,
        strikethrough,
    });
}

fn font_run_boundary_marker() -> UnderlineStyle {
    // GPUI 0.2.2 can merge runs when only the font changes.
    // A zero-width transparent underline separates the font run without drawing.
    UnderlineStyle {
        thickness: px(0.0),
        color: Some(rgba(0x00000000).into()),
        wavy: false,
    }
}

fn link_underline() -> UnderlineStyle {
    UnderlineStyle {
        thickness: px(1.0),
        color: Some(rgb(LINK_TEXT_COLOR).into()),
        wavy: false,
    }
}

fn strikethrough_style() -> StrikethroughStyle {
    StrikethroughStyle {
        thickness: px(1.0),
        color: Some(rgb(0x25231f).into()),
    }
}

fn code_background_ranges(segments: &[ProjectedVisibleSegment<'_>]) -> Vec<TextRange> {
    segments
        .iter()
        .filter_map(|segment| match segment.kind {
            ProjectedSegmentKind::CodeMarker | ProjectedSegmentKind::CodeContent => {
                Some(segment.visible_range)
            }
            ProjectedSegmentKind::Text
            | ProjectedSegmentKind::HeadingMarker
            | ProjectedSegmentKind::HorizontalRuleMarker
            | ProjectedSegmentKind::BlockquoteMarker
            | ProjectedSegmentKind::ListMarker
            | ProjectedSegmentKind::EscapeMarker
            | ProjectedSegmentKind::StrongMarker
            | ProjectedSegmentKind::StrongContent
            | ProjectedSegmentKind::EmphasisMarker
            | ProjectedSegmentKind::EmphasisContent
            | ProjectedSegmentKind::StrikethroughMarker
            | ProjectedSegmentKind::StrikethroughContent
            | ProjectedSegmentKind::CodeBlockFence
            | ProjectedSegmentKind::CodeBlockContent
            | ProjectedSegmentKind::TableMarker
            | ProjectedSegmentKind::LinkMarker
            | ProjectedSegmentKind::LinkText
            | ProjectedSegmentKind::LinkDestination => None,
        })
        .collect()
}

fn blockquote_bar_quad(bounds: Bounds<Pixels>) -> PaintQuad {
    fill(blockquote_bar_bounds(bounds), rgb(0xaeb6bf))
}

fn blockquote_bar_bounds(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(
            bounds.left() + px(BLOCKQUOTE_BAR_LEFT_INSET),
            bounds.top() + px(BLOCKQUOTE_BAR_TOP_INSET),
        ),
        size(
            px(BLOCKQUOTE_BAR_WIDTH),
            bounds.bottom()
                - bounds.top()
                - px(BLOCKQUOTE_BAR_TOP_INSET)
                - px(BLOCKQUOTE_BAR_BOTTOM_INSET),
        ),
    )
}

fn record_blockquote_bar_run(
    runs: &mut Vec<Bounds<Pixels>>,
    current_run: &mut Option<Bounds<Pixels>>,
    bounds: Bounds<Pixels>,
    is_blockquote: bool,
) {
    if is_blockquote {
        let bounds = match current_run.take() {
            Some(run) => merge_blockquote_bar_bounds(run, bounds),
            None => bounds,
        };
        *current_run = Some(bounds);
    } else {
        flush_blockquote_bar_run(runs, current_run);
    }
}

fn flush_blockquote_bar_run(
    runs: &mut Vec<Bounds<Pixels>>,
    current_run: &mut Option<Bounds<Pixels>>,
) {
    if let Some(run) = current_run.take() {
        runs.push(run);
    }
}

fn merge_blockquote_bar_bounds(start: Bounds<Pixels>, end: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::from_corners(
        point(start.left(), start.top()),
        point(start.right(), end.bottom()),
    )
}

fn record_code_block_background_run(
    runs: &mut Vec<Bounds<Pixels>>,
    current_run: &mut Option<Bounds<Pixels>>,
    bounds: Bounds<Pixels>,
    is_code_block: bool,
) {
    if is_code_block {
        let bounds = match current_run.take() {
            Some(run) => merge_code_block_background_bounds(run, bounds),
            None => bounds,
        };
        *current_run = Some(bounds);
    } else {
        flush_code_block_background_run(runs, current_run);
    }
}

fn flush_code_block_background_run(
    runs: &mut Vec<Bounds<Pixels>>,
    current_run: &mut Option<Bounds<Pixels>>,
) {
    if let Some(run) = current_run.take() {
        runs.push(run);
    }
}

fn merge_code_block_background_bounds(
    start: Bounds<Pixels>,
    end: Bounds<Pixels>,
) -> Bounds<Pixels> {
    Bounds::from_corners(
        point(start.left(), start.top()),
        point(start.right(), end.bottom()),
    )
}

#[cfg(test)]
fn collect_blockquote_bar_bounds(lines: &[(Bounds<Pixels>, bool)]) -> Vec<Bounds<Pixels>> {
    let mut runs = Vec::new();
    let mut current_run = None;

    for (bounds, is_blockquote) in lines {
        record_blockquote_bar_run(&mut runs, &mut current_run, *bounds, *is_blockquote);
    }

    flush_blockquote_bar_run(&mut runs, &mut current_run);
    runs
}

#[cfg(test)]
fn collect_code_block_background_bounds(lines: &[(Bounds<Pixels>, bool)]) -> Vec<Bounds<Pixels>> {
    let mut runs = Vec::new();
    let mut current_run = None;

    for (bounds, is_code_block) in lines {
        record_code_block_background_run(&mut runs, &mut current_run, *bounds, *is_code_block);
    }

    flush_code_block_background_run(&mut runs, &mut current_run);
    runs
}

fn code_background_quads(
    segments: &[ProjectedVisibleSegment<'_>],
    line: &LineSnapshot,
) -> Vec<PaintQuad> {
    code_background_ranges(segments)
        .into_iter()
        .flat_map(|range| code_background_quads_for_range(line, range))
        .collect()
}

fn code_block_background_quad(bounds: Bounds<Pixels>) -> PaintQuad {
    quad(
        bounds,
        px(CODE_BLOCK_CORNER_RADIUS),
        rgba(CODE_BLOCK_BACKGROUND_COLOR),
        px(0.0),
        rgba(0x00000000),
        BorderStyle::Solid,
    )
}

fn link_hitboxes_for_segments(
    projected: &ProjectedLine<'_>,
    segments: &[ProjectedVisibleSegment<'_>],
    line: &LineSnapshot,
) -> Vec<LinkHitbox> {
    let mut hitboxes = Vec::new();

    for segment in segments {
        if !matches!(segment.kind, ProjectedSegmentKind::LinkText) {
            continue;
        }

        let Some(url) = projected
            .reference_destination(segment.source_range.start)
            .or_else(|| {
                link_destination_from_source(
                    projected.source,
                    projected.range.start,
                    segment.source_outer_range,
                )
            })
        else {
            continue;
        };

        for bounds in line.source_range_bounds(segment.source_range, px(2.0)) {
            hitboxes.push(LinkHitbox {
                bounds,
                url: url.to_string(),
            });
        }
    }

    hitboxes
}

fn link_destination_from_source<'a>(
    line_source: &'a str,
    line_start: usize,
    source_outer_range: TextRange,
) -> Option<&'a str> {
    let start = source_outer_range.start.checked_sub(line_start)?;
    let end = source_outer_range.end.checked_sub(line_start)?;
    let source = line_source.get(start..end)?;

    link_destination_from_inline_source(source)
}

fn link_destination_from_inline_source(source: &str) -> Option<&str> {
    for marker in ["***", "**", "*"] {
        if let Some(inner) = source.strip_prefix(marker)
            && !inner.is_empty()
            && let Some(destination) = link_destination_from_inline_source(inner)
        {
            return Some(destination);
        }

        if let Some(inner) = source.strip_suffix(marker)
            && !inner.is_empty()
            && let Some(destination) = link_destination_from_inline_source(inner)
        {
            return Some(destination);
        }
    }

    if is_supported_link_destination(source) {
        return Some(source);
    }

    if let Some(url) = source
        .strip_prefix('<')
        .and_then(|source| source.strip_suffix('>'))
        && is_supported_link_destination(url)
    {
        return Some(url);
    }

    if let Some(destination) = link_destination_from_markdown_link(source) {
        return Some(destination);
    }

    None
}

fn link_destination_from_markdown_link(source: &str) -> Option<&str> {
    let separator = source.find("](")?;
    source
        .strip_prefix('[')?
        .strip_suffix(')')
        .and_then(|_| source.get(separator + 2..source.len() - 1))
        .and_then(hanji_markdown::link_target)
        .filter(|destination| {
            is_supported_link_destination(destination)
                || crate::navigation::local_link(destination).is_some()
        })
}

fn is_supported_link_destination(destination: &str) -> bool {
    if destination.chars().any(char::is_whitespace) {
        return false;
    }

    destination
        .strip_prefix("https://")
        .or_else(|| destination.strip_prefix("http://"))
        .is_some_and(|rest| !rest.is_empty())
}

fn code_background_quads_for_range(line: &LineSnapshot, range: TextRange) -> Vec<PaintQuad> {
    line.wrapped_range_bounds(range, px(0.0))
        .into_iter()
        .map(|bounds| fill(bounds, rgba(0x25231f2a)))
        .collect()
}

fn quote_depth(line: &ProjectedLine<'_>) -> usize {
    if !matches!(
        line.kind,
        MarkdownLine::Blockquote | MarkdownLine::ListItem { .. }
    ) {
        return 0;
    }
    let end = hanji_markdown::blockquote_content_start(line.source).unwrap_or(0);
    line.source[..end].matches('>').count()
}

fn projected_presentation(line: &ProjectedLine<'_>) -> LinePresentation {
    let mut presentation = line_presentation(line.kind);
    let depth = quote_depth(line);
    if depth > 0 {
        presentation.text_indent = 18. * depth as f32;
        presentation.is_blockquote = true;
    }
    presentation
}

fn line_presentation(line: MarkdownLine) -> LinePresentation {
    match line {
        MarkdownLine::Heading { level } => {
            let font_size = match level {
                1 => 24.0,
                2 => 21.0,
                3 => 19.0,
                _ => 17.0,
            };

            LinePresentation {
                font_size,
                line_height: font_size + 12.0,
                is_heading: true,
                is_blockquote: false,
                is_code_block: false,
                is_checked_task: false,
                is_table_header: false,
                is_table_preview: false,
                text_indent: 0.0,
            }
        }
        MarkdownLine::Blockquote => LinePresentation {
            font_size: FONT_SIZE,
            line_height: LINE_HEIGHT,
            is_heading: false,
            is_blockquote: true,
            is_code_block: false,
            is_checked_task: false,
            is_table_header: false,
            is_table_preview: false,
            text_indent: 18.0,
        },
        MarkdownLine::HorizontalRule => LinePresentation {
            font_size: FONT_SIZE,
            line_height: LINE_HEIGHT,
            is_heading: false,
            is_blockquote: false,
            is_code_block: false,
            is_checked_task: false,
            is_table_header: false,
            is_table_preview: false,
            text_indent: 0.0,
        },
        MarkdownLine::ListItem { task, .. } => LinePresentation {
            font_size: FONT_SIZE,
            line_height: LINE_HEIGHT,
            is_heading: false,
            is_blockquote: false,
            is_code_block: false,
            is_checked_task: matches!(task, Some(MarkdownTaskState::Checked)),
            is_table_header: false,
            is_table_preview: false,
            text_indent: 0.0,
        },
        MarkdownLine::CodeBlock { .. } => LinePresentation {
            font_size: FONT_SIZE,
            line_height: LINE_HEIGHT,
            is_heading: false,
            is_blockquote: false,
            is_code_block: true,
            is_checked_task: false,
            is_table_header: false,
            is_table_preview: false,
            text_indent: CODE_BLOCK_TEXT_INSET,
        },
        MarkdownLine::Table { role } => LinePresentation {
            font_size: FONT_SIZE,
            line_height: if matches!(role, MarkdownTableLine::Delimiter) {
                TABLE_DELIMITER_HEIGHT
            } else {
                LINE_HEIGHT
            },
            is_heading: false,
            is_blockquote: false,
            is_code_block: false,
            is_checked_task: false,
            is_table_header: matches!(role, MarkdownTableLine::Header),
            is_table_preview: true,
            text_indent: 0.0,
        },
        MarkdownLine::Blank | MarkdownLine::Paragraph => LinePresentation {
            font_size: FONT_SIZE,
            line_height: LINE_HEIGHT,
            is_heading: false,
            is_blockquote: false,
            is_code_block: false,
            is_checked_task: false,
            is_table_header: false,
            is_table_preview: false,
            text_indent: 0.0,
        },
    }
}

fn caret_quad(lines: &[LineSnapshot], offset: usize, opacity: f32) -> Option<PaintQuad> {
    let line = line_for_offset(lines, offset)?;
    let position = line.source_caret_position(offset)?;

    Some(fill(
        Bounds::new(
            point(
                line.bounds.left() + position.x,
                line.bounds.top() + position.y,
            ),
            size(px(2.0), line.line_height),
        ),
        rgb_with_opacity(CARET_COLOR, opacity),
    ))
}

fn rgb_with_opacity(color: u32, opacity: f32) -> gpui::Rgba {
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;

    rgba((color << 8) | alpha)
}

fn selection_quads(lines: &[LineSnapshot], selection: TextRange) -> Vec<PaintQuad> {
    if selection.is_empty() {
        return Vec::new();
    }

    lines
        .iter()
        .flat_map(|line| {
            let start = selection.start.max(line.range.start);
            let end = selection.end.min(line.range.end);

            if start >= end {
                return Vec::new();
            }

            line.source_range_bounds(TextRange::new(start, end), px(0.0))
                .into_iter()
                .map(|bounds| fill(bounds, rgba(0x276ef140)))
                .collect()
        })
        .collect()
}

fn table_cell_selection_quads(
    lines: &[LineSnapshot],
    selection: TableCellSelection,
) -> (Option<PaintQuad>, Vec<PaintQuad>) {
    let cell_bounds = lines
        .iter()
        .flat_map(|line| {
            line.table_cell_bounds_for_selection(
                selection.table_range,
                selection.row_start,
                selection.row_end,
                selection.column_start,
                selection.column_end,
            )
        })
        .collect::<Vec<_>>();
    let Some(geometry) = table_cell_selection_geometry(&cell_bounds) else {
        return (None, Vec::new());
    };
    let background = fill(
        geometry.outer_bounds,
        rgba(TABLE_SELECTION_BACKGROUND_COLOR),
    );
    let mut quads = geometry
        .inner_lines
        .into_iter()
        .map(|bounds| fill(bounds, rgb(MARKDOWN_MARKER_COLOR)))
        .collect::<Vec<_>>();
    quads.push(quad(
        geometry.outer_bounds,
        px(0.0),
        rgba(0x00000000),
        px(2.0),
        rgb(MARKDOWN_MARKER_COLOR),
        BorderStyle::Solid,
    ));

    (Some(background), quads)
}

struct TableCellSelectionGeometry {
    outer_bounds: Bounds<Pixels>,
    inner_lines: Vec<Bounds<Pixels>>,
}

fn table_cell_selection_geometry(
    cell_bounds: &[Bounds<Pixels>],
) -> Option<TableCellSelectionGeometry> {
    let first = *cell_bounds.first()?;
    let left = cell_bounds
        .iter()
        .fold(first.left(), |left, bounds| left.min(bounds.left()));
    let top = cell_bounds
        .iter()
        .fold(first.top(), |top, bounds| top.min(bounds.top()));
    let right = cell_bounds
        .iter()
        .fold(first.right(), |right, bounds| right.max(bounds.right()));
    let bottom = cell_bounds
        .iter()
        .fold(first.bottom(), |bottom, bounds| bottom.max(bounds.bottom()));
    let outer_bounds = Bounds::from_corners(point(left, top), point(right, bottom));
    let mut verticals = Vec::new();
    let mut horizontals = Vec::new();

    for bounds in cell_bounds {
        let vertical = bounds.right();
        if vertical > left && vertical < right && !verticals.contains(&vertical) {
            verticals.push(vertical);
        }
        let horizontal = bounds.bottom();
        if horizontal > top && horizontal < bottom && !horizontals.contains(&horizontal) {
            horizontals.push(horizontal);
        }
    }

    let mut inner_lines = verticals
        .into_iter()
        .map(|x| Bounds::new(point(x, top), size(px(1.0), bottom - top)))
        .collect::<Vec<_>>();
    inner_lines.extend(
        horizontals
            .into_iter()
            .map(|y| Bounds::new(point(left, y), size(right - left, px(1.0)))),
    );

    Some(TableCellSelectionGeometry {
        outer_bounds,
        inner_lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::FontStyle;
    use hanji_core::Document;
    use hanji_markdown::{MarkdownCodeBlockLine, OrderedListDelimiter};

    #[test]
    fn measured_container_width_uses_current_layout_constraints() {
        assert_eq!(
            measured_container_width(
                Some(px(320.0)),
                AvailableSpace::Definite(px(900.0)),
                px(1200.0),
                Some(px(450.0)),
            ),
            px(320.0),
        );
        assert_eq!(
            measured_container_width(
                None,
                AvailableSpace::Definite(px(360.0)),
                px(1200.0),
                Some(px(450.0))
            ),
            px(360.0),
        );
        assert_eq!(
            measured_container_width(None, AvailableSpace::MinContent, px(1000.0), None),
            px(960.0),
        );
        assert_eq!(
            measured_container_width(
                None,
                AvailableSpace::MinContent,
                px(1000.0),
                Some(px(750.0))
            ),
            px(750.0),
        );
    }

    #[test]
    fn inline_code_background_ranges_survive_without_strong_runs() {
        let document = Document::new("Capture thought with `code`.");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line.visible_segments();

        assert_eq!(
            code_background_ranges(&segments),
            vec![TextRange::new(
                "Capture thought with ".len(),
                "Capture thought with code".len()
            )]
        );
    }

    #[test]
    fn inline_code_uses_source_backed_background_instead_of_text_run_background() {
        let document = Document::new("Capture **thought** with `code`.");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line.visible_segments();
        let runs = line_text_runs(
            &segments,
            line_presentation(line.kind),
            &TextStyle::default(),
        );

        assert!(runs.iter().all(|run| run.background_color.is_none()));
        assert!(
            runs.iter()
                .find(|run| run.font.weight == FontWeight::BLACK)
                .is_some_and(|run| run.underline.is_some())
        );
        assert_eq!(
            code_background_ranges(&segments),
            vec![TextRange::new(
                "Capture thought with ".len(),
                "Capture thought with code".len()
            )]
        );
    }

    #[test]
    fn inline_code_background_survives_broken_strong_marker() {
        let document = Document::new("Capture **thought* with `code`.");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line.visible_segments();

        assert_eq!(
            code_background_ranges(&segments),
            vec![TextRange::new(
                "Capture **thought* with ".len(),
                "Capture **thought* with code".len()
            )]
        );
    }

    #[test]
    fn fenced_code_block_lines_use_block_presentation() {
        let presentation = line_presentation(MarkdownLine::CodeBlock {
            role: MarkdownCodeBlockLine::Content,
        });

        assert!(!presentation.is_heading);
        assert!(!presentation.is_blockquote);
        assert!(presentation.is_code_block);
        assert_eq!(presentation.font_size, FONT_SIZE);
        assert_eq!(presentation.line_height, LINE_HEIGHT);
        assert_eq!(presentation.text_indent, CODE_BLOCK_TEXT_INSET);
    }

    #[test]
    fn fenced_code_block_content_uses_line_background_not_inline_ranges() {
        let document = Document::new("```\nlet value = `literal`;\n```");
        let projection = project_document(&document);
        let line = &projection.lines()[1];
        let segments = line.visible_segments();

        assert!(line_presentation(line.kind).is_code_block);
        assert!(
            segments
                .iter()
                .all(|segment| matches!(segment.kind, ProjectedSegmentKind::CodeBlockContent))
        );
        assert!(code_background_ranges(&segments).is_empty());
    }

    #[test]
    fn horizontal_rule_lines_use_plain_line_presentation() {
        let presentation = line_presentation(MarkdownLine::HorizontalRule);

        assert!(!presentation.is_heading);
        assert!(!presentation.is_blockquote);
        assert!(!presentation.is_code_block);
        assert!(!presentation.is_checked_task);
        assert_eq!(presentation.font_size, FONT_SIZE);
        assert_eq!(presentation.line_height, LINE_HEIGHT);
        assert_eq!(presentation.text_indent, 0.0);
    }

    #[test]
    fn table_keeps_grid_presentation_while_a_cell_is_active() {
        let document = Document::new("| Name | Status |\n| --- | --- |\n| Hanji | Ready |");
        let projection = project_document(&document);
        let header = &projection.lines()[0];
        let delimiter = &projection.lines()[1];
        let preview = line_presentation(header.kind);

        assert!(preview.is_table_preview);
        assert!(preview.is_table_header);
        assert_eq!(preview.line_height, LINE_HEIGHT);
        assert_eq!(preview.text_indent, 0.0);
        assert_eq!(
            line_presentation(delimiter.kind).line_height,
            TABLE_DELIMITER_HEIGHT
        );

        let caret = TextRange::caret(header.table_cells()[0].content_range.start + 2);
        let segments = header.visible_segments_revealing_source_in(Some(caret));
        assert_eq!(visible_text_from_segments(&segments), "NameStatus");
        assert!(
            segments
                .iter()
                .all(|segment| !matches!(segment.kind, ProjectedSegmentKind::TableMarker))
        );
    }

    #[test]
    fn table_row_height_expands_for_wrapped_cell_content() {
        assert_eq!(
            table_row_height_for_content_height(px(LINE_HEIGHT)),
            px(TABLE_MIN_ROW_HEIGHT)
        );
        assert_eq!(
            table_row_height_for_content_height(px(LINE_HEIGHT * 2.0)),
            px(LINE_HEIGHT * 2.0 + TABLE_TEXT_VERTICAL_INSET * 2.0)
        );
    }

    #[test]
    fn table_cell_breaks_create_independent_visual_source_ranges() {
        let source = "| First<br>Second<br> | Status |\n| --- | --- |";
        let document = Document::new(source);
        let projection = project_document(&document);
        let header = &projection.lines()[0];
        let cell = header.table_cells()[0];
        let ranges = table_cell_line_ranges(header, cell);
        let visual_lines = ranges
            .iter()
            .map(|range| &document.text()[range.start..range.end])
            .collect::<Vec<_>>();

        assert_eq!(visual_lines, vec!["First", "Second", ""]);
    }

    #[test]
    fn table_preview_styles_header_cells_without_pipe_markers() {
        let document = Document::new("| Name | Status |\n| --- | --- |");
        let projection = project_document(&document);
        let header = &projection.lines()[0];
        let segments = header.visible_segments();
        let runs = line_text_runs(
            &segments,
            line_presentation(header.kind),
            &TextStyle::default(),
        );

        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].source, "Name");
        assert_eq!(segments[1].source, "Status");
        assert_eq!(runs[0].font.weight, FontWeight::BOLD);
        assert_eq!(runs[1].font.weight, FontWeight::BOLD);
    }

    #[test]
    fn table_preview_quads_use_equal_columns_and_thin_separators() {
        let table_range = TextRange::new(0, 50);
        let rows = [
            TablePreviewRow {
                table_range,
                container_bounds: Bounds::new(point(px(0.0), px(0.0)), size(px(300.0), px(32.0))),
                column_count: 3,
                role: MarkdownTableLine::Header,
            },
            TablePreviewRow {
                table_range,
                container_bounds: Bounds::new(point(px(0.0), px(32.0)), size(px(300.0), px(0.0))),
                column_count: 3,
                role: MarkdownTableLine::Delimiter,
            },
            TablePreviewRow {
                table_range,
                container_bounds: Bounds::new(point(px(0.0), px(32.0)), size(px(300.0), px(32.0))),
                column_count: 3,
                role: MarkdownTableLine::Body,
            },
        ];

        let quads = table_preview_quads(&rows);
        let outline = &quads[4];

        assert_eq!(quads.len(), 7);
        assert_eq!(outline.bounds.size.width, px(300.0));
        assert_eq!(outline.bounds.size.height, px(64.0));
        assert_eq!(quads[5].bounds.left(), px(100.0));
        assert_eq!(quads[6].bounds.left(), px(200.0));
    }

    #[test]
    fn table_cell_selection_keeps_internal_grid_lines_thin() {
        let cells = vec![
            Bounds::new(point(px(0.0), px(0.0)), size(px(100.0), px(32.0))),
            Bounds::new(point(px(100.0), px(0.0)), size(px(100.0), px(32.0))),
            Bounds::new(point(px(0.0), px(32.0)), size(px(100.0), px(40.0))),
            Bounds::new(point(px(100.0), px(32.0)), size(px(100.0), px(40.0))),
        ];
        let geometry = table_cell_selection_geometry(&cells).unwrap();

        assert_eq!(
            geometry.outer_bounds,
            Bounds::new(point(px(0.0), px(0.0)), size(px(200.0), px(72.0)))
        );
        assert_eq!(geometry.inner_lines.len(), 2);
        assert!(geometry.inner_lines.contains(&Bounds::new(
            point(px(100.0), px(0.0)),
            size(px(1.0), px(72.0)),
        )));
        assert!(geometry.inner_lines.contains(&Bounds::new(
            point(px(0.0), px(32.0)),
            size(px(200.0), px(1.0)),
        )));
    }

    #[test]
    fn revealed_horizontal_rule_marker_uses_green_syntax_color() {
        let document = Document::new("---");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line.visible_segments_revealing_source_in(Some(TextRange::caret(1)));
        let runs = line_text_runs(
            &segments,
            line_presentation(line.kind),
            &TextStyle::default(),
        );

        assert_eq!(segments[0].kind, ProjectedSegmentKind::HorizontalRuleMarker);
        assert_eq!(runs[0].color, rgb(MARKDOWN_MARKER_COLOR).into());
    }

    #[test]
    fn consecutive_fenced_code_lines_share_one_background_run() {
        let lines = [
            (
                Bounds::new(point(px(0.0), px(0.0)), size(px(100.0), px(24.0))),
                true,
            ),
            (
                Bounds::new(point(px(0.0), px(24.0)), size(px(100.0), px(24.0))),
                true,
            ),
            (
                Bounds::new(point(px(0.0), px(48.0)), size(px(100.0), px(24.0))),
                true,
            ),
            (
                Bounds::new(point(px(0.0), px(72.0)), size(px(100.0), px(24.0))),
                false,
            ),
        ];

        let runs = collect_code_block_background_bounds(&lines);

        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].top(), px(0.0));
        assert_eq!(runs[0].bottom(), px(72.0));
    }

    #[test]
    fn revealed_fenced_code_marker_uses_green_syntax_color() {
        let source = "```rust\nlet value = 1;\n```";
        let document = Document::new(source);
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line.visible_segments_revealing_source_in(Some(TextRange::caret(
            source.find("value").unwrap(),
        )));
        let runs = line_text_runs(
            &segments,
            line_presentation(line.kind),
            &TextStyle::default(),
        );

        assert_eq!(segments[0].kind, ProjectedSegmentKind::CodeBlockFence);
        assert_eq!(runs[0].color, rgb(MARKDOWN_MARKER_COLOR).into());
    }

    #[test]
    fn blockquote_lines_use_indented_presentation() {
        let presentation = line_presentation(MarkdownLine::Blockquote);

        assert!(!presentation.is_heading);
        assert!(presentation.is_blockquote);
        assert!(!presentation.is_code_block);
        assert_eq!(presentation.font_size, FONT_SIZE);
        assert_eq!(presentation.line_height, LINE_HEIGHT);
        assert!(!presentation.is_checked_task);
        assert!(presentation.text_indent > 0.0);
    }

    #[test]
    fn list_lines_align_content_with_plain_text() {
        let presentation = line_presentation(MarkdownLine::ListItem {
            marker: MarkdownListMarker::Unordered { marker: '-' },
            task: None,
        });

        assert!(!presentation.is_heading);
        assert!(!presentation.is_blockquote);
        assert!(!presentation.is_code_block);
        assert_eq!(presentation.font_size, FONT_SIZE);
        assert_eq!(presentation.line_height, LINE_HEIGHT);
        assert!(!presentation.is_checked_task);
        assert_eq!(presentation.text_indent, 0.0);
    }

    #[test]
    fn checked_task_content_uses_dim_text_color() {
        let document = Document::new("- [x] Done");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let presentation = line_presentation(line.kind);
        let runs = line_text_runs(
            &line.visible_segments(),
            presentation,
            &TextStyle::default(),
        );

        assert!(presentation.is_checked_task);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].color, rgb(0x8f8a82).into());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn heading_uses_the_same_fixed_face_in_preview_and_while_editing() {
        let document = Document::new("# cocoa **quick**\nbody");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let style = TextStyle::default();
        for selection in [None, Some(TextRange::caret(0)), Some(TextRange::caret(11))] {
            let segments = line.visible_segments_revealing_source_in(selection);
            let runs = line_text_runs(&segments, line_presentation(line.kind), &style);
            assert!(runs.iter().all(|run| run.font.family == "Helvetica Neue"));
        }
        let body = &projection.lines()[1];
        let runs = line_text_runs(
            &body.visible_segments(),
            line_presentation(body.kind),
            &style,
        );
        assert_eq!(runs[0].font.family, style.font().family);
    }

    #[test]
    fn heading_preview_hides_hash_marker_outside_caret() {
        let document = Document::new("# Hanji");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let presentation = line_presentation(line.kind);
        let runs = line_text_runs(
            &line.visible_segments(),
            presentation,
            &TextStyle::default(),
        );

        assert!(presentation.is_heading);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].font.weight, FontWeight::BOLD);
        assert_eq!(runs[0].color, rgb(0x25231f).into());
    }

    #[test]
    fn heading_source_uses_heading_weight_with_green_hash_marker() {
        let document = Document::new("# Hanji");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let presentation = line_presentation(line.kind);
        let runs = line_text_runs(
            &line.visible_segments_revealing_source_in(Some(TextRange::caret(3))),
            presentation,
            &TextStyle::default(),
        );

        assert!(presentation.is_heading);
        assert_eq!(runs.len(), 3);
        assert!(runs.iter().all(|run| run.font.weight == FontWeight::BOLD));
        assert_eq!(runs[0].color, rgb(MARKDOWN_MARKER_COLOR).into());
        assert_eq!(runs[1].color, rgb(0x25231f).into());
        assert_eq!(runs[2].color, rgb(0x25231f).into());
    }

    #[test]
    fn empty_heading_source_colors_only_hash_as_marker() {
        let document = Document::new("# ");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let presentation = line_presentation(line.kind);
        let runs = line_text_runs(
            &line.visible_segments_revealing_source_in(Some(TextRange::caret(2))),
            presentation,
            &TextStyle::default(),
        );

        assert!(presentation.is_heading);
        assert_eq!(runs.len(), 2);
        assert!(runs.iter().all(|run| run.font.weight == FontWeight::BOLD));
        assert_eq!(runs[0].color, rgb(MARKDOWN_MARKER_COLOR).into());
        assert_eq!(runs[1].color, rgb(0x25231f).into());
    }

    #[test]
    fn revealed_inline_markers_use_green() {
        let source = "This is **bold** and `code`";
        let document = Document::new(source);
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line.visible_segments_revealing_source_in(Some(TextRange::new(
            "This is ".len(),
            source.len(),
        )));
        let runs = line_text_runs(
            &segments,
            line_presentation(line.kind),
            &TextStyle::default(),
        );

        for (segment, run) in segments.iter().zip(runs.iter()) {
            if matches!(
                segment.kind,
                ProjectedSegmentKind::StrongMarker | ProjectedSegmentKind::CodeMarker
            ) {
                assert_eq!(run.color, rgb(MARKDOWN_MARKER_COLOR).into());
            }
        }
    }

    #[test]
    fn link_text_uses_yellow_color_with_underline() {
        let document = Document::new("Read [Hanji](https://hanji.local)");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let text_style = TextStyle::default();
        let segments = line.visible_segments();
        let runs = line_text_runs(&segments, line_presentation(line.kind), &text_style);
        let link_run = segments
            .iter()
            .zip(runs.iter())
            .find(|(segment, _)| matches!(segment.kind, ProjectedSegmentKind::LinkText))
            .map(|(_, run)| run)
            .expect("link text run");

        assert_eq!(link_run.color, rgb(LINK_TEXT_COLOR).into());
        assert_eq!(
            link_run
                .underline
                .as_ref()
                .and_then(|underline| underline.color),
            Some(rgb(LINK_TEXT_COLOR).into())
        );
    }

    #[test]
    fn nested_link_text_combines_style_with_link_presentation() {
        let document = Document::new("Read ***[Hanji](https://hanji.local)***");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line.visible_segments();
        let runs = line_text_runs(
            &segments,
            line_presentation(line.kind),
            &TextStyle::default(),
        );
        let link_run = segments
            .iter()
            .zip(runs.iter())
            .find(|(segment, _)| {
                matches!(segment.kind, ProjectedSegmentKind::LinkText)
                    && segment.style == ProjectedInlineStyle::strong_emphasis()
            })
            .map(|(_, run)| run)
            .expect("strong emphasis link text run");

        assert_eq!(link_run.color, rgb(LINK_TEXT_COLOR).into());
        assert_eq!(link_run.font.weight, FontWeight::BLACK);
        assert_eq!(link_run.font.style, FontStyle::Italic);
        assert_eq!(
            link_run
                .underline
                .as_ref()
                .and_then(|underline| underline.color),
            Some(rgb(LINK_TEXT_COLOR).into())
        );
    }

    #[test]
    fn mixed_strong_range_combines_link_style_with_text() {
        let document = Document::new("Read **hello [Hanji](https://hanji.local) now**");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line.visible_segments();
        let runs = line_text_runs(
            &segments,
            line_presentation(line.kind),
            &TextStyle::default(),
        );
        let link_run = segments
            .iter()
            .zip(runs.iter())
            .find(|(segment, _)| matches!(segment.kind, ProjectedSegmentKind::LinkText))
            .map(|(_, run)| run)
            .expect("strong link text run");

        assert_eq!(link_run.color, rgb(LINK_TEXT_COLOR).into());
        assert_eq!(link_run.font.weight, FontWeight::BLACK);
        assert!(runs.iter().any(|run| run.font.weight == FontWeight::BLACK));
    }

    #[test]
    fn nested_inline_code_combines_style_with_code_background() {
        let document = Document::new("Use ***`code`*** now");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line.visible_segments();
        let runs = line_text_runs(
            &segments,
            line_presentation(line.kind),
            &TextStyle::default(),
        );
        let code_run = segments
            .iter()
            .zip(runs.iter())
            .find(|(segment, _)| {
                matches!(segment.kind, ProjectedSegmentKind::CodeContent)
                    && segment.style == ProjectedInlineStyle::strong_emphasis()
            })
            .map(|(_, run)| run)
            .expect("strong emphasis code text run");

        assert_eq!(code_run.font.weight, FontWeight::BLACK);
        assert_eq!(code_run.font.style, FontStyle::Italic);
        assert_eq!(
            code_background_ranges(&segments),
            vec![TextRange::new("Use ".len(), "Use code".len())]
        );
    }

    #[test]
    fn strikethrough_content_uses_line_through() {
        let document = Document::new("Remove ~~this~~ text");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let text_style = TextStyle::default();
        let segments = line.visible_segments();
        let runs = line_text_runs(&segments, line_presentation(line.kind), &text_style);
        let strike_run = segments
            .iter()
            .zip(runs.iter())
            .find(|(segment, _)| matches!(segment.kind, ProjectedSegmentKind::StrikethroughContent))
            .map(|(_, run)| run)
            .expect("strikethrough text run");

        assert_eq!(strike_run.color, text_style.color);
        assert!(strike_run.strikethrough.is_some());
    }

    #[test]
    fn strikethrough_combines_with_strong_emphasis() {
        let document = Document::new("Idea ~~***thought***~~ now");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line.visible_segments();
        let runs = line_text_runs(
            &segments,
            line_presentation(line.kind),
            &TextStyle::default(),
        );
        let thought_run = segments
            .iter()
            .zip(runs.iter())
            .find(|(segment, _)| segment.source == "thought")
            .map(|(_, run)| run)
            .expect("combined strikethrough strong emphasis run");

        assert_eq!(thought_run.font.weight, FontWeight::BLACK);
        assert_eq!(thought_run.font.style, FontStyle::Italic);
        assert!(thought_run.strikethrough.is_some());
    }

    #[test]
    fn revealed_link_markers_use_green_and_escape_markers_use_muted_color() {
        let source = "Read [Hanji](https://hanji.local) and \\*";
        let document = Document::new(source);
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line.visible_segments_revealing_source_in(Some(TextRange::new(
            "Read ".len(),
            source.len(),
        )));
        let runs = line_text_runs(
            &segments,
            line_presentation(line.kind),
            &TextStyle::default(),
        );

        for (segment, run) in segments.iter().zip(runs.iter()) {
            match segment.kind {
                ProjectedSegmentKind::LinkMarker => {
                    assert_eq!(run.color, rgb(MARKDOWN_MARKER_COLOR).into());
                }
                ProjectedSegmentKind::EscapeMarker => {
                    assert_eq!(run.color, rgb(0x8f8a82).into());
                }
                _ => {}
            }
        }
    }

    #[test]
    fn extracts_link_destination_from_source_range() {
        let source = "Read [Hanji](https://hanji.local) now";

        assert_eq!(
            link_destination_from_source(source, 0, TextRange::new(5, 33)),
            Some("https://hanji.local")
        );
        assert_eq!(
            link_destination_from_source(
                "Read <https://hanji.local> now",
                0,
                TextRange::new(5, 26)
            ),
            Some("https://hanji.local")
        );
        assert_eq!(
            link_destination_from_source(
                "Visit https://hanji.local. now",
                0,
                TextRange::new(6, 25)
            ),
            Some("https://hanji.local")
        );
        assert_eq!(
            link_destination_from_source(
                "Read ***[Hanji](https://hanji.local)*** now",
                0,
                TextRange::new(5, 39)
            ),
            Some("https://hanji.local")
        );
        assert_eq!(
            link_destination_from_source(
                "Read *<https://hanji.local>* now",
                0,
                TextRange::new(5, 28)
            ),
            Some("https://hanji.local")
        );
        assert_eq!(
            link_destination_from_source(
                "Visit **https://hanji.local** now",
                0,
                TextRange::new(6, 29)
            ),
            Some("https://hanji.local")
        );
        assert_eq!(
            link_destination_from_source(
                "Read **[Hanji](https://hanji.local) now**",
                0,
                TextRange::new(5, 35)
            ),
            Some("https://hanji.local")
        );
        assert_eq!(
            link_destination_from_source(
                "Read **now [Hanji](https://hanji.local)**",
                0,
                TextRange::new(11, 41)
            ),
            Some("https://hanji.local")
        );
        let mailto_source = "Read [Mail](mailto:hi) now";
        assert_eq!(
            link_destination_from_source(
                mailto_source,
                0,
                TextRange::new("Read ".len(), "Read [Mail](mailto:hi)".len())
            ),
            None
        );
        assert_eq!(
            link_destination_from_source(source, 0, TextRange::new(0, source.len())),
            None
        );
    }

    #[test]
    fn list_marker_preview_text_uses_visual_markers() {
        assert_eq!(
            list_marker_preview_text(MarkdownListMarker::Unordered { marker: '-' }, None),
            "\u{2022}"
        );
        assert_eq!(
            list_marker_preview_text(
                MarkdownListMarker::Ordered {
                    number: 3,
                    delimiter: OrderedListDelimiter::Dot,
                },
                None
            ),
            "3."
        );
        assert_eq!(
            list_marker_preview_text(
                MarkdownListMarker::Ordered {
                    number: 3,
                    delimiter: OrderedListDelimiter::Paren,
                },
                None
            ),
            "3)"
        );
    }

    #[test]
    fn unordered_bullet_marker_uses_smaller_preview_font() {
        let presentation = line_presentation(MarkdownLine::ListItem {
            marker: MarkdownListMarker::Unordered { marker: '-' },
            task: None,
        });

        assert_eq!(
            list_marker_font_size(
                MarkdownListMarker::Unordered { marker: '-' },
                None,
                presentation
            ),
            LIST_BULLET_FONT_SIZE
        );
        assert_eq!(
            list_marker_font_size(
                MarkdownListMarker::Ordered {
                    number: 1,
                    delimiter: OrderedListDelimiter::Dot,
                },
                None,
                presentation
            ),
            FONT_SIZE
        );
        assert_eq!(
            list_marker_font_size(
                MarkdownListMarker::Unordered { marker: '-' },
                Some(MarkdownTaskState::Unchecked),
                presentation
            ),
            CHECKBOX_MARKER_FONT_SIZE
        );
    }

    #[test]
    fn task_list_marker_preview_text_uses_checkbox_markers() {
        assert_eq!(
            list_marker_preview_text(
                MarkdownListMarker::Unordered { marker: '-' },
                Some(MarkdownTaskState::Unchecked)
            ),
            "\u{2610}"
        );
        assert_eq!(
            list_marker_preview_text(
                MarkdownListMarker::Unordered { marker: '-' },
                Some(MarkdownTaskState::Checked)
            ),
            "\u{2611}"
        );
    }

    #[test]
    fn hidden_task_list_content_uses_base_marker_width() {
        assert_eq!(
            hidden_list_content_marker_source(
                "- [ ] ",
                MarkdownLine::ListItem {
                    marker: MarkdownListMarker::Unordered { marker: '-' },
                    task: Some(MarkdownTaskState::Unchecked),
                },
            ),
            "- "
        );
        assert_eq!(
            hidden_list_content_marker_source(
                "  -   [x] ",
                MarkdownLine::ListItem {
                    marker: MarkdownListMarker::Unordered { marker: '-' },
                    task: Some(MarkdownTaskState::Checked),
                },
            ),
            "  -   "
        );
        assert_eq!(
            hidden_list_content_marker_source(
                "12. [ ] ",
                MarkdownLine::ListItem {
                    marker: MarkdownListMarker::Ordered {
                        number: 12,
                        delimiter: OrderedListDelimiter::Dot,
                    },
                    task: Some(MarkdownTaskState::Unchecked),
                },
            ),
            "12. "
        );
    }

    #[test]
    fn hidden_task_list_content_adds_checkbox_gap() {
        assert_eq!(
            hidden_list_content_extra_gap(MarkdownLine::ListItem {
                marker: MarkdownListMarker::Unordered { marker: '-' },
                task: Some(MarkdownTaskState::Unchecked),
            }),
            CHECKBOX_CONTENT_GAP
        );
        assert_eq!(
            hidden_list_content_extra_gap(MarkdownLine::ListItem {
                marker: MarkdownListMarker::Unordered { marker: '-' },
                task: None,
            }),
            0.0
        );
    }

    #[test]
    fn revealed_list_source_counts_as_line_marker() {
        let document = Document::new("- Item");
        let projection = project_document(&document);
        let line = &projection.lines()[0];

        assert!(!line_marker_is_revealed(&line.visible_segments()));
        assert!(line_marker_is_revealed(
            &line.visible_segments_revealing_source_in(Some(TextRange::caret(1)))
        ));
    }

    #[test]
    fn consecutive_blockquote_lines_share_one_bar_run() {
        let lines = [
            (
                Bounds::new(point(px(0.0), px(0.0)), size(px(100.0), px(24.0))),
                true,
            ),
            (
                Bounds::new(point(px(0.0), px(24.0)), size(px(100.0), px(24.0))),
                true,
            ),
            (
                Bounds::new(point(px(0.0), px(48.0)), size(px(100.0), px(24.0))),
                false,
            ),
            (
                Bounds::new(point(px(0.0), px(72.0)), size(px(100.0), px(24.0))),
                true,
            ),
        ];

        let runs = collect_blockquote_bar_bounds(&lines);

        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].top(), px(0.0));
        assert_eq!(runs[0].bottom(), px(48.0));
        assert_eq!(runs[1].top(), px(72.0));
        assert_eq!(runs[1].bottom(), px(96.0));
    }

    #[test]
    fn blockquote_bar_extends_to_run_bottom() {
        let bounds = Bounds::new(point(px(10.0), px(20.0)), size(px(100.0), px(48.0)));
        let bar = blockquote_bar_bounds(bounds);

        assert_eq!(bar.left(), px(14.0));
        assert_eq!(bar.top(), px(22.0));
        assert_eq!(bar.right(), px(17.0));
        assert_eq!(bar.bottom(), px(68.0));
    }

    #[test]
    fn single_asterisk_emphasis_uses_italic_runs() {
        let document = Document::new("Capture *thought* with `code`.");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line.visible_segments();
        let runs = line_text_runs(
            &segments,
            line_presentation(line.kind),
            &TextStyle::default(),
        );

        assert!(
            runs.iter()
                .find(|run| run.font.style == FontStyle::Italic)
                .is_some_and(|run| run.underline.is_some())
        );
        assert!(runs.iter().all(|run| run.font.weight != FontWeight::BLACK));
        assert_eq!(
            code_background_ranges(&segments),
            vec![TextRange::new(
                "Capture thought with ".len(),
                "Capture thought with code".len()
            )]
        );
    }

    #[test]
    fn caret_inside_strong_reveals_only_that_inline_source() {
        let document = Document::new("Capture **thought** with `code`.");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line
            .visible_segments_revealing_source_in(Some(TextRange::caret("Capture **tho".len())));

        assert_eq!(
            visible_text_from_segments(&segments),
            "Capture **thought** with code."
        );
        assert_eq!(
            code_background_ranges(&segments),
            vec![TextRange::new(
                "Capture **thought** with ".len(),
                "Capture **thought** with code".len()
            )]
        );
    }

    #[test]
    fn caret_inside_code_reveals_code_markers() {
        let document = Document::new("Capture **thought** with `code`.");
        let projection = project_document(&document);
        let line = &projection.lines()[0];
        let segments = line.visible_segments_revealing_source_in(Some(TextRange::caret(
            "Capture **thought** with `co".len(),
        )));

        assert_eq!(
            visible_text_from_segments(&segments),
            "Capture thought with `code`."
        );
        assert_eq!(
            code_background_ranges(&segments),
            vec![
                TextRange::new(
                    "Capture thought with ".len(),
                    "Capture thought with `".len()
                ),
                TextRange::new(
                    "Capture thought with `".len(),
                    "Capture thought with `code".len()
                ),
                TextRange::new(
                    "Capture thought with `code".len(),
                    "Capture thought with `code`".len()
                ),
            ]
        );
    }
}
