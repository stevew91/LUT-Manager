//! The before/after colour swatches.

use eframe::egui::color_picker::{color_picker_color32, Alpha};
use eframe::egui::{vec2, Color32, CursorIcon, DragValue, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui, Window};
use lutcore::swatch::{self, from_hex, to_hex};

type Colours = [[u8; 3]; swatch::COUNT];

#[derive(Default)]
pub struct Editor {
    /// Swatch being edited and the text in its hex box.
    open: Option<(usize, String)>,
}

pub fn show(ui: &mut Ui, before: &mut Colours, after: &Colours, editor: &mut Editor) {
    ui.horizontal(|ui| {
        ui.strong("Colour spectrum");
        ui.weak("Top: before. Bottom: after. Click a colour to change it.");
        if ui.button("Reset swatches").clicked() {
            *before = swatch::defaults();
            editor.open = None;
        }
    });
    ui.columns(swatch::COUNT, |columns| {
        for (i, ui) in columns.iter_mut().enumerate() {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(to_hex(before[i])).monospace().small());
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
            let (top, bottom) = rect.split_top_bottom_at_fraction(0.5);
            ui.painter().rect_filled(top, 0.0, rgb(before[i]));
            ui.painter().rect_filled(bottom, 0.0, rgb(after[i]));
            let selected = editor.open.as_ref().is_some_and(|(n, _)| *n == i);
            if selected || response.hovered() {
                ui.painter().rect_stroke(rect, 0.0, Stroke::new(2.0_f32, Color32::WHITE), StrokeKind::Inside);
            }
            if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                editor.open = Some((i, to_hex(before[i])));
            }
            ui.label(RichText::new(to_hex(after[i])).monospace().small());
        }
    });

    let Some((i, hex)) = &mut editor.open else { return };
    let mut open = true;
    Window::new("Swatch colour").open(&mut open).collapsible(false).resizable(false).show(ui.ctx(), |ui| {
        let c = &mut before[*i];
        let mut colour = rgb(*c);
        if color_picker_color32(ui, &mut colour, Alpha::Opaque) {
            *c = [colour.r(), colour.g(), colour.b()];
            *hex = to_hex(*c);
        }
        ui.horizontal(|ui| {
            for (k, name) in ["R ", "G ", "B "].into_iter().enumerate() {
                if ui.add(DragValue::new(&mut c[k]).prefix(name)).changed() {
                    *hex = to_hex(*c);
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Hex");
            let response = ui.add(TextEdit::singleline(hex).desired_width(80.0));
            if response.changed() {
                if let Some(v) = from_hex(hex) {
                    *c = v;
                }
            }
            if response.lost_focus() {
                *hex = to_hex(*c);
            }
        });
    });
    if !open {
        editor.open = None;
    }
}

fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}
