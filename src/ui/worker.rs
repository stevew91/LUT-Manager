//! Background threads: a render worker that always skips to the newest job,
//! and one-off tasks that report back through a channel.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};

use eframe::egui::{ColorImage, Context};
use lutcore::cube::Lut;
use lutcore::grade::Params;
use lutcore::interp::{apply_to_rgb8, to_u8, Interp};
use lutcore::loader::{load_photo, Photo};
use lutcore::photo_match::MatchResult;
use lutcore::session::Session;
use lutcore::{bake, swatch};

/// Everything the picture on screen depends on.
#[derive(Clone)]
pub struct Job {
    pub photo: Option<Arc<Photo>>,
    pub lut: Option<Arc<Lut>>,
    pub params: Params,
    pub size: usize,
    pub interp: Interp,
    pub swatches: [[u8; 3]; swatch::COUNT],
}

impl Job {
    pub fn same_as(&self, o: &Self) -> bool {
        fn same<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
            match (a, b) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        }
        same(&self.photo, &o.photo)
            && same(&self.lut, &o.lut)
            && self.params == o.params
            && (self.size, self.interp, self.swatches) == (o.size, o.interp, o.swatches)
    }
}

pub struct Rendered {
    pub photo: Option<Arc<Photo>>,
    pub after: Option<ColorImage>,
    pub swatches: [[u8; 3]; swatch::COUNT],
}

type Slot = Arc<(Mutex<Option<Job>>, Condvar)>;

pub struct RenderWorker {
    slot: Slot,
    pub results: Receiver<Rendered>,
}

impl RenderWorker {
    pub fn new(ctx: Context) -> Self {
        let slot: Slot = Arc::default();
        let (tx, results) = std::sync::mpsc::channel();
        let shared = slot.clone();
        std::thread::spawn(move || {
            loop {
                let job = {
                    let mut pending = shared.0.lock().unwrap();
                    loop {
                        match pending.take() {
                            Some(job) => break job,
                            None => pending = shared.1.wait(pending).unwrap(),
                        }
                    }
                };
                let lut = bake::finished(job.lut.as_deref(), &job.params, job.size, job.interp);
                let after = job.photo.as_ref().map(|p| {
                    let rgb = apply_to_rgb8(&lut, job.interp, &p.image.px);
                    ColorImage::from_rgb([p.image.width, p.image.height], &rgb)
                });
                let swatches = job.swatches.map(|c| swatch::evaluate(&lut, job.interp, c));
                if tx.send(Rendered { photo: job.photo, after, swatches }).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Self { slot, results }
    }

    /// Replaces any job that has not started yet.
    pub fn submit(&self, job: Job) {
        *self.slot.0.lock().unwrap() = Some(job);
        self.slot.1.notify_one();
    }
}

/// A loaded photo together with its ready-to-show "Before" picture.
pub struct LoadedPhoto {
    pub photo: Arc<Photo>,
    pub before: ColorImage,
}

pub fn load(path: PathBuf) -> Result<LoadedPhoto, String> {
    let photo = Arc::new(load_photo(&path)?);
    let rgb: Vec<u8> = photo.image.px.iter().flat_map(|v| v.map(to_u8)).collect();
    let before = ColorImage::from_rgb([photo.image.width, photo.image.height], &rgb);
    Ok(LoadedPhoto { photo, before })
}

/// Results of one-off tasks.
pub enum Done {
    Photo(LoadedPhoto),
    /// The photo inside a session may be missing without spoiling the rest.
    Session(Box<Session>, Option<Result<LoadedPhoto, String>>),
    Match(Box<MatchResult>, LoadedPhoto),
    Saved(String),
    Failed(String),
}

/// Runs `task` on its own thread and wakes the window when it is finished.
pub fn spawn(ctx: &Context, tx: &Sender<Done>, task: impl FnOnce() -> Result<Done, String> + Send + 'static) {
    let (ctx, tx) = (ctx.clone(), tx.clone());
    std::thread::spawn(move || {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(task))
            .unwrap_or_else(|_| Err("Something unexpected went wrong with this file.".into()))
            .unwrap_or_else(Done::Failed);
        let _ = tx.send(done);
        ctx.request_repaint();
    });
}
