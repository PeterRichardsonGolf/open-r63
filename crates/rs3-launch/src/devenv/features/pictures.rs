//! The feature log's pictures: `features/<id>.png` in the session, [`WIDTH`] pixels wide, one for
//! each feature seen for the first time. The game thread only asks the renderer for the frame, at
//! most once per [`EVERY`], and looks each frame whether it came; the features seen since the last
//! picture share the next one. A worker thread copies the frame out, shrinks and writes it. Nothing
//! waits for a frame or, during a run, for that thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError, sync_channel};
use std::time::{Duration, Instant};

use d3d8::LateImage;

use crate::{Image, save_png};

/// A wider frame is shrunk to this; a narrower one is kept.
pub const WIDTH: u32 = 640;
pub const EVERY: Duration = Duration::from_secs(1);
/// Frames the worker may hold. With that many no frame is read back until it has written one.
const QUEUE: usize = 2;
/// Read-backs in a row that failed, asked [`EVERY`] apart, after which the waiting features get no
/// picture.
const TRIES: u32 = 3;
/// How long the end of the run waits for the last pictures.
const LAST: Duration = Duration::from_secs(2);
const NO_FRAME: &str = "no frame could be read back";

/// The features of a picture, and its frame.
type Job = (Vec<String>, LateImage);

struct Worker {
    jobs: SyncSender<Job>,
    /// Disconnects when the worker ends.
    done: Receiver<()>,
    /// The first save that failed.
    errors: Receiver<String>,
    /// Frames handed over and not yet written.
    held: Arc<AtomicUsize>,
}

/// Counts a frame off when the worker is done with it, by a panic too.
struct Held<'a>(&'a AtomicUsize);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

pub struct Pictures {
    /// None once it failed or the run ended.
    worker: Option<Worker>,
    /// Features with no picture yet: each listed one is here at most once.
    waiting: Vec<String>,
    last: Option<Instant>,
    /// The frame asked for and not here yet, with its features.
    asked: Option<(Vec<String>, Receiver<LateImage>)>,
    tries: u32,
    /// The first failure, until it is taken.
    failure: Option<String>,
    failed: bool,
}

impl Pictures {
    pub fn new(dir: PathBuf) -> Pictures {
        Pictures::with(move |(ids, img)| save(&dir, &ids, &img))
    }

    fn with(
        mut write: impl FnMut((Vec<String>, Image)) -> Result<(), String> + Send + 'static,
    ) -> Pictures {
        let (jobs, taken) = sync_channel::<Job>(QUEUE);
        let (ended, done) = sync_channel(0);
        let (error, errors) = sync_channel(1);
        let held = Arc::new(AtomicUsize::new(0));
        let count = held.clone();
        let worker = std::thread::Builder::new()
            .name("feature-pictures".into())
            .spawn(move || {
                let _ended = ended;
                for (ids, frame) in taken {
                    let _held = Held(&count);
                    let written = match frame() {
                        Some(img) => write((ids, img)),
                        None => Err(NO_FRAME.into()),
                    };
                    if let Err(e) = written {
                        // Only the first is told, so a full channel loses nothing.
                        let _ = error.try_send(e);
                    }
                }
            });
        let mut p = Pictures {
            worker: None,
            waiting: Vec::new(),
            last: None,
            asked: None,
            tries: 0,
            failure: None,
            failed: false,
        };
        match worker {
            Ok(_) => {
                p.worker = Some(Worker {
                    jobs,
                    done,
                    errors,
                    held,
                });
            }
            Err(e) => p.fail(format!("no picture thread: {e}")),
        }
        p
    }

    fn fail(&mut self, error: String) {
        if !std::mem::replace(&mut self.failed, true) {
            self.failure = Some(error);
        }
    }

    /// The first failure of the run, once.
    pub fn take_failure(&mut self) -> Option<String> {
        if let Some(e) = self.worker.as_ref().and_then(|w| w.errors.try_recv().ok()) {
            self.fail(e);
        }
        self.failure.take()
    }

    /// Asks for a picture of the feature `id`.
    pub fn want(&mut self, id: &str) {
        if self.worker.is_some() {
            self.waiting.push(id.to_owned());
        }
    }

    /// Takes the frame asked for if it came, else asks for the picture that is due, if any.
    /// `read_back` runs only then; None from it means that this renderer reads no frames back.
    pub fn step(&mut self, now: Instant, read_back: impl FnOnce() -> Option<Receiver<LateImage>>) {
        if let Some((_, frame)) = &self.asked {
            let came = frame.try_recv();
            if matches!(came, Err(TryRecvError::Empty)) {
                return;
            }
            let ids = self.asked.take().map(|(ids, _)| ids).unwrap_or_default();
            match came {
                Ok(frame) => self.hand_over(ids, frame),
                Err(_) => self.again(ids),
            }
        }
        if self.waiting.is_empty() {
            return;
        }
        let Some(worker) = &self.worker else {
            return;
        };
        let soon = self
            .last
            .is_some_and(|t| now.saturating_duration_since(t) < EVERY);
        if soon || worker.held.load(Ordering::Acquire) >= QUEUE {
            return;
        }
        self.last = Some(now);
        match read_back() {
            Some(frame) => self.asked = Some((std::mem::take(&mut self.waiting), frame)),
            None => {
                self.worker = None;
                self.waiting.clear();
                self.fail("this renderer reads no frames back: no pictures".into());
            }
        }
    }

    fn hand_over(&mut self, ids: Vec<String>, frame: LateImage) {
        self.tries = 0;
        let Some(worker) = &self.worker else {
            return;
        };
        worker.held.fetch_add(1, Ordering::Relaxed);
        if worker.jobs.try_send((ids, frame)).is_err() {
            self.worker = None;
            self.fail("the picture thread is gone: no more pictures".into());
        }
    }

    /// The read-back for `ids` failed: they wait for the next one, a few times.
    fn again(&mut self, mut ids: Vec<String>) {
        ids.append(&mut self.waiting);
        self.tries += 1;
        if self.tries >= TRIES {
            self.tries = 0;
            self.fail(NO_FRAME.into());
        } else {
            self.waiting = ids;
        }
    }

    /// Lets the worker write what it holds, for at most [`LAST`], with the frame asked for when it
    /// is there. A feature still waiting for its picture gets none, and neither does one whose
    /// frame has not come.
    pub fn finish(&mut self) {
        let room = self
            .worker
            .as_ref()
            .is_some_and(|w| w.held.load(Ordering::Acquire) < QUEUE);
        if let Some((ids, frame)) = self.asked.take()
            && room
            && let Ok(frame) = frame.try_recv()
        {
            self.hand_over(ids, frame);
        }
        let Some(worker) = self.worker.take() else {
            return;
        };
        drop(worker.jobs);
        let ended = worker.done.recv_timeout(LAST);
        if let Ok(e) = worker.errors.try_recv() {
            self.fail(e);
        }
        if ended == Err(RecvTimeoutError::Timeout) {
            self.fail("the last pictures were not written in time".into());
        }
    }
}

fn save(dir: &Path, ids: &[String], img: &Image) -> Result<(), String> {
    let small = shrink(img);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for id in ids {
        // Renamed when whole: a reader never sees half a picture.
        let tmp = dir.join(format!(".{id}.png.tmp"));
        let to = dir.join(format!("{id}.png"));
        let saved = save_png(&tmp, &small)
            .and_then(|()| std::fs::rename(&tmp, to).map_err(|e| e.to_string()));
        if let Err(e) = saved {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("picture {id}: {e}"));
        }
    }
    Ok(())
}

/// `img` at most [`WIDTH`] wide with its shape kept, each pixel the mean of those it covers.
/// Opaque: the back buffer's alpha means nothing in a picture.
fn shrink(img: &Image) -> Image {
    let (w, h) = (img.w as usize, img.h as usize);
    let to_w = w.min(WIDTH as usize);
    let to_h = if to_w == w {
        h
    } else {
        ((h * to_w + w / 2) / w).max(1)
    };
    let mut rgba = Vec::with_capacity(to_w * to_h * 4);
    let span = |i: usize, from: usize, to: usize| {
        let start = i * from / to;
        start..((i + 1) * from / to).max(start + 1)
    };
    for y in 0..to_h {
        for x in 0..to_w {
            let (mut sum, mut n) = ([0u32; 3], 0);
            for sy in span(y, h, to_h) {
                for sx in span(x, w, to_w) {
                    let at = (sy * w + sx) * 4;
                    for (s, v) in sum.iter_mut().zip(&img.rgba[at..at + 3]) {
                        *s += u32::from(*v);
                    }
                    n += 1;
                }
            }
            rgba.extend(sum.map(|s| (s / n) as u8));
            rgba.push(255);
        }
    }
    Image {
        w: to_w as u32,
        h: to_h as u32,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn frame(w: u32, h: u32) -> Image {
        let rgba = [10, 20, 30, 0].repeat((w * h) as usize);
        Image { w, h, rgba }
    }

    fn late(img: Option<Image>) -> LateImage {
        Box::new(move || img)
    }

    /// The renderer's reply, already there.
    fn read() -> Option<Receiver<LateImage>> {
        let (tx, rx) = channel();
        tx.send(late(Some(frame(1, 1)))).unwrap();
        Some(rx)
    }

    /// A read-back that failed.
    fn lost() -> Option<Receiver<LateImage>> {
        Some(channel().1)
    }

    #[test]
    fn features_seen_within_a_second_share_the_next_picture() {
        let (tx, rx) = channel();
        let mut p = Pictures::with(move |(ids, _)| {
            tx.send(ids).unwrap();
            Ok(())
        });
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut reads = 0;
        let mut step = |p: &mut Pictures, ms| {
            p.step(at(ms), || {
                reads += 1;
                read()
            })
        };
        step(&mut p, 0);
        p.want("a");
        step(&mut p, 10);
        p.want("b");
        step(&mut p, 20);
        p.want("c");
        step(&mut p, 1009);
        step(&mut p, 1010);
        step(&mut p, 1020);
        step(&mut p, 5000);
        assert_eq!(reads, 2);
        p.finish();
        assert_eq!(rx.iter().collect::<Vec<_>>(), [vec!["a"], vec!["b", "c"]]);
    }

    #[test]
    fn a_stuck_worker_costs_no_wait_and_no_read_back() {
        let (release, stuck) = channel::<()>();
        let mut p = Pictures::with(move |_| {
            let _ = stuck.recv();
            Ok(())
        });
        let t0 = Instant::now();
        let mut reads = 0;
        for i in 0..10 {
            p.want(&i.to_string());
            p.step(t0 + EVERY * i, || {
                reads += 1;
                read()
            });
        }
        assert_eq!(reads, QUEUE);
        drop(release);
        p.finish();
    }

    #[test]
    fn a_dead_worker_ends_the_pictures_only() {
        let mut p = Pictures::with(|_| panic!("on purpose"));
        let t0 = Instant::now();
        p.want("a");
        p.step(t0, read);
        p.step(t0, read);
        assert!(p.worker.as_ref().unwrap().done.recv().is_err());
        p.want("next");
        p.step(t0 + EVERY, read);
        p.step(t0 + EVERY, read);
        assert!(p.worker.is_none());
        assert!(p.take_failure().is_some());
        p.want("later");
        p.step(t0 + EVERY * 9, || panic!("nothing to read for"));
        p.finish();
        assert_eq!(p.take_failure(), None, "told once");
    }

    #[test]
    fn a_frame_that_comes_late_costs_no_wait() {
        let (tx, rx) = channel();
        let mut p = Pictures::with(move |(ids, _)| {
            tx.send(ids).unwrap();
            Ok(())
        });
        let t0 = Instant::now();
        let (image, asked) = channel();
        p.want("a");
        p.step(t0, || Some(asked));
        p.want("b");
        p.step(t0 + EVERY * 2, || panic!("one read-back at a time"));
        image.send(late(Some(frame(1, 1)))).unwrap();
        p.step(t0 + EVERY * 3, read);
        assert_eq!(rx.recv_timeout(LAST), Ok(vec!["a".to_owned()]));
        p.step(t0 + EVERY * 3, read);
        p.finish();
        assert_eq!(rx.recv_timeout(LAST), Ok(vec!["b".to_owned()]));
        assert_eq!(p.take_failure(), None);
    }

    #[test]
    fn a_frame_that_is_there_at_the_end_is_saved() {
        let (tx, rx) = channel();
        let mut p = Pictures::with(move |(ids, _)| {
            tx.send(ids).unwrap();
            Ok(())
        });
        p.want("a");
        p.step(Instant::now(), read);
        p.finish();
        assert_eq!(rx.iter().collect::<Vec<_>>(), [vec!["a"]]);
        assert_eq!(p.take_failure(), None);
    }

    #[test]
    fn the_end_does_not_wait_for_a_frame() {
        let mut p = Pictures::with(|_| panic!("nothing came"));
        let (_image, asked) = channel();
        p.want("a");
        p.step(Instant::now(), || Some(asked));
        let end = Instant::now();
        p.finish();
        assert!(end.elapsed() < LAST / 2, "{:?}", end.elapsed());
        assert_eq!(p.take_failure(), None);
    }

    #[test]
    fn a_renderer_that_cannot_is_asked_once() {
        let mut p = Pictures::with(|_| Ok(()));
        let t0 = Instant::now();
        p.want("a");
        p.step(t0, || None);
        assert!(p.take_failure().unwrap().contains("no pictures"));
        p.want("b");
        p.step(t0 + EVERY, || panic!("asked again"));
        p.finish();
        assert_eq!(p.take_failure(), None);
    }

    #[test]
    fn a_failed_read_back_is_tried_again_a_few_times() {
        let (tx, rx) = channel();
        let mut p = Pictures::with(move |(ids, _)| {
            tx.send(ids).unwrap();
            Ok(())
        });
        let t0 = Instant::now();
        p.want("a");
        p.step(t0, lost);
        p.want("b");
        p.step(t0 + EVERY, read);
        p.step(t0 + EVERY, lost);
        let both = vec!["a".to_owned(), "b".to_owned()];
        assert_eq!(rx.recv_timeout(LAST), Ok(both));
        assert_eq!(p.take_failure(), None);
        p.want("c");
        let mut reads = 0;
        for i in 2..10 {
            p.step(t0 + EVERY * i, || {
                reads += 1;
                lost()
            });
        }
        assert_eq!(reads, TRIES);
        assert_eq!(p.take_failure().as_deref(), Some(NO_FRAME));
        // The next feature starts anew.
        p.want("d");
        p.step(t0 + EVERY * 10, read);
        p.step(t0 + EVERY * 10, read);
        assert_eq!(rx.recv_timeout(LAST), Ok(vec!["d".to_owned()]));
        p.finish();
    }

    #[test]
    fn a_failed_save_is_told_once_and_leaves_no_file() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("features");
        // A folder where the picture goes: the rename fails.
        std::fs::create_dir_all(dir.join("a.png/x")).unwrap();
        let mut p = Pictures::new(dir.clone());
        p.want("a");
        p.step(Instant::now(), read);
        p.step(Instant::now(), read);
        p.finish();
        assert!(p.take_failure().unwrap().contains("picture a"));
        assert_eq!(p.take_failure(), None);
        assert!(!dir.join(".a.png.tmp").exists());
    }

    #[test]
    fn a_wide_frame_is_shrunk_and_a_narrow_one_kept() {
        let s = shrink(&frame(1920, 1080));
        assert_eq!((s.w, s.h, s.rgba.len()), (640, 360, 640 * 360 * 4));
        assert_eq!(s.rgba[..4], [10, 20, 30, 255]);
        let s = shrink(&frame(320, 200));
        assert_eq!((s.w, s.h), (320, 200));
        let mut two = frame(1280, 2);
        two.rgba[..3].copy_from_slice(&[50, 60, 70]);
        assert_eq!(shrink(&two).rgba[..8], [20, 30, 40, 255, 10, 20, 30, 255]);
    }
}
