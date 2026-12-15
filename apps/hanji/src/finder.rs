use super::*;
use gpui::Entity;

pub(super) struct Search {
    query: Entity<field::Field>,
    replacement: Entity<field::Field>,
    replace: bool,
    last_query: String,
}

impl Search {
    fn focused(&self, w: &Window, cx: &App) -> bool {
        self.query.read(cx).focus.is_focused(w) || self.replacement.read(cx).focus.is_focused(w)
    }
}

fn next_match(
    matches: &[TextRange],
    selection: TextRange,
    backwards: bool,
    include_current: bool,
) -> Option<TextRange> {
    if backwards {
        matches
            .iter()
            .rev()
            .find(|m| m.end <= selection.start)
            .or(matches.last())
            .copied()
    } else {
        let cursor = if include_current {
            selection.start
        } else {
            selection.end
        };
        matches
            .iter()
            .find(|m| m.start >= cursor)
            .or(matches.first())
            .copied()
    }
}

impl Hanji {
    pub(super) fn open_find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        self.open_search(false, window, cx);
    }

    pub(super) fn open_replace(
        &mut self,
        _: &FindReplace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_search(true, window, cx);
    }

    fn open_search(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_file_filter(window, cx);
        if self.welcome_visible {
            return;
        }
        self.marked_range = None;
        if self.search.is_none() {
            let query = cx.new(|cx| field::Field::new("Find", cx));
            let replacement = cx.new(|cx| field::Field::new("Replace with", cx));
            cx.observe_in(&query, window, |editor, field, window, cx| {
                let Some(search) = &mut editor.search else {
                    return;
                };
                let value = field.read(cx).value();
                if field != search.query || value == search.last_query {
                    return;
                }
                search.last_query = value.to_owned();
                editor.seek(false, true, window, cx);
            })
            .detach();
            self.search = Some(Search {
                query,
                replacement,
                replace,
                last_query: String::new(),
            });
        }
        let search = self.search.as_mut().unwrap();
        search.replace = replace;
        let doc = self.session.editor();
        let r = doc.selection().range();
        let selection = &doc.source()[r.start..r.end];
        search.query.update(cx, |field, cx| {
            if !selection.is_empty() && !selection.contains(['\r', '\n']) {
                field.set_value(selection);
            }
            field.select_all(window, cx);
        });
        cx.notify();
    }

    pub(super) fn close_search(
        &mut self,
        _: &CloseSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cancel_sidebar_resize(cx) || self.dismiss_file_filter(window, cx) {
            return;
        }
        if self.image_resize.take().is_some() {
            cx.notify();
            return;
        }
        if self.search.take().is_some() {
            window.focus(&self.focus_handle);
            cx.notify();
        }
    }

    pub(super) fn search_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(search) = &self.search else {
            return false;
        };
        if !search.focused(window, cx) {
            return false;
        }
        if search.replacement.read(cx).focus.is_focused(window) {
            self.replace_one(&ReplaceOne, window, cx);
        } else {
            self.seek(false, false, window, cx);
        }
        true
    }

    pub(super) fn search_tab(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(search) = &self.search else {
            return false;
        };
        if !search.focused(window, cx) {
            return false;
        }
        let target = if search.replace && search.query.read(cx).focus.is_focused(window) {
            &search.replacement
        } else {
            &search.query
        };
        target.update(cx, |field, cx| field.select_all(window, cx));
        true
    }

    pub(super) fn find_next(&mut self, _: &FindNext, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_none() {
            self.open_search(false, window, cx);
        } else {
            self.seek(false, false, window, cx);
        }
    }

    pub(super) fn find_previous(
        &mut self,
        _: &FindPrevious,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.seek(true, false, window, cx);
    }

    fn seek(
        &mut self,
        backwards: bool,
        include_current: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(search) = &self.search else { return };
        let doc = self.session.editor();
        let matches = doc.find_all(search.query.read(cx).value());
        if let Some(r) = next_match(
            &matches,
            doc.selection().range(),
            backwards,
            include_current,
        ) {
            self.select_from_anchor_to(r.start, r.end, None, cx);
            self.reveal_after_layout(window, cx);
        }
        cx.notify();
    }

    pub(super) fn replace_one(
        &mut self,
        _: &ReplaceOne,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(search) = &self.search else { return };
        let query = search.query.read(cx).value();
        let doc = self.session.editor();
        let r = doc.selection().range();
        if !query.is_empty() && doc.find_all(query).contains(&r) {
            let input = TextInput::literal(search.replacement.read(cx).value());
            self.apply_text_input(input, "Could not replace text.", window, cx);
        }
        self.seek(false, false, window, cx);
    }

    pub(super) fn replace_all(
        &mut self,
        _: &ReplaceAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(search) = &self.search else { return };
        let doc = self.session.editor();
        if let Some(input) = doc.replace_all_input(
            search.query.read(cx).value(),
            search.replacement.read(cx).value(),
        ) {
            self.apply_text_input(input, "Could not replace all matches.", window, cx);
            self.reveal_after_layout(window, cx);
        }
    }

    fn search_button(label: &'static str, action: impl gpui::Action + 'static) -> impl IntoElement {
        navigation::link(label, action)
            .font_family("Menlo")
            .text_xs()
    }

    pub(super) fn render_search(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let search = self.search.as_ref().unwrap();
        let doc = self.session.editor();
        let matches = doc.find_all(search.query.read(cx).value());
        let current = matches
            .iter()
            .position(|r| *r == doc.selection().range())
            .map_or(0, |i| i + 1);
        let mut panel = div()
            .flex()
            .flex_col()
            .font_family("Menlo")
            .text_size(px(13.))
            .gap_1()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(rgb(APP_DIVIDER_COLOR));
        let mut row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().text_color(rgb(MARKDOWN_MARKER_COLOR)).child("/"))
            .child(search.query.clone())
            .child(div().text_xs().text_color(rgb(0x6b7280)).child(format!(
                "[{}/{}]",
                current,
                matches.len()
            )));
        let replacement = search.replace.then(|| search.replacement.clone());
        row = row
            .child(Self::search_button("Previous", FindPrevious))
            .child(Self::search_button("Next", FindNext));
        if replacement.is_none() {
            row = row.child(Self::search_button("Replace…", FindReplace));
        }
        panel = panel.child(row.child(Self::search_button("Done", CloseSearch)));
        if let Some(field) = replacement {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(rgb(MARKDOWN_MARKER_COLOR)).child(":s"))
                    .child(field)
                    .child(Self::search_button("Replace", ReplaceOne))
                    .child(Self::search_button("Replace All", ReplaceAll)),
            );
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_wraps_in_both_directions() {
        let hits = Editor::new("abc abc").find_all("abc");
        assert_eq!(next_match(&hits, hits[1], false, false), Some(hits[0]));
        assert_eq!(next_match(&hits, hits[0], true, false), Some(hits[1]));
        assert_eq!(next_match(&hits, hits[0], false, true), Some(hits[0]));
        assert_eq!(next_match(&[], hits[0], false, true), None);
    }
}
