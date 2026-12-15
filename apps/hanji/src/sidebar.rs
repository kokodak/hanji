use super::*;

const MIN_WIDTH: f32 = 168.;
const EDITOR_SPACE: f32 = 300.;
const GRIP: f32 = 9.;

pub(super) struct Resize {
    original: f32,
    offset: Pixels,
}

fn bounded_width(width: f32, window: &Window) -> f32 {
    let available = f32::from(window.viewport_size().width);
    let max = (available - EDITOR_SPACE)
        .max(MIN_WIDTH)
        .min(available * 0.6);
    width.clamp(MIN_WIDTH.min(max), max)
}

impl Hanji {
    pub(super) fn sidebar_width(&self, window: &Window) -> f32 {
        bounded_width(self.sidebar_preference, window)
    }

    fn begin_sidebar_resize(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_resize = Some(Resize {
            original: self.sidebar_preference,
            offset: event.position.x - px(self.sidebar_width(window)),
        });
        cx.stop_propagation();
        cx.notify();
    }

    fn resize_sidebar(&mut self, x: Pixels, window: &Window, cx: &mut Context<Self>) {
        let Some(drag) = self.sidebar_resize.as_ref() else {
            return;
        };
        let width = bounded_width(f32::from(x - drag.offset).round(), window);
        if self.sidebar_width(window) != width {
            self.sidebar_preference = width;
            self.file_browser_width = width;
            cx.notify();
        }
    }

    fn finish_sidebar_resize(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.resize_sidebar(event.position.x, window, cx);
        self.sidebar_resize = None;
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn cancel_sidebar_resize(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(drag) = self.sidebar_resize.take() else {
            return false;
        };
        self.sidebar_preference = drag.original;
        self.file_browser_width = drag.original;
        cx.notify();
        true
    }

    pub(super) fn sidebar_grip(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("sidebar-divider")
            .debug_selector(|| "sidebar-divider".into())
            .absolute()
            .left(px(width - (GRIP + 1.) / 2.))
            .top_0()
            .w(px(GRIP))
            .h_full()
            .cursor(CursorStyle::ResizeLeftRight)
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::begin_sidebar_resize))
    }

    // Keep receiving drag events when the pointer moves past the narrow divider.
    pub(super) fn sidebar_drag_surface(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .cursor(CursorStyle::ResizeLeftRight)
            .occlude()
            .on_mouse_move(cx.listener(|editor, event: &MouseMoveEvent, window, cx| {
                if event.dragging() {
                    editor.resize_sidebar(event.position.x, window, cx);
                } else {
                    editor.cancel_sidebar_resize(cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_sidebar_resize))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish_sidebar_resize))
    }
}
