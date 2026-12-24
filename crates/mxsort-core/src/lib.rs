//! `mxsort-core`, the engine of MX Sorter: it reads the race numbers in motocross photos and
//! sorts the photos into a folder per rider. Everything runs on the computer itself.
//!
//! * [`ocr`] finds the motorbikes in a photo and reads the numbers on each of them
//! * [`score`] and [`plate`] decide which of those are race numbers, and how sure that is
//! * [`recognize`] does that for many photos at once, [`cache`] remembers the readings
//! * [`run`] is the whole job: find, read, decide, move
//! * [`manifest`] and [`fileops`] are the record of a run, safe file operations and undo
//! * [`race`] shows a sorted race and changes it by hand
//! * [`together`] lets the photos of a race help each other, [`time`] knows when they were taken
//! * [`types`] is what the app, the command line and the core tell each other
//!   (`docs/ARCHITECTURE.md`)

pub mod cache;
pub mod fileops;
pub mod manifest;
pub mod ocr;
pub mod plate;
pub mod race;
pub mod recognize;
pub mod run;
pub mod scan;
pub mod score;
pub mod settings;
pub mod system;
pub mod thumbs;
pub mod time;
pub mod together;
pub mod types;

pub use types::*;
