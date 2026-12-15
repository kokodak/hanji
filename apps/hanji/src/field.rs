use super::*;
use gpui::{ElementInputHandler, Point, ShapedLine, TextRun, canvas, fill};

/// A single-line native text target with its own selection and undo history.
pub(super) struct Field {
    pub focus: FocusHandle,
    editor: Editor,
    placeholder: &'static str,
    key_context: &'static str,
    marked: Option<Range<usize>>,
    layout: Option<(ShapedLine, Point<Pixels>)>,
}

impl Field {
    pub fn new(placeholder: &'static str, cx: &mut Context<Self>) -> Self {
        let mut editor = Editor::new("");
        editor.set_source_mode(true);
        Self {
            focus: cx.focus_handle(),
            editor,
            placeholder,
            key_context: "SearchField",
            marked: None,
            layout: None,
        }
    }
    pub fn file_filter(cx: &mut Context<Self>) -> Self {
        Self {
            key_context: "FileFilter",
            ..Self::new("File name", cx)
        }
    }
    pub fn value(&self) -> &str {
        self.editor.source()
    }
    pub fn set_value(&mut self, text: &str) {
        self.editor = Editor::new(text);
        self.editor.set_source_mode(true);
        self.marked = None;
    }
    pub fn select_all(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus);
        self.select(0, self.editor.len(), cx);
    }
    fn select(&mut self, a: usize, b: usize, cx: &mut Context<Self>) {
        self.marked = None;
        let _ = self.editor.set_selection(TextSelection::new(a, b));
        cx.notify();
    }
    fn command(&mut self, command: EditorCommand, cx: &mut Context<Self>) {
        self.marked = None;
        let _ = self.editor.execute(command);
        cx.notify();
    }
    fn step(&mut self, d: isize, word: bool, extend: bool, cx: &mut Context<Self>) {
        let s = self.editor.selection();
        let offset = if !extend && !s.range().is_empty() {
            if d < 0 {
                s.range().start
            } else {
                s.range().end
            }
        } else {
            horizontal_target(&self.editor, s.head(), d, word).unwrap_or(s.head())
        };
        self.select(if extend { s.anchor() } else { offset }, offset, cx);
    }
    fn move_to_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        let head = if end { self.editor.len() } else { 0 };
        let anchor = if extend {
            self.editor.selection().anchor()
        } else {
            head
        };
        self.select(anchor, head, cx);
    }
    fn copy_selection(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.editor.selected_source() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
        }
    }
    fn utf16(&self, r: Range<usize>) -> Range<usize> {
        byte_offset_to_utf16(self.value(), r.start)..byte_offset_to_utf16(self.value(), r.end)
    }
    fn input(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        marked: bool,
        sel: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        let text = text.replace(['\r', '\n'], " ");
        let s = self.editor.selection().range();
        let r = range
            .map(|r| utf16_range_to_byte(self.value(), &r))
            .or(self.marked.clone())
            .unwrap_or(s.start..s.end);
        let mut input = if marked || self.marked.is_some() {
            TextInput::composition(&text)
        } else {
            TextInput::literal(&text)
        };
        if let Some(sel) = sel {
            let sel = utf16_range_to_byte(&text, &sel);
            input =
                input.selecting_after(TextSelection::new(r.start + sel.start, r.start + sel.end));
        }
        if self
            .editor
            .replace_text(input.replacing(TextRange::new(r.start, r.end)))
            .is_ok()
        {
            self.marked = (marked && !text.is_empty()).then_some(r.start..r.start + text.len());
            cx.notify();
        }
    }
    fn click(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus);
        if let Some((line, origin)) = &self.layout {
            let i = line.closest_index_for_x(e.position.x - origin.x);
            if e.click_count > 1 {
                self.select_all(w, cx);
            } else {
                self.select(
                    if e.modifiers.shift {
                        self.editor.selection().anchor()
                    } else {
                        i
                    },
                    i,
                    cx,
                );
            }
        }
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = utf16_range_to_byte(self.value(), &r);
        *adjusted = Some(self.utf16(bytes.clone()));
        Some(self.value()[bytes].into())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let s = self.editor.selection();
        Some(UTF16Selection {
            range: self.utf16(s.range().start..s.range().end),
            reversed: s.is_reversed(),
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|r| self.utf16(r))
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
        self.editor.end_undo_group();
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input(r, text, false, None, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        sel: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.input(r, text, true, sel, cx);
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, origin) = self.layout.as_ref()?;
        let bytes = utf16_range_to_byte(self.value(), &r);
        let x = line.x_for_index(bytes.start);
        Some(Bounds::new(
            *origin + point(x, px(0.)),
            size(line.x_for_index(bytes.end) - x, px(22.)),
        ))
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (line, origin) = self.layout.as_ref()?;
        Some(byte_offset_to_utf16(
            self.value(),
            line.closest_index_for_x(p.x - origin.x),
        ))
    }
}

impl Render for Field {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = cx.entity();
        let focus = self.focus.clone();
        let text: SharedString = if self.value().is_empty() {
            self.placeholder.into()
        } else {
            self.value().to_owned().into()
        };
        let style = w.text_style();
        let run = TextRun {
            len: text.len(),
            font: style.font(),
            color: rgb(if self.value().is_empty() {
                0x9ca3af
            } else {
                0x111111
            })
            .into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = w.text_system().shape_line(text, px(13.), &[run], None);
        let sel = self.editor.selection();
        div()
            .id(self.placeholder)
            .flex_1()
            .min_w(px(32.))
            .h(px(26.))
            .px_1()
            .overflow_hidden()
            .border_b_1()
            .border_color(rgb(if focus.is_focused(w) {
                MARKDOWN_MARKER_COLOR
            } else {
                APP_DIVIDER_COLOR
            }))
            .cursor_text()
            .track_focus(&self.focus)
            .key_context(self.key_context)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::click))
            .on_action(cx.listener(|f, _: &SelectAll, w, cx| f.select_all(w, cx)))
            .on_action(cx.listener(|f, _: &Home, _, cx| f.move_to_edge(false, false, cx)))
            .on_action(cx.listener(|f, _: &Up, _, cx| f.move_to_edge(false, false, cx)))
            .on_action(cx.listener(|f, _: &CmdUp, _, cx| f.move_to_edge(false, false, cx)))
            .on_action(cx.listener(|f, _: &End, _, cx| f.move_to_edge(true, false, cx)))
            .on_action(cx.listener(|f, _: &Down, _, cx| f.move_to_edge(true, false, cx)))
            .on_action(cx.listener(|f, _: &CmdDown, _, cx| f.move_to_edge(true, false, cx)))
            .on_action(cx.listener(|f, _: &ShiftUp, _, cx| f.move_to_edge(false, true, cx)))
            .on_action(cx.listener(|f, _: &ShiftCmdLeft, _, cx| f.move_to_edge(false, true, cx)))
            .on_action(cx.listener(|f, _: &ShiftCmdUp, _, cx| f.move_to_edge(false, true, cx)))
            .on_action(cx.listener(|f, _: &ShiftDown, _, cx| f.move_to_edge(true, true, cx)))
            .on_action(cx.listener(|f, _: &ShiftCmdRight, _, cx| f.move_to_edge(true, true, cx)))
            .on_action(cx.listener(|f, _: &ShiftCmdDown, _, cx| f.move_to_edge(true, true, cx)))
            .on_action(cx.listener(|f, _: &Copy, _, cx| f.copy_selection(cx)))
            .on_action(cx.listener(|f, _: &Cut, _, cx| {
                if !f.editor.selection().range().is_empty() {
                    f.copy_selection(cx);
                    f.input(None, "", false, None, cx);
                }
            }))
            .on_action(cx.listener(|f, _: &Paste, _, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    f.input(None, &text, false, None, cx);
                }
            }))
            .on_action(cx.listener(|f, _: &Left, _, cx| f.step(-1, false, false, cx)))
            .on_action(cx.listener(|f, _: &Right, _, cx| f.step(1, false, false, cx)))
            .on_action(cx.listener(|f, _: &ShiftLeft, _, cx| f.step(-1, false, true, cx)))
            .on_action(cx.listener(|f, _: &ShiftRight, _, cx| f.step(1, false, true, cx)))
            .on_action(cx.listener(|f, _: &OptionLeft, _, cx| f.step(-1, true, false, cx)))
            .on_action(cx.listener(|f, _: &OptionRight, _, cx| f.step(1, true, false, cx)))
            .on_action(cx.listener(|f, _: &ShiftOptionLeft, _, cx| f.step(-1, true, true, cx)))
            .on_action(cx.listener(|f, _: &ShiftOptionRight, _, cx| f.step(1, true, true, cx)))
            .on_action(
                cx.listener(|f, _: &Backspace, _, cx| f.command(EditorCommand::DeleteBackward, cx)),
            )
            .on_action(
                cx.listener(|f, _: &Delete, _, cx| f.command(EditorCommand::DeleteForward, cx)),
            )
            .on_action(cx.listener(|f, _: &DeleteWordBackward, _, cx| {
                f.command(EditorCommand::DeleteWordBackward, cx)
            }))
            .on_action(cx.listener(|f, _: &DeleteLineBackward, _, cx| {
                f.command(EditorCommand::DeleteLineBackward, cx)
            }))
            .on_action(cx.listener(|f, _: &Undo, _, cx| f.command(EditorCommand::Undo, cx)))
            .on_action(cx.listener(|f, _: &Redo, _, cx| f.command(EditorCommand::Redo, cx)))
            .on_action(cx.listener(|_, _: &ToggleStrong, _, _| {}))
            .on_action(cx.listener(|_, _: &ToggleItalic, _, _| {}))
            .on_action(cx.listener(|_, _: &ToggleCode, _, _| {}))
            .on_action(cx.listener(|_, _: &InsertLink, _, _| {}))
            .on_action(cx.listener(|_, _: &EditCodeLanguage, _, _| {}))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, cx| {
                        w.handle_input(&focus, ElementInputHandler::new(bounds, field.clone()), cx);
                        let active = focus.is_focused(w);
                        let dx =
                            (line.x_for_index(sel.head()) - bounds.size.width + px(3.)).max(px(0.));
                        let origin = bounds.origin - point(dx, px(0.));
                        if active {
                            let start = line.x_for_index(sel.range().start);
                            let width = (line.x_for_index(sel.range().end) - start).max(px(1.));
                            w.paint_quad(fill(
                                Bounds::new(origin + point(start, px(3.)), size(width, px(18.))),
                                rgb(if sel.range().is_empty() {
                                    MARKDOWN_MARKER_COLOR
                                } else {
                                    0xd9efdd
                                }),
                            ));
                        }
                        let _ = line.paint(origin, px(24.), w, cx);
                        field.update(cx, |f, _| f.layout = Some((line, origin)));
                    },
                )
                .size_full(),
            )
    }
}
