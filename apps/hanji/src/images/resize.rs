use super::*;
use gpui::Point;

const DEFAULT_MAX_HEIGHT: f32 = 320.;
const MIN_SCALE: f32 = 0.25;
const MAX_SCALE: f32 = 2.;
const HANDLE_SIZE: f32 = 12.;
const HIT_SIZE: f32 = 20.;

#[derive(Clone, Copy)]
pub(super) struct Sizing {
    aspect: f32,
    default: f32,
    available: f32,
}

impl Sizing {
    pub(super) fn new(w: f32, h: f32, available: f32) -> Self {
        let aspect = w / h;
        let default = w.min(DEFAULT_MAX_HEIGHT * aspect).min(available);
        Self {
            aspect,
            default,
            available,
        }
    }

    fn clamp(self, width: f32) -> f32 {
        width.clamp(
            self.default * MIN_SCALE,
            (self.default * MAX_SCALE).min(self.available),
        )
    }

    pub(super) fn size(self, width: Option<f32>) -> Size<Pixels> {
        let width = self.clamp(width.unwrap_or(self.default));
        size(px(width), px(width / self.aspect))
    }
}

fn handle_center(bounds: Bounds<Pixels>) -> Point<Pixels> {
    let inset = px(HANDLE_SIZE * 0.5 + 2.);
    point(
        (bounds.right() - inset).max(bounds.center().x),
        (bounds.bottom() - inset).max(bounds.center().y),
    )
}

pub(super) fn paint_handle(bounds: Bounds<Pixels>, window: &mut Window) {
    let side = px(HANDLE_SIZE);
    window.paint_quad(gpui::quad(
        Bounds::centered_at(handle_center(bounds), size(side, side)),
        side / 2.,
        rgb(0xffffff),
        px(2.),
        rgb(MARKDOWN_MARKER_COLOR),
        gpui::BorderStyle::Solid,
    ));
}

impl Hitbox {
    pub(crate) fn on_handle(&self, position: Point<Pixels>) -> bool {
        let side = px(HIT_SIZE);
        self.sizing.is_some()
            && bounds_contains_point(
                Bounds::centered_at(handle_center(self.bounds), size(side, side)),
                position,
            )
    }
}

pub(crate) struct Resize {
    range: TextRange,
    sizing: Sizing,
    origin: Point<Pixels>,
    original: f32,
    width: f32,
    revision: u64,
}

impl Resize {
    pub(super) fn width_for(&self, range: TextRange) -> Option<f32> {
        (self.range == range).then_some(self.width)
    }

    fn width_at(&self, position: Point<Pixels>) -> f32 {
        if !drag_distance_exceeds_threshold(self.origin, position) {
            return self.original;
        }
        let delta = position - self.origin;
        let dx = f32::from(delta.x);
        let dy = f32::from(delta.y) * self.sizing.aspect;
        // Use the larger change along the aspect ratio. Opposing axes cancel smoothly.
        let change = dx.max(dy).max(0.) + dx.min(dy).min(0.);
        self.sizing.clamp((self.original + change).round())
    }
}

impl Hanji {
    pub(crate) fn begin_image_resize(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(hit) = self.last_images.iter().find(|hit| hit.on_handle(position)) else {
            return false;
        };
        let Some(sizing) = hit.sizing else {
            return false;
        };
        let original = f32::from(hit.bounds.size.width);
        self.image_resize = Some(Resize {
            range: hit.range,
            sizing,
            origin: position,
            original,
            width: original,
            revision: self.session.revision(),
        });
        self.selection_drag_origin = None;
        self.selection_drag_cell_origin = None;
        self.is_selecting = false;
        cx.notify();
        true
    }

    pub(crate) fn drag_image(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(resize) = self.image_resize.as_mut() {
            let width = resize.width_at(position);
            if width != resize.width {
                resize.width = width;
                cx.notify();
            }
        }
    }

    pub(crate) fn finish_image_resize(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(resize) = self.image_resize.take() else {
            return;
        };
        cx.notify();
        let width = resize.width_at(event.position);
        if self.session.revision() != resize.revision || (width - resize.original).abs() < 0.5 {
            return;
        }
        let Some((suffix, value)) = self
            .session
            .editor()
            .projection_index()
            .line_at_offset(resize.range.start)
            .and_then(|line| line.inlines.iter().find(|i| i.source_range == resize.range))
            .and_then(|inline| inline.image_width_edit(width.round() as u32))
        else {
            return;
        };
        let end = resize.range.end - suffix.len() + value.len();
        self.session.end_undo_group();
        self.apply_text_input(
            TextInput::literal(value)
                .replacing(suffix)
                .selecting_after(TextSelection::caret(end)),
            "Could not resize image.",
            window,
            cx,
        );
        self.session.end_undo_group();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landscape_drag_tracks_both_axes_without_jumping_at_the_diagonal() {
        let resize = Resize {
            range: TextRange::new(0, 10),
            sizing: Sizing::new(400., 200., 800.),
            origin: point(px(0.), px(0.)),
            original: 400.,
            width: 400.,
            revision: 0,
        };
        assert_eq!(resize.width_at(point(px(60.), px(30.))), 460.);
        assert_eq!(resize.width_at(point(px(60.), px(59.))), 518.);
        assert_eq!(resize.width_at(point(px(60.), px(60.))), 520.);
        assert_eq!(resize.width_at(point(px(-60.), px(-60.))), 280.);
    }

    #[test]
    fn preserve_aspect_at_both_scale_limits_and_fit_the_editor() {
        let landscape = Sizing::new(1200., 600., 900.);
        assert_eq!(landscape.size(None), size(px(640.), px(320.)));
        assert_eq!(landscape.size(Some(5.)), size(px(160.), px(80.)));
        assert_eq!(landscape.size(Some(5000.)), size(px(900.), px(450.)));
        let portrait = Sizing::new(100., 200., 900.);
        assert_eq!(portrait.size(None), size(px(100.), px(200.)));
        assert_eq!(portrait.size(Some(5.)), size(px(25.), px(50.)));
        assert_eq!(portrait.size(Some(5000.)), size(px(200.), px(400.)));
    }
}
