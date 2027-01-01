//! The application window.

mod canvas;
mod params;
mod spectrum;
mod worker;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

use eframe::egui::{
    self, Align, Align2, Button, CentralPanel, Color32, ComboBox, Context, FontId, Layout, Panel, ScrollArea,
    TextureHandle, TextureOptions, Ui, Window,
};
use lutcore::cube::Lut;
use lutcore::grade::Params;
use lutcore::interp::Interp;
use lutcore::loader::{self, extension, file_name, Photo, RAW_EXTENSIONS};
use lutcore::photo_match::create_lut;
use lutcore::session::{Session, EXTENSION};
use lutcore::{bake, swatch};
use rfd::FileDialog;

use worker::{Done, Job, LoadedPhoto, RenderWorker};

struct OpenLut {
    name: String,
    lut: Arc<Lut>,
}

struct OpenPhoto {
    photo: Arc<Photo>,
    before: TextureHandle,
    /// Missing until the first render of this photo arrives.
    after: Option<TextureHandle>,
}

#[derive(Default)]
struct MatchWindow {
    open: bool,
    ungraded: Option<PathBuf>,
    graded: Option<PathBuf>,
    /// Build the LUT that removes the grade instead of applying it.
    reverse: bool,
}

pub struct App {
    render: RenderWorker,
    done_tx: Sender<Done>,
    done_rx: Receiver<Done>,
    last_job: Option<Job>,

    photo: Option<OpenPhoto>,
    lut: Option<OpenLut>,
    params: Params,
    size: usize,
    interp: Interp,
    swatches: [[u8; 3]; swatch::COUNT],
    swatches_after: [[u8; 3]; swatch::COUNT],

    view: canvas::View,
    panel: params::PanelState,
    editor: spectrum::Editor,
    matcher: MatchWindow,
    /// What the background task is doing. File buttons are off meanwhile.
    busy: Option<&'static str>,
    status: String,
    message: Option<String>,
}

impl App {
    pub fn new(ctx: &Context) -> Self {
        ctx.set_theme(egui::Theme::Dark);
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        Self {
            render: RenderWorker::new(ctx.clone()),
            done_tx,
            done_rx,
            last_job: None,
            photo: None,
            lut: None,
            params: Params::default(),
            size: 33,
            interp: Interp::default(),
            swatches: swatch::defaults(),
            swatches_after: swatch::defaults(),
            view: canvas::View::default(),
            panel: params::PanelState::default(),
            editor: spectrum::Editor::default(),
            matcher: MatchWindow::default(),
            busy: None,
            status: "Open a photo to begin.".into(),
            message: None,
        }
    }

    // ---- Background work ------------------------------------------------

    fn start(
        &mut self,
        ctx: &Context,
        what: &'static str,
        task: impl FnOnce() -> Result<Done, String> + Send + 'static,
    ) {
        self.busy = Some(what);
        worker::spawn(ctx, &self.done_tx, task);
    }

    fn receive(&mut self, ctx: &Context) {
        while let Ok(r) = self.render.results.try_recv() {
            self.swatches_after = r.swatches;
            let (Some(open), Some(image), Some(photo)) = (&mut self.photo, r.after, r.photo) else { continue };
            if !Arc::ptr_eq(&open.photo, &photo) {
                continue; // belongs to a photo that has since been replaced
            }
            match &mut open.after {
                Some(t) => t.set(image, TextureOptions::LINEAR),
                None => open.after = Some(ctx.load_texture("after", image, TextureOptions::LINEAR)),
            }
        }
        while let Ok(done) = self.done_rx.try_recv() {
            self.busy = None;
            match done {
                Done::Photo(p) => {
                    self.status = format!("Opened {}", file_name(&p.photo.path));
                    self.set_photo(ctx, p);
                }
                Done::Session(s, photo) => self.apply_session(ctx, *s, photo),
                Done::Match(m, photo) => {
                    self.set_photo(ctx, photo);
                    self.params = Params::default();
                    self.lut = Some(OpenLut { name: m.lut.title.clone(), lut: Arc::new(m.lut) });
                    self.matcher.open = false;
                    self.status = format!(
                        "LUT created. Average difference left: {:.1} of 255 levels. Use Export LUT to save it.",
                        m.mean_error
                    );
                    if !m.warnings.is_empty() {
                        self.message = Some(m.warnings.join("\n\n"));
                    }
                }
                Done::Saved(text) => self.status = text,
                Done::Failed(text) => self.message = Some(text),
            }
        }
    }

    fn set_photo(&mut self, ctx: &Context, p: LoadedPhoto) {
        let before = ctx.load_texture("before", p.before, TextureOptions::LINEAR);
        self.photo = Some(OpenPhoto { photo: p.photo, before, after: None });
        self.view.fit = true;
    }

    fn apply_session(&mut self, ctx: &Context, s: Session, photo: Option<Result<LoadedPhoto, String>>) {
        self.params = s.params;
        self.size = s.size;
        self.interp = s.interp;
        self.swatches = s.swatches;
        self.editor = spectrum::Editor::default();
        self.panel = params::PanelState::default();
        self.lut = s.lut.map(|(name, lut)| OpenLut { name, lut: Arc::new(lut) });
        self.photo = None;
        self.status = "Session opened.".into();
        match photo {
            Some(Ok(p)) => self.set_photo(ctx, p),
            Some(Err(e)) => {
                self.message =
                    Some(format!("The session's settings were restored, but its photo could not be loaded.\n\n{e}"));
            }
            None => {}
        }
        self.view.split = s.split;
    }

    /// Sends the current state to the render worker if anything changed.
    fn request_render(&mut self) {
        let job = Job {
            photo: self.photo.as_ref().map(|p| p.photo.clone()),
            lut: self.lut.as_ref().map(|l| l.lut.clone()),
            params: self.params.clone(),
            size: self.size,
            interp: self.interp,
            swatches: self.swatches,
        };
        if !self.last_job.as_ref().is_some_and(|last| last.same_as(&job)) {
            self.render.submit(job.clone());
            self.last_job = Some(job);
        }
    }

    // ---- Commands -------------------------------------------------------

    fn open_photo(&mut self, ctx: &Context) {
        if let Some(path) = pick_photo("Open photo") {
            self.start(ctx, "Opening photo...", move || Ok(Done::Photo(worker::load(path)?)));
        }
    }

    fn open_lut(&mut self) {
        let Some(path) = FileDialog::new().set_title("Open LUT").add_filter("3D LUT", &["cube"]).pick_file() else {
            return;
        };
        let name = file_name(&path);
        match Lut::load(&path) {
            Ok(lut) => {
                self.status = format!("Opened {name}");
                self.lut = Some(OpenLut { name, lut: Arc::new(lut) });
            }
            Err(e) => self.message = Some(format!("Could not open {name}. {e}")),
        }
    }

    fn finished_lut(&self) -> Lut {
        bake::finished(self.lut.as_ref().map(|l| &*l.lut), &self.params, self.size, self.interp)
    }

    fn export_lut(&mut self) {
        let Some(path) = FileDialog::new()
            .set_title("Export LUT")
            .add_filter("3D LUT", &["cube"])
            .set_file_name("My LUT.cube")
            .save_file()
        else {
            return;
        };
        let path = match save_target(path, &["cube"]) {
            Ok(path) => path,
            Err(e) => {
                self.message = Some(e);
                return;
            }
        };
        let mut lut = self.finished_lut();
        lut.title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match lut.save(&path) {
            Ok(()) => self.status = format!("Saved {}", path.display()),
            Err(e) => self.message = Some(e),
        }
    }

    fn export_photo(&mut self, ctx: &Context) {
        let Some(photo) = self.photo.as_ref().map(|p| p.photo.path.clone()) else { return };
        let stem = photo.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(out) = FileDialog::new()
            .set_title("Export graded photo")
            .add_filter("JPG", &["jpg", "jpeg"])
            .add_filter("PNG (16-bit)", &["png"])
            .set_file_name(format!("{stem} graded.jpg"))
            .save_file()
        else {
            return;
        };
        let out = match save_target(out, &["jpg", "jpeg", "png"]) {
            Ok(out) => out,
            Err(e) => {
                self.message = Some(e);
                return;
            }
        };
        if same_file(&out, &photo) {
            self.message = Some("Choose a different name, so the original photo is not overwritten.".into());
            return;
        }
        let (lut, interp) = (self.finished_lut(), self.interp);
        self.start(ctx, "Exporting full-resolution photo...", move || {
            loader::export_photo(&photo, &lut, interp, &out)?;
            Ok(Done::Saved(format!("Saved {}", out.display())))
        });
    }

    fn save_session(&mut self) {
        let Some(path) = FileDialog::new()
            .set_title("Save session")
            .add_filter("LUT Manager session", &[EXTENSION])
            .set_file_name(format!("My session.{EXTENSION}"))
            .save_file()
        else {
            return;
        };
        let path = match save_target(path, &[EXTENSION]) {
            Ok(path) => path,
            Err(e) => {
                self.message = Some(e);
                return;
            }
        };
        let session = Session {
            photo: self.photo.as_ref().map(|p| p.photo.path.clone()),
            lut: self.lut.as_ref().map(|l| (l.name.clone(), (*l.lut).clone())),
            params: self.params.clone(),
            swatches: self.swatches,
            size: self.size,
            interp: self.interp,
            split: self.view.split,
        };
        match session.save(&path) {
            Ok(()) => self.status = format!("Saved {}", path.display()),
            Err(e) => self.message = Some(e),
        }
    }

    fn open_session(&mut self, ctx: &Context) {
        let Some(path) =
            FileDialog::new().set_title("Open session").add_filter("LUT Manager session", &[EXTENSION]).pick_file()
        else {
            return;
        };
        self.start(ctx, "Opening session...", move || {
            let session = Session::load(&path)?;
            let photo = session.photo.clone().map(worker::load);
            Ok(Done::Session(Box::new(session), photo))
        });
    }

    fn run_match(&mut self, ctx: &Context) {
        let (Some(ungraded), Some(graded)) = (self.matcher.ungraded.clone(), self.matcher.graded.clone()) else {
            return;
        };
        let reverse = self.matcher.reverse;
        let (from, to) = if reverse { (graded, ungraded) } else { (ungraded, graded) };
        self.start(ctx, "Comparing photos...", move || {
            let (from, to) = (worker::load(from)?, loader::load_photo(&to)?);
            let mut result = create_lut(&from.photo.image, &to.image)?;
            let graded = if reverse { file_name(&from.photo.path) } else { file_name(&to.path) };
            result.lut.title = format!("{} {graded}", if reverse { "Undo grade of" } else { "Match to" });
            Ok(Done::Match(Box::new(result), from))
        });
    }

    // ---- Layout ---------------------------------------------------------

    fn toolbar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let idle = self.busy.is_none();
        let button = |ui: &mut Ui, enabled: bool, text: &'static str, tip: &'static str| {
            ui.add_enabled(enabled, Button::new(text)).on_hover_text(tip).clicked()
        };
        ui.horizontal_wrapped(|ui| {
            if button(ui, idle, "Open Photo", "JPG, PNG or camera RAW") {
                self.open_photo(&ctx);
            }
            if button(ui, idle, "Open LUT", "Preview and edit an existing .cube file") {
                self.open_lut();
            }
            if button(ui, idle && self.lut.is_some(), "Clear LUT", "Remove the opened LUT and keep your adjustments") {
                self.lut = None;
            }
            if button(ui, idle, "Match Photos", "Create a LUT from an ungraded and a graded version of one photo") {
                self.matcher.open = true;
            }
            ui.separator();
            if button(ui, idle, "Export LUT", "Save the opened LUT and your adjustments as one .cube file") {
                self.export_lut();
            }
            ComboBox::from_id_salt("size").width(86.0).selected_text(size_name(self.size)).show_ui(ui, |ui| {
                for n in [17, 33, 65] {
                    ui.selectable_value(&mut self.size, n, size_name(n));
                }
            });
            ComboBox::from_id_salt("interp").width(96.0).selected_text(interp_name(self.interp)).show_ui(ui, |ui| {
                for i in [Interp::Tetrahedral, Interp::Trilinear] {
                    ui.selectable_value(&mut self.interp, i, interp_name(i));
                }
            });
            if button(ui, idle && self.photo.is_some(), "Export Photo", "Save the graded photo at full resolution") {
                self.export_photo(&ctx);
            }
            ui.separator();
            if button(ui, idle, "Open Session", "Restore a saved session") {
                self.open_session(&ctx);
            }
            if button(ui, idle, "Save Session", "Save the photo location, LUT, adjustments and swatches") {
                self.save_session();
            }
            ui.separator();
            if button(ui, self.params != Params::default(), "Reset", "Reset all adjustments") {
                self.params = Params::default();
                self.panel = params::PanelState::default();
            }
        });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if let Some(what) = self.busy {
                ui.spinner();
                ui.label(what);
            } else {
                ui.label(self.status.clone());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.photo.is_some() {
                    if ui.button("+").clicked() {
                        self.view.set_zoom(self.view.zoom * 1.25);
                    }
                    ui.label(format!("{:.0}%", self.view.zoom * 100.0));
                    if ui.button("-").clicked() {
                        self.view.set_zoom(self.view.zoom / 1.25);
                    }
                    if ui.button("100%").clicked() {
                        self.view.set_zoom(1.0);
                    }
                    if ui.button("Fit").clicked() {
                        self.view.fit = true;
                    }
                    ui.separator();
                }
                if let Some(l) = &self.lut {
                    ui.weak(format!("LUT: {} ({})", l.name, l.lut.size));
                }
                if let Some(p) = &self.photo {
                    let (w, h) = p.photo.full_size;
                    let raw = RAW_EXTENSIONS.contains(&extension(&p.photo.path).as_str());
                    ui.weak(format!("{} {w} x {h}{}", file_name(&p.photo.path), if raw { " RAW" } else { "" }));
                }
            });
        });
    }

    fn match_window(&mut self, ctx: &Context) {
        let mut open = self.matcher.open;
        let mut run = false;
        Window::new("Create a LUT from two photos").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
            ui.set_width(430.0);
            ui.label("Choose an ungraded and a graded version of the same photo, with the same crop and rotation.");
            ui.add_space(6.0);
            for (label, title, slot) in [
                ("Ungraded:", "Choose the ungraded photo", &mut self.matcher.ungraded),
                ("Graded:", "Choose the graded photo", &mut self.matcher.graded),
            ] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    ui.push_id(label, |ui| {
                        if ui.button("Choose...").clicked() {
                            if let Some(p) = pick_photo(title) {
                                *slot = Some(p);
                            }
                        }
                    });
                    match slot {
                        Some(p) => ui.strong(file_name(p)),
                        None => ui.weak("none"),
                    };
                });
            }
            ui.add_space(6.0);
            ui.selectable_value(&mut self.matcher.reverse, false, "Apply the grade (ungraded to graded)");
            ui.selectable_value(&mut self.matcher.reverse, true, "Remove the grade (graded to ungraded)");
            ui.add_space(6.0);
            ui.weak("The result opens as the current LUT on the starting photo. Your current adjustments are reset.");
            let ready = self.busy.is_none() && self.matcher.ungraded.is_some() && self.matcher.graded.is_some();
            run = ui.add_enabled(ready, Button::new("Create LUT")).clicked();
        });
        self.matcher.open = open;
        if run {
            self.run_match(ctx);
        }
    }

    fn message_window(&mut self, ctx: &Context) {
        let Some(text) = self.message.clone() else { return };
        let mut open = true;
        let mut ok = false;
        Window::new("Message")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(400.0);
                ui.label(text);
                ui.add_space(8.0);
                ok = ui.button("OK").clicked();
            });
        if !open || ok {
            self.message = None;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);

        Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(4.0);
            self.toolbar(ui);
            ui.add_space(4.0);
        });
        Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        Panel::bottom("spectrum").show(ui, |ui| {
            ui.add_space(4.0);
            spectrum::show(ui, &mut self.swatches, &self.swatches_after, &mut self.editor);
            ui.add_space(4.0);
        });
        Panel::right("adjustments").default_size(320.0).size_range(300.0..=460.0).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                params::show(ui, &mut self.params, &mut self.panel);
            });
        });
        CentralPanel::no_frame().show(ui, |ui| match &self.photo {
            Some(p) => {
                let size = [p.photo.image.width, p.photo.image.height];
                self.view.show(ui, size, p.before.id(), p.after.as_ref().map(|t| t.id()));
            }
            None => {
                ui.painter().text(
                    ui.max_rect().center(),
                    Align2::CENTER_CENTER,
                    "Open a photo, or use Match Photos to create a LUT from two versions of one.",
                    FontId::proportional(15.0),
                    Color32::from_gray(150),
                );
            }
        });

        if self.matcher.open {
            self.match_window(&ctx);
        }
        self.message_window(&ctx);
        self.request_render();
    }
}

fn pick_photo(title: &str) -> Option<PathBuf> {
    let mut all = vec!["jpg", "jpeg", "png"];
    all.extend(RAW_EXTENSIONS);
    FileDialog::new()
        .set_title(title)
        .add_filter("Photos", &all)
        .add_filter("Camera RAW", RAW_EXTENSIONS)
        .add_filter("JPG and PNG", &["jpg", "jpeg", "png"])
        .pick_file()
}

/// Adds the file type if the user left it off. The save dialog never saw that
/// final name, so an existing file is refused here instead of being replaced.
fn save_target(path: PathBuf, allowed: &[&str]) -> Result<PathBuf, String> {
    if allowed.contains(&extension(&path).as_str()) {
        return Ok(path);
    }
    let mut name = path.into_os_string();
    name.push(".");
    name.push(allowed[0]);
    let path = PathBuf::from(name);
    if path.exists() {
        return Err(format!("{} already exists. Choose another name, or pick the existing file to replace it.", file_name(&path)));
    }
    Ok(path)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn size_name(n: usize) -> String {
    format!("{n}x{n}x{n}")
}

fn interp_name(i: Interp) -> &'static str {
    match i {
        Interp::Tetrahedral => "Tetrahedral",
        Interp::Trilinear => "Trilinear",
    }
}
