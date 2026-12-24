//! Pictures for the screens: `photo://localhost/<what>/...` (`http://photo.localhost/...` on
//! Windows). Only photos the app itself knows can be asked for.
//!
//! * `thumb/<run>/<photo>`  small, for grids
//! * `view/<run>/<photo>`   fills the window
//! * `full/<run>/<photo>`   the photo itself, to zoom in
//! * `plate/<run>/<photo>/<n>`  where suggestion `n` was read, up close
//! * `live/<photo>`         the photo that was just read during a run
//! * `sample/<n>`           photo `n` of the contact sheet of a new race

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

use mxsort_core::{cache, ocr, thumbs};
use tauri::http::{header, Response, StatusCode};

use crate::state::{lock, AppState};

const VIEW_SIDE: u32 = 1800;
const SAMPLE_SIDE: u32 = 220;
/// Width of a plate up close, and how much that is wider than high.
const PLATE_WIDTH: u32 = 560;
const PLATE_SHAPE: f32 = 1.6;

/// The last pictures that were made, by address: going back and forth is instant.
pub struct Shelf {
    pictures: Mutex<VecDeque<(String, Arc<Vec<u8>>)>>,
    room: usize,
}

impl Shelf {
    pub fn new(room: usize) -> Self {
        Self { pictures: Mutex::default(), room }
    }

    pub fn get(&self, key: &str) -> Option<Arc<Vec<u8>>> {
        lock(&self.pictures).iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }

    pub fn put(&self, key: &str, jpeg: Vec<u8>) -> Arc<Vec<u8>> {
        let jpeg = Arc::new(jpeg);
        let mut s = lock(&self.pictures);
        s.retain(|(k, _)| k != key);
        s.push_front((key.to_string(), jpeg.clone()));
        s.truncate(self.room);
        jpeg
    }
}

/// A picture that can be shown, or why not.
fn find(state: &AppState, address: &str) -> anyhow::Result<Option<Arc<Vec<u8>>>> {
    let parts: Vec<&str> = address.split('/').collect();
    Ok(match parts[..] {
        ["live", id] => state.live.get(id),
        ["sample", n] => {
            let Some(photo) = n.parse().ok().and_then(|n: usize| lock(&state.sample).get(n).cloned()) else { return Ok(None) };
            Some(Arc::new(match thumbs::embedded(&photo) {
                Some(jpeg) => jpeg,
                None => thumbs::small_jpeg(&ocr::load_photo(&photo)?, SAMPLE_SIDE, 75)?,
            }))
        }
        ["thumb", run, id] => {
            let Some(source) = lock(&state.races).get(run).map(|r| PathBuf::from(&r.source)) else { return Ok(None) };
            let kept = cache::thumb_file(&state.cache_dir, &source, id);
            match std::fs::read(&kept) {
                Ok(jpeg) if !jpeg.is_empty() => Some(Arc::new(jpeg)),
                _ => match state.photo_file(run, id) {
                    Some(photo) => Some(Arc::new(thumbs::thumbnail(&photo, &kept)?)),
                    None => None,
                },
            }
        }
        [what @ ("view" | "plate"), run, id, ..] => match on_the_shelf(state, address) {
            Some(jpeg) => Some(jpeg),
            None => {
                look_closely(state, run, id, what == "view")?;
                on_the_shelf(state, address)
            }
        },
        ["full", run, id] => match state.photo_file(run, id) {
            Some(photo) => Some(Arc::new(as_the_browser_likes_it(&photo)?)),
            None => None,
        },
        _ => None,
    })
}

fn on_the_shelf(state: &AppState, address: &str) -> Option<Arc<Vec<u8>>> {
    state.views.get(address).or_else(|| state.plates.get(address))
}

/// Open a photo and cut out all its numbers at once, because opening takes the most time. The
/// large picture takes as long again, so only when it was asked for.
fn look_closely(state: &AppState, run: &str, id: &str, large: bool) -> anyhow::Result<()> {
    let Ok((Some(photo), Some(file))) = state.with_race(run, |r| Ok((r.photo(id), r.file(id)))) else { return Ok(()) };
    let picture = ocr::load_photo(&file)?;
    for (n, area) in photo.candidates.iter().enumerate().filter_map(|(n, c)| Some((n, c.area?))) {
        state.plates.put(&format!("plate/{run}/{id}/{n}"), thumbs::detail(&picture, area, PLATE_SHAPE, PLATE_WIDTH)?);
    }
    if large {
        state.views.put(&format!("view/{run}/{id}"), thumbs::small_jpeg(&picture, VIEW_SIDE, 85)?);
    }
    Ok(())
}

/// The bytes of a photo; a TIFF, which not every web view can show, as JPEG.
fn as_the_browser_likes_it(photo: &Path) -> anyhow::Result<Vec<u8>> {
    let bytes = std::fs::read(photo)?;
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return thumbs::small_jpeg(&ocr::decode_photo(&bytes)?, u32::MAX / 2, 92);
    }
    Ok(bytes)
}

fn kind(bytes: &[u8]) -> &'static str {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [b'R', b'I', b'F', b'F', ..] => "image/webp",
        _ => "image/jpeg",
    }
}

/// The answer to a request for `address`.
pub fn answer(state: &AppState, address: &str) -> Response<Vec<u8>> {
    let found = find(state, address).unwrap_or_else(|e| {
        log::warn!("no picture for {address}: {e:#}");
        None
    });
    let reply = Response::builder();
    let reply = match found {
        // The contact sheet and the live picture change under the same address.
        Some(p) if address.starts_with("sample") => reply.header(header::CACHE_CONTROL, "no-store").header(header::CONTENT_TYPE, kind(&p)).body(p.to_vec()),
        Some(p) => reply.header(header::CACHE_CONTROL, "max-age=86400").header(header::CONTENT_TYPE, kind(&p)).body(p.to_vec()),
        None => reply.status(StatusCode::NOT_FOUND).header(header::CACHE_CONTROL, "no-store").body(Vec::new()),
    };
    reply.expect("the headers are plain text")
}

type Job = Box<dyn FnOnce() + Send>;

/// A few threads that make pictures, the last one asked for first: that is what is on the
/// screen after scrolling. Few, because each may hold a complete photo in memory.
pub struct Studio(Arc<(Mutex<Vec<Job>>, Condvar)>);

impl Studio {
    pub fn new(threads: usize) -> Self {
        let desk: Arc<(Mutex<Vec<Job>>, Condvar)> = Arc::default();
        for i in 0..threads {
            let desk = desk.clone();
            let work = move || loop {
                let mut jobs = lock(&desk.0);
                let job = loop {
                    match jobs.pop() {
                        Some(job) => break job,
                        None => jobs = desk.1.wait(jobs).unwrap_or_else(|e| e.into_inner()),
                    }
                };
                drop(jobs);
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                    log::warn!("a picture could not be made");
                }
            };
            if let Err(e) = std::thread::Builder::new().name(format!("pictures-{i}")).spawn(work) {
                log::error!("no thread for pictures: {e}");
            }
        }
        Self(desk)
    }

    pub fn ask(&self, job: impl FnOnce() + Send + 'static) {
        lock(&self.0 .0).push(Box::new(job));
        self.0 .1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shelf_keeps_the_last_pictures() {
        let s = Shelf::new(3);
        for i in 0..5 {
            s.put(&i.to_string(), vec![i as u8]);
        }
        assert!(s.get("0").is_none() && s.get("1").is_none());
        assert_eq!(*s.get("2").unwrap(), vec![2]);
        s.put("2", vec![9]);
        assert_eq!(*s.get("2").unwrap(), vec![9]);
    }

    #[test]
    fn the_studio_survives_a_bad_picture() {
        let s = Studio::new(1);
        let (tx, rx) = std::sync::mpsc::channel();
        s.ask(|| panic!("a damaged photo"));
        s.ask(move || tx.send(7).unwrap());
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap(), 7);
    }

    #[test]
    fn pictures_say_what_they_are() {
        assert_eq!(kind(&[0x89, b'P', b'N', b'G', 1]), "image/png");
        assert_eq!(kind(b"RIFF1234WEBP"), "image/webp");
        assert_eq!(kind(&[0xFF, 0xD8, 0xFF]), "image/jpeg");
    }
}
