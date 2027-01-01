//! The photo view: before/after split, zoom and pan.

use eframe::egui::{
    pos2, vec2, Align2, Color32, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, TextureId, Ui,
};

const UV: Rect = Rect { min: Pos2 { x: 0.0, y: 0.0 }, max: Pos2 { x: 1.0, y: 1.0 } };
const GRAB: f32 = 12.0;

pub struct View {
    pub fit: bool,
    /// Screen pixels per preview pixel.
    pub zoom: f32,
    /// Preview pixel shown in the middle of the canvas.
    centre: Pos2,
    /// Position of the split across the visible picture (0-1).
    pub split: f32,
    dragging_split: bool,
}

impl Default for View {
    fn default() -> Self {
        Self { fit: true, zoom: 1.0, centre: pos2(0.0, 0.0), split: 0.5, dragging_split: false }
    }
}

impl View {
    pub fn set_zoom(&mut self, zoom: f32) {
        self.fit = false;
        self.zoom = zoom.clamp(0.1, 8.0);
    }

    pub fn show(&mut self, ui: &mut Ui, size: [usize; 2], before: TextureId, after: Option<TextureId>) {
        let (canvas, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let ppp = ui.pixels_per_point();
        let (w, h) = (size[0] as f32, size[1] as f32);

        if self.fit {
            self.zoom = (canvas.width() * ppp / w).min(canvas.height() * ppp / h).clamp(0.01, 8.0);
            self.centre = pos2(w / 2.0, h / 2.0);
        }

        // Wheel or pinch zoom keeps the point under the cursor still.
        if let Some(cursor) = response.hover_pos() {
            let factor = ui.ctx().input(|i| (i.smooth_scroll_delta().y * 0.004).exp() * i.zoom_delta());
            if (factor - 1.0).abs() > 1e-4 {
                let offset = cursor - canvas.center();
                let anchor = self.centre + offset * (ppp / self.zoom);
                self.set_zoom(self.zoom * factor);
                self.centre = anchor - offset * (ppp / self.zoom);
            }
        }

        let image_rect = |v: &Self| {
            let k = v.zoom / ppp;
            Rect::from_min_size(
                canvas.center() - vec2(v.centre.x * k, v.centre.y * k),
                vec2(w * k, h * k),
            )
        };
        let visible = image_rect(self).intersect(canvas);
        let mut bar = visible.left() + self.split * visible.width();
        let near_bar = |p: Pos2, bar: f32| (p.x - bar).abs() <= GRAB;

        if response.drag_started() {
            let origin = ui.ctx().input(|i| i.pointer.press_origin());
            self.dragging_split = origin.is_some_and(|p| near_bar(p, bar));
        }
        if response.dragged() {
            if self.dragging_split {
                if let Some(p) = response.interact_pointer_pos() {
                    if visible.width() > 1.0 {
                        self.split = ((p.x - visible.left()) / visible.width()).clamp(0.0, 1.0);
                    }
                }
            } else if response.drag_delta().length_sq() > 0.0 {
                self.fit = false;
                self.centre -= response.drag_delta() * (ppp / self.zoom);
            }
        } else {
            self.dragging_split = false;
        }
        if response.double_clicked() && response.interact_pointer_pos().is_some_and(|p| near_bar(p, bar)) {
            self.split = 0.5;
        }
        self.centre = pos2(self.centre.x.clamp(0.0, w), self.centre.y.clamp(0.0, h));

        let image = image_rect(self);
        let visible = image.intersect(canvas);
        bar = visible.left() + self.split * visible.width();
        let left = Rect::from_min_max(canvas.min, pos2(bar, canvas.bottom())).intersect(canvas);
        let right = Rect::from_min_max(pos2(bar, canvas.top()), canvas.max).intersect(canvas);

        let painter = ui.painter_at(canvas);
        painter.rect_filled(canvas, 0.0, Color32::from_gray(24));
        painter.with_clip_rect(left).image(before, image, UV, Color32::WHITE);
        painter.with_clip_rect(right).image(after.unwrap_or(before), image, UV, Color32::WHITE);

        let tag = |at: Pos2, anchor: Align2, text: &str| {
            let font = FontId::proportional(12.0);
            painter.text(at + vec2(1.0, 1.0), anchor, text, font.clone(), Color32::BLACK);
            painter.text(at, anchor, text, font, Color32::WHITE);
        };
        if bar - visible.left() > 70.0 {
            tag(visible.min + vec2(10.0, 8.0), Align2::LEFT_TOP, "BEFORE");
        }
        if visible.right() - bar > 70.0 {
            tag(pos2(visible.right() - 10.0, visible.top() + 8.0), Align2::RIGHT_TOP, "AFTER");
        }

        painter.vline(bar, visible.top()..=visible.bottom(), Stroke::new(3.0_f32, Color32::from_black_alpha(110)));
        painter.vline(bar, visible.top()..=visible.bottom(), Stroke::new(1.5_f32, Color32::WHITE));
        let knob = pos2(bar, visible.center().y);
        painter.circle_filled(knob, 11.0, Color32::from_black_alpha(150));
        painter.circle_stroke(knob, 11.0, Stroke::new(1.5_f32, Color32::WHITE));
        for s in [-1.0, 1.0] {
            let tip = knob + vec2(6.5 * s, 0.0);
            painter.line_segment([tip, tip + vec2(-3.5 * s, -3.5)], Stroke::new(1.5_f32, Color32::WHITE));
            painter.line_segment([tip, tip + vec2(-3.5 * s, 3.5)], Stroke::new(1.5_f32, Color32::WHITE));
        }

        if let Some(p) = response.hover_pos() {
            if self.dragging_split || near_bar(p, bar) {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            } else if response.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
        }
    }
}
