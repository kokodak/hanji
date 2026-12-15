use super::*;
use percent_encoding::percent_decode_str;

fn action_link(id: &'static str, action: impl gpui::Action + 'static) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(|| id.to_string())
        .flex()
        .flex_shrink_0()
        .items_center()
        .h(px(STATUS_BAR_CONTROL_HEIGHT))
        .whitespace_nowrap()
        .cursor_pointer()
        .underline()
        .text_decoration_1()
        .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
}

pub(super) fn link(
    label: &'static str,
    action: impl gpui::Action + 'static,
) -> impl IntoElement + Styled {
    action_link(label, action)
        .text_color(rgb(MARKDOWN_MARKER_COLOR))
        .hover(|style| style.text_color(rgb(0x145522)))
        .child(label)
}

// Rotate both chevrons around their shared vertical axis. Coordinates are in
// character cells, with the origin halfway between the two glyphs.
fn arrow_projection(progress: f32) -> impl Fn(f32, f32) -> (f32, f32) {
    let (sin, cos) = (std::f32::consts::PI * progress).sin_cos();
    move |x, y| {
        let perspective = 8. / (8. + x * sin);
        (x * cos * perspective, y * perspective)
    }
}

fn turning_arrows(progress: f32, cell: Pixels) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let project = arrow_projection(progress);
            let vertex = |x, y| {
                let (x, y) = project(x, y);
                bounds.center() + point(cell * x, cell * y)
            };
            let mut arrows = gpui::PathBuilder::stroke(px(1.15));
            for center in [-0.5, 0.5] {
                arrows.move_to(vertex(center - 0.4, -0.34));
                arrows.line_to(vertex(center + 0.4, 0.));
                arrows.line_to(vertex(center - 0.4, 0.34));
            }
            if let Ok(path) = arrows.build() {
                window.paint_path(path, window.text_style().color);
            }
        },
    )
    .absolute()
    .left(cell * 6.)
    .top(px(0.))
    .w(cell * 2.)
    .h_full()
}

pub(super) fn files_toggle(progress: f32, cx: &App) -> impl IntoElement {
    let travel = smoothstep(progress);

    // Slide one monospace line behind an eight-character window. Each copy
    // of Files enters at the opposite edge as the other one leaves. Use
    // the font's glyphs at rest and reserve their space during the turn.
    let turning = progress > 0. && progress < 1.;
    let strip = if turning {
        "Files    Files"
    } else if progress == 0. {
        "Files >> Files"
    } else {
        "Files << Files"
    };
    let size = px(13.);
    let text = cx.text_system();
    let font = text.resolve_font(&gpui::font("Menlo"));
    let cell = text.ch_advance(font, size).unwrap_or(px(8.));
    let visible_width = cell * 8.;
    let offset = cell * 6. * (travel - 1.);

    action_link("files-toggle", ToggleFileBrowser)
        .relative()
        .w(visible_width)
        .overflow_hidden()
        .font_family("Menlo")
        .text_size(size)
        .line_height(px(18.))
        .text_color(rgb(MARKDOWN_MARKER_COLOR))
        .hover(|style| style.text_color(rgb(0x145522)))
        .text_decoration_none()
        .child(
            div()
                .debug_selector(|| "files-strip".into())
                .relative()
                .flex_shrink_0()
                .left(offset)
                .child(strip)
                .when(turning, |row| row.child(turning_arrows(progress, cell))),
        )
        .child(
            div()
                .debug_selector(|| "files-underline".into())
                .absolute()
                .bottom(px(4.))
                .left(px(0.))
                .w_full()
                .h(px(1.))
                .bg(rgb(MARKDOWN_MARKER_COLOR)),
        )
}

pub(super) fn welcome_link(
    label: &'static str,
    shortcut: &'static str,
    action: impl gpui::Action + 'static,
) -> impl IntoElement {
    action_link(label, action)
        .justify_between()
        .gap_6()
        .text_decoration_none()
        .text_color(rgb(LINK_TEXT_COLOR))
        .hover(|style| style.text_color(rgb(0xd1a900)))
        .child(div().underline().text_decoration_1().child(label))
        .child(
            div()
                .text_color(rgb(0x68746d))
                .text_size(px(13.))
                .child(shortcut),
        )
}

impl Hanji {
    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_4()
            .h(px(STATUS_BAR_HEIGHT))
            .w_full()
            .pl(px(STATUS_BAR_LEFT_CONTENT_X))
            .pr(px(18.))
            .font_family("Menlo")
            .text_size(px(13.))
            .line_height(px(20.))
            .text_color(rgb(0x68746d))
            .whitespace_nowrap()
            .overflow_hidden()
            .child(files_toggle(self.files_toggle_progress, cx))
            .when(self.files.root.is_some(), |bar| {
                bar.child(link(":find", FindFile))
            });
        let mut status = div()
            .flex_1()
            .min_w(px(0.))
            .overflow_hidden()
            .text_ellipsis()
            .text_size(px(12.));
        if let Some(message) = self.status_message.as_ref() {
            status = status.child(message.clone());
        }
        bar = bar.child(status);
        if self.welcome_visible {
            return bar;
        }

        let doc = self.session.editor();
        let path = self.session.path();
        let name = document_path_label(path);
        let mut document = div()
            .id("current-document")
            .debug_selector(|| "current-document".into())
            .min_w(px(0.))
            .overflow_hidden()
            .text_ellipsis();
        if is_scratch_document_path(path) {
            document = document.child(name);
        } else {
            document = document
                .tooltip(path_tooltip(path.to_owned()))
                .cursor_pointer()
                .underline()
                .text_decoration_1()
                .text_color(rgb(LINK_TEXT_COLOR))
                .hover(|style| style.text_color(rgb(0xd1a900)))
                .on_click(cx.listener(|editor, _, window, cx| {
                    editor.dismiss_file_filter(window, cx);
                    editor.update_file_browser_root_for_session();
                    editor.show_file_browser(window, cx);
                }))
                .child(name);
        }
        let mut details = div()
            .flex()
            .items_center()
            .gap_2()
            .min_w(px(0.))
            .child(document);
        if self.session.is_dirty() {
            details = details.child(div().text_color(rgb(MARKDOWN_MARKER_COLOR)).child("[+]"));
        }
        if self.persistence.external {
            details = details.child("[Changed on disk]");
        } else if self.persistence.autosave && self.session.on_disk() {
            details = details.child("[Auto Save]");
        }
        if doc.source_mode() {
            details = details.child("-- SOURCE --");
        }
        let line = doc
            .line_index_at_offset(doc.selection().head())
            .unwrap_or_default()
            + 1;
        bar.child(details).child(
            div()
                .flex_shrink_0()
                .text_size(px(12.))
                .child(format!("{line}/{}", doc.line_count())),
        )
    }
}

struct PathTooltip(SharedString);

impl Render for PathTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(480.))
            .py_1()
            .px_2()
            .font_family("Menlo")
            .text_size(px(12.))
            .line_height(px(18.))
            .bg(rgb(0x203329))
            .text_color(rgb(0xffffff))
            .child(self.0.clone())
    }
}

pub(super) fn path_tooltip(path: PathBuf) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    move |_, cx| {
        cx.new(|_| PathTooltip(path.display().to_string().into()))
            .into()
    }
}

const MARKER_GAP: f32 = 7.;

fn tree_indent(depth: usize, width: Pixels) -> Pixels {
    // Compress all levels together, leaving room for both markers and a short label.
    let step = ((width - px(96.)) / 6.).clamp(px(0.), px(14.));
    (step * depth.min(6) as f32).floor()
}

pub(super) fn folder_link(
    path: &Path,
    open: bool,
    depth: usize,
    width: Pixels,
) -> gpui::Stateful<gpui::Div> {
    let name = folder_label(path);
    let sign = if open { "-" } else { "+" };
    div()
        .id(SharedString::from(format!("folder:{}", path.display())))
        .debug_selector(|| format!("{sign} {name}/"))
        .tooltip(path_tooltip(path.to_owned()))
        .w_full()
        .min_w(px(0.))
        .h(px(25.))
        .line_height(px(25.))
        .pl(tree_indent(depth, width))
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .cursor_pointer()
        .text_color(rgb(MARKDOWN_MARKER_COLOR))
        .hover(|style| style.text_color(rgb(0x145522)).underline())
        .child(format!("{sign} {name}/"))
}

fn fit_file_label(mut label: String, mut width: Pixels, active: bool, window: &Window) -> String {
    let mut style = window.text_style();
    let size = style.font_size.to_pixels(window.rem_size());
    let measure = |text: &str, style: &gpui::TextStyle| {
        window
            .text_system()
            .layout_line(text, size, &[style.to_run(text.len())], None)
    };
    if active {
        for marker in [">>", "<<"] {
            width -= measure(marker, &style).width.ceil() + px(MARKER_GAP);
        }
        style.font_weight = FontWeight::BOLD;
    }
    let line = measure(&label, &style);
    if line.width.ceil() > width {
        let suffix = "...";
        let available = width.floor() - measure(suffix, &style).width.ceil();
        let end = line.index_for_x(available).unwrap_or(0);
        label.truncate(end);
        label.push_str(suffix);
    }
    label
}

pub(super) fn file_link(
    file: &MarkdownFile,
    label: String,
    active: bool,
    depth: usize,
    width: Pixels,
    window: &Window,
) -> gpui::Stateful<gpui::Div> {
    let indent = tree_indent(depth, width);
    let label = fit_file_label(label, width - indent, active, window);
    let row = div()
        .id(SharedString::from(format!(
            "file-browser-file:{}",
            file.label
        )))
        .tooltip(path_tooltip(file.path.clone()))
        .debug_selector(|| format!("file:{}", file.label))
        .pl(indent)
        .w_full()
        .min_w(px(0.))
        .h(px(25.))
        .flex_shrink_0()
        .line_height(px(25.))
        .cursor_pointer()
        .text_color(rgb(LINK_TEXT_COLOR))
        .hover(|style| style.text_color(rgb(0xd1a900)));
    let name = div()
        .debug_selector(|| {
            let kind = if label.ends_with("...") {
                "short"
            } else {
                "full"
            };
            format!("{kind}-label:{}", file.label)
        })
        .min_w(px(0.))
        .whitespace_nowrap()
        .overflow_hidden()
        .underline()
        .text_decoration_1()
        .text_decoration_color(rgb(LINK_TEXT_COLOR))
        .child(label);
    if !active {
        return row.child(name);
    }

    // Leave both markers visible when the filename needs an ellipsis.
    let marker = |text: &'static str| {
        div()
            .debug_selector(|| text.to_string())
            .flex_shrink_0()
            .text_color(rgb(MARKDOWN_MARKER_COLOR))
            .child(text)
    };
    row.flex()
        .items_center()
        .gap(px(MARKER_GAP))
        .child(marker(">>"))
        .child(name.font_weight(FontWeight::BOLD))
        .child(marker("<<"))
}

pub(super) fn relative_path(raw: &str) -> Option<PathBuf> {
    let value = percent_decode_str(raw).decode_utf8().ok()?;
    if value.is_empty()
        || value.contains([':', '\\', '\0'])
        || Path::new(value.as_ref()).is_absolute()
    {
        return None;
    }
    Some(PathBuf::from(value.as_ref()))
}

pub(super) fn local_link(destination: &str) -> Option<(Option<PathBuf>, String)> {
    let (path, fragment) = destination.split_once('#').unwrap_or((destination, ""));
    let fragment = percent_decode_str(fragment)
        .decode_utf8()
        .ok()?
        .to_lowercase();
    if path.is_empty() {
        return destination.starts_with('#').then_some((None, fragment));
    }
    let path = relative_path(path)?;
    is_markdown_file(&path).then_some((Some(path), fragment))
}

impl Hanji {
    pub(super) fn link_paste(&self, text: &str) -> Option<String> {
        let doc = self.session.editor();
        if doc.source_mode()
            || self.table_cell_selection.is_some()
            || !external::is_supported_external_url(text)
            || text.contains(['\n', '\r', ' ', '\t', '<', '>'])
            || reqwest::Url::parse(text).ok()?.host().is_none()
        {
            return None;
        }
        let label = doc.selected_source()?;
        if label.is_empty() || label.contains(['\n', '\r', '[', ']', '`']) {
            return None;
        }
        let range = doc.selection().range();
        let line = doc.projection_index().line_at_offset(range.start)?;
        if !line.inlines.iter().any(|i| {
            matches!(i.kind, hanji_markdown::MarkdownInline::Text)
                && i.source_range.start <= range.start
                && range.end <= i.source_range.end
        }) {
            return None;
        }
        let url = text.replace('(', "%28").replace(')', "%29");
        Some(format!("[{label}]({url})"))
    }

    pub(super) fn follow_local_link(
        &mut self,
        destination: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((path, fragment)) = local_link(destination) else {
            return false;
        };
        if let Some(path) = path {
            let current = self.session.path();
            if is_scratch_document_path(current) {
                self.status_message = Some("Save the document to follow relative links.".into());
                cx.notify();
                return true;
            }
            let path = current.with_file_name(path);
            if !path.is_file() {
                self.status_message = Some("Linked file not found.".into());
                cx.notify();
                return true;
            }
            if path.canonicalize().ok() != current.canonicalize().ok() {
                self.open_local_document(path, OpenSource::Link(fragment), window, cx);
                return true;
            }
        }
        self.jump_to_fragment(&fragment, window, cx);
        true
    }

    pub(super) fn jump_to_fragment(
        &mut self,
        fragment: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = if fragment.is_empty() {
            Some(0)
        } else {
            self.session
                .editor()
                .outline()
                .into_iter()
                .find(|h| h.anchor == fragment)
                .map(|h| h.offset)
        };
        if let Some(offset) = offset {
            self.status_message = None;
            self.move_caret(offset, cx);
            self.reveal_after_layout(window, cx);
            window.focus(&self.focus_handle);
        } else {
            self.status_message = Some("Heading not found.".into());
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_arrows_turn_edge_on_and_mirror_around_their_center() {
        let mut previous = 1.;
        for step in 0..=20 {
            let progress = step as f32 / 20.;
            let project = arrow_projection(progress);
            let (tip, baseline) = project(0.9, 0.);
            let (back, top) = project(0.1, -0.34);
            assert!(tip < previous);
            assert_eq!(baseline, 0.);
            assert_eq!(top, -project(0.1, 0.34).1);
            match step {
                0..10 => assert!(tip > back),
                10 => assert!(tip.abs() < 0.0001 && back.abs() < 0.0001),
                _ => assert!(tip < back),
            }
            let reverse = arrow_projection(1. - progress);
            assert!((tip + reverse(0.9, 0.).0).abs() < 0.0001);
            previous = tip;
        }
    }

    #[test]
    fn local_destinations_are_decoded_and_limited_to_markdown() {
        assert_eq!(
            local_link("../My%20Notes.md#First"),
            Some((Some("../My Notes.md".into()), "first".into()))
        );
        assert_eq!(local_link("#second"), Some((None, "second".into())));
        for dest in [
            "file:///a.md",
            "https://a.md",
            "//remote/a.md",
            "%2Fetc/file.md",
            "a.txt",
            "javascript:test.md",
        ] {
            assert!(local_link(dest).is_none());
        }
    }
}
