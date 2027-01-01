//! The adjustment panel on the right.

use std::ops::RangeInclusive;

use eframe::egui::{
    pos2, vec2, CollapsingHeader, Color32, Label, Pos2, Rect, RichText, Sense, Slider, Stroke, StrokeKind, Ui,
};
use lutcore::curves::{neutral_points, Curve, Points};
use lutcore::grade::{pure_hue, Params};
use lutcore::interp::to_u8;

const CHANNELS: [(&str, Color32); 4] = [
    ("Master", Color32::from_gray(210)),
    ("Red", Color32::from_rgb(240, 90, 90)),
    ("Green", Color32::from_rgb(90, 210, 100)),
    ("Blue", Color32::from_rgb(100, 150, 255)),
];
const HUES: [&str; 6] = ["Reds", "Yellows", "Greens", "Cyans", "Blues", "Magentas"];

/// Which tab is open and which curve point is being dragged.
#[derive(Default)]
pub struct PanelState {
    curve: usize,
    dragged_point: Option<usize>,
    hue_sat_tab: bool,
}

pub fn show(ui: &mut Ui, p: &mut Params, state: &mut PanelState) {
    ui.spacing_mut().slider_width = 130.0;
    ui.weak("Double-click a name to reset it.");
    ui.add_space(4.0);

    section(ui, "Light", |ui| {
        slider(ui, "Exposure", &mut p.exposure, -5.0..=5.0, 0.0, 2);
        percent(ui, "Contrast", &mut p.contrast);
        percent(ui, "Highlights", &mut p.highlights);
        percent(ui, "Shadows", &mut p.shadows);
        percent(ui, "Whites", &mut p.whites);
        percent(ui, "Blacks", &mut p.blacks);
    });
    section(ui, "Colour", |ui| {
        percent(ui, "Temperature", &mut p.temperature);
        percent(ui, "Tint", &mut p.tint);
        percent(ui, "Saturation", &mut p.saturation);
        percent(ui, "Vibrance", &mut p.vibrance);
    });
    section(ui, "Lift / Gamma / Gain", |ui| {
        for (title, values, range, default) in [
            ("Lift", &mut p.lift, -0.25..=0.25, 0.0),
            ("Gamma", &mut p.gamma, 0.5..=2.0, 1.0),
            ("Gain", &mut p.gain, 0.5..=2.0, 1.0),
        ] {
            ui.strong(title);
            ui.push_id(title, |ui| {
                for ((name, _), v) in CHANNELS.iter().zip(values.iter_mut()) {
                    slider(ui, name, v, range.clone(), default, 3);
                }
            });
        }
    });
    section(ui, "RGB Curves", |ui| curves(ui, &mut p.curves, state));
    section(ui, "Hue vs Hue / Hue vs Sat", |ui| {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut state.hue_sat_tab, false, "Hue vs Hue");
            ui.selectable_value(&mut state.hue_sat_tab, true, "Hue vs Sat");
        });
        for (i, name) in HUES.iter().enumerate() {
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                let [r, g, b] = pure_hue(i as f32 * 60.0).map(to_u8);
                ui.painter().circle_filled(dot.center(), 5.0, Color32::from_rgb(r, g, b));
                if state.hue_sat_tab {
                    percent(ui, name, &mut p.hue_sat[i]);
                } else {
                    slider(ui, name, &mut p.hue_shift[i], -30.0..=30.0, 0.0, 1);
                }
            });
        }
    });
}

fn section(ui: &mut Ui, title: &'static str, body: impl FnOnce(&mut Ui)) {
    CollapsingHeader::new(title).default_open(true).show(ui, body);
}

fn percent(ui: &mut Ui, name: &str, value: &mut f32) {
    slider(ui, name, value, -100.0..=100.0, 0.0, 0);
}

fn slider(ui: &mut Ui, name: &str, value: &mut f32, range: RangeInclusive<f32>, default: f32, decimals: usize) {
    ui.horizontal(|ui| {
        ui.add(Slider::new(value, range).fixed_decimals(decimals));
        let text = RichText::new(name);
        let text = if *value == default { text } else { text.strong() };
        if ui.add(Label::new(text).sense(Sense::click())).double_clicked() {
            *value = default;
        }
    });
}

fn curves(ui: &mut Ui, all: &mut [Points; 4], state: &mut PanelState) {
    ui.horizontal(|ui| {
        for (i, (name, _)) in CHANNELS.iter().enumerate() {
            if ui.selectable_label(state.curve == i, *name).clicked() {
                state.curve = i;
                state.dragged_point = None;
            }
        }
    });
    let points = &mut all[state.curve];
    let side = ui.available_width().clamp(120.0, 260.0);
    let (rect, response) = ui.allocate_exact_size(vec2(side, side), Sense::click_and_drag());
    let plot = rect.shrink(6.0);
    let to_screen = |(x, y): (f32, f32)| pos2(plot.left() + x * plot.width(), plot.bottom() - y * plot.height());
    let from_screen = |p: Pos2| {
        (
            ((p.x - plot.left()) / plot.width()).clamp(0.0, 1.0),
            ((plot.bottom() - p.y) / plot.height()).clamp(0.0, 1.0),
        )
    };
    let nearest = |points: &Points, at: Pos2| {
        (0..points.len())
            .map(|i| (i, to_screen(points[i]).distance(at)))
            .filter(|(_, d)| *d < 12.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    };
    // Adds a point where there is room for one and returns its index.
    let insert = |points: &mut Points, at: Pos2| -> Option<usize> {
        let q = from_screen(at);
        let i = points.partition_point(|p| p.0 < q.0);
        let fits = i > 0 && i < points.len() && q.0 - points[i - 1].0 > 0.02 && points[i].0 - q.0 > 0.02;
        fits.then(|| {
            points.insert(i, q);
            i
        })
    };

    if response.drag_started() {
        if let Some(at) = ui.ctx().input(|i| i.pointer.press_origin()) {
            state.dragged_point = nearest(points, at).or_else(|| insert(points, at));
        }
    }
    if let (true, Some(i), Some(at)) = (response.dragged(), state.dragged_point, response.interact_pointer_pos()) {
        if i < points.len() {
            let (x, y) = from_screen(at);
            points[i].1 = y;
            // The end points only move up and down.
            if i > 0 && i + 1 < points.len() {
                points[i].0 = x.clamp(points[i - 1].0 + 0.02, points[i + 1].0 - 0.02);
            }
        }
    }
    if response.drag_stopped() {
        state.dragged_point = None;
    }
    if let Some(at) = response.interact_pointer_pos() {
        let hit = nearest(points, at);
        if response.double_clicked() {
            match hit {
                Some(i) if i > 0 && i + 1 < points.len() => {
                    points.remove(i);
                }
                Some(i) => points[i].1 = points[i].0,
                None => {}
            }
        } else if response.clicked() && hit.is_none() {
            insert(points, at);
        }
    }

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, Color32::from_gray(20));
    painter.rect_stroke(plot, 0.0, Stroke::new(1.0_f32, Color32::from_gray(60)), StrokeKind::Inside);
    for i in 1..4 {
        let t = i as f32 / 4.0;
        let grid = Stroke::new(1.0_f32, Color32::from_gray(42));
        painter.line_segment([to_screen((t, 0.0)), to_screen((t, 1.0))], grid);
        painter.line_segment([to_screen((0.0, t)), to_screen((1.0, t))], grid);
    }
    painter.line_segment([to_screen((0.0, 0.0)), to_screen((1.0, 1.0))], Stroke::new(1.0_f32, Color32::from_gray(60)));
    let curve = Curve::new(points);
    let line: Vec<Pos2> = (0..=96)
        .map(|i| {
            let x = i as f32 / 96.0;
            to_screen((x, curve.eval(x).clamp(0.0, 1.0)))
        })
        .collect();
    let colour = CHANNELS[state.curve].1;
    painter.line(line, Stroke::new(2.0_f32, colour));
    for q in points.iter() {
        let dot = Rect::from_center_size(to_screen(*q), vec2(8.0, 8.0));
        painter.rect_filled(dot, 4.0, colour);
        painter.rect_stroke(dot, 4.0, Stroke::new(1.0_f32, Color32::BLACK), StrokeKind::Inside);
    }

    ui.horizontal(|ui| {
        if ui.button("Reset this curve").clicked() {
            *points = neutral_points();
            state.dragged_point = None;
        }
    });
    ui.weak("Click to add a point, double-click to remove it.");
}
