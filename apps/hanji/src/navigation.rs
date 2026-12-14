use super::*;
use percent_encoding::percent_decode_str;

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
        let projection = doc.cached_projection();
        let line = projection
            .lines()
            .iter()
            .find(|l| l.range.start <= range.start && range.end <= l.range.end)?;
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
                self.open_local_document(path, Some(fragment), window, cx);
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

    pub(super) fn toggle_outline(
        &mut self,
        _: &ToggleOutline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_browser_visible = !self.file_browser_visible || !self.outline_visible;
        self.outline_visible = self.file_browser_visible;
        self.file_browser_scroll.set_offset(point(px(0.), px(0.)));
        self.animate_file_browser_width(window, cx);
        cx.notify();
    }

    pub(super) fn render_outline(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let entries = self.session.editor().outline();
        let mut list = div()
            .id("headings")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.file_browser_scroll);
        if entries.is_empty() {
            list = list.child(
                div()
                    .text_xs()
                    .text_color(rgb(0x6b7280))
                    .child("No headings"),
            );
        }
        for item in entries {
            list = list.child(
                div()
                    .id(("heading", item.offset))
                    .pl(px(6. + (item.level - 1) as f32 * 12.))
                    .py_1()
                    .pr_1()
                    .rounded(px(5.))
                    .text_sm()
                    .text_color(rgb(0x374151))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .hover(|style| style.bg(rgb(0xf3f4f6)))
                    .on_click(cx.listener(move |editor, _, window, cx| {
                        window.focus(&editor.focus_handle);
                        editor.move_caret(item.offset, cx);
                        editor.reveal_after_layout(window, cx);
                    }))
                    .child(item.title),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(self.file_browser_width))
            .overflow_hidden()
            .border_r_1()
            .border_color(rgb(APP_DIVIDER_COLOR))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .p_3()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_sm()
                            .child("Outline")
                            .child(self.render_file_browser_button("Files", ToggleFileBrowser, cx)),
                    )
                    .child(list),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
