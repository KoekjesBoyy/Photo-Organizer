//! A sorted race: which photo is in which folder now, and changing that by hand.
//!
//! The photo that came from the camera is never deleted, only moved. A copy of it (a photo
//! with several riders) can go, once it is proven to be exactly that: a copy.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::time::parse_timestamp;
use crate::fileops::{copy_file, move_file, remove_dir_if_empty, safe_folder_name, same_content};
use crate::manifest::{Entry, Journal, Manifest, Op};
use crate::plate::Reason;
use crate::types::{photo_id, Photo};

/// Most folders one photo can be put in by hand.
const MAX_NUMBERS: usize = 12;

/// One photo: the entries of the run that hold its files now, the photo itself first.
struct Item {
    id: String,
    src: String,
    files: Vec<usize>,
    /// The entries as the program made them itself, before anyone changed something.
    found: Vec<usize>,
}

pub struct Race {
    pub manifest: Manifest,
    /// In the order in which the photos were taken.
    items: Vec<Item>,
    by_id: HashMap<String, usize>,
}

impl Race {
    pub fn load(output: &Path, run_id: &str) -> Result<Self> {
        Ok(Self::new(Manifest::load(output, run_id)?))
    }

    pub fn new(manifest: Manifest) -> Self {
        let mut items: Vec<Item> = Vec::new();
        let mut by_src: HashMap<&str, usize> = HashMap::new();
        for (i, e) in manifest.entries.iter().enumerate() {
            let k = *by_src.entry(e.src.as_str()).or_insert_with(|| {
                items.push(Item { id: photo_id(Path::new(&e.src)), src: e.src.clone(), files: Vec::new(), found: Vec::new() });
                items.len() - 1
            });
            if !e.gone {
                items[k].files.push(i);
            }
            if e.reason != Reason::Manual {
                items[k].found.push(i);
            }
        }
        let name = |i: &Item| Path::new(&i.src).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        for i in &mut items {
            i.files.sort_by_key(|f| manifest.entries[*f].op != Op::Move); // stable: the first copy stays first
        }
        // Without a time a photo comes after the others.
        items.sort_by_cached_key(|i| {
            let time = i.files.first().and_then(|f| manifest.entries[*f].timestamp.as_deref()).and_then(parse_timestamp);
            (time.is_none(), time, name(i))
        });
        let by_id = items.iter().enumerate().map(|(k, i)| (i.id.clone(), k)).collect();
        Self { manifest, items, by_id }
    }

    fn output(&self) -> &Path {
        Path::new(&self.manifest.output)
    }

    /// All photos in the order in which they were taken.
    pub fn photos(&self) -> Vec<Photo> {
        self.items.iter().filter_map(|i| self.describe(i)).collect()
    }

    pub fn photo(&self, id: &str) -> Option<Photo> {
        self.describe(&self.items[*self.by_id.get(id)?])
    }

    /// Where the photo is now.
    pub fn file(&self, id: &str) -> Option<PathBuf> {
        let item = &self.items[*self.by_id.get(id)?];
        item.files.first().map(|f| PathBuf::from(&self.manifest.entries[*f].dst))
    }

    /// The folder of a number, or the unknown folder.
    pub fn folder(&self, number: Option<&str>) -> PathBuf {
        match number {
            Some(n) => self.output().join(safe_folder_name(n)),
            None => self.manifest.unknown_dir(),
        }
    }

    fn describe(&self, item: &Item) -> Option<Photo> {
        let entries: Vec<&Entry> = item.files.iter().map(|f| &self.manifest.entries[*f]).collect();
        let first = entries.first()?;
        // A change that was taken back leaves no trace: the photo is as the program left it.
        let found: Vec<&Entry> = item.found.iter().map(|f| &self.manifest.entries[*f]).collect();
        let untouched = found.len() == entries.len() && found.iter().all(|f| entries.iter().any(|e| e.number == f.number));
        let by = if untouched && !first.resolved { found[0].reason } else { Reason::Manual };
        Some(Photo {
            id: item.id.clone(),
            name: Path::new(&first.dst).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            time: first.timestamp.clone(),
            numbers: entries.iter().filter_map(|e| e.number.clone()).collect(),
            by,
            open: first.is_open(),
            candidates: first.candidates.clone(),
            error: first.error.clone(),
        })
    }

    /// Put a photo in exactly these folders; with no numbers it goes to the unknown folder,
    /// where `seen` says whether a person looked at it. Every step is written down right
    /// after it is done, so undo and a crash in between leave nothing behind.
    pub fn set_numbers(&mut self, id: &str, numbers: &[String], seen: bool) -> Result<Photo> {
        let k = *self.by_id.get(id).context("this photo is not part of the race")?;
        let mut want: Vec<Option<String>> = Vec::new();
        for n in numbers.iter().map(|n| n.trim().to_uppercase()).filter(|n| !n.is_empty()) {
            if n.len() > 4 || !n.chars().all(|c| c.is_ascii_alphanumeric()) {
                bail!("{n:?} is not a race number");
            }
            if !want.contains(&Some(n.clone())) {
                want.push(Some(n));
            }
        }
        if want.is_empty() {
            want.push(None);
        }
        if want.len() > MAX_NUMBERS {
            bail!("at most {MAX_NUMBERS} numbers for one photo");
        }
        if self.manifest.undone {
            bail!("this race was undone; its photos are back where they were");
        }
        let mut journal = Journal::open_append(&self.manifest)?;
        let changed = self.rearrange(k, &want, &mut journal);
        self.manifest.recount();
        changed?;
        let first = self.items[k].files[0];
        if want == [None] && self.manifest.entries[first].resolved != seen {
            journal.seen(&self.items[k].src, seen)?;
            self.manifest.entries[first].resolved = seen;
        }
        self.describe(&self.items[k]).context("the photo has no file")
    }

    fn rearrange(&mut self, k: usize, want: &[Option<String>], journal: &mut Journal) -> Result<()> {
        let has = |m: &Manifest, files: &[usize], n: &Option<String>| files.iter().any(|f| m.entries[*f].number == *n);
        let missing: Vec<Option<String>> = want.iter().filter(|n| !has(&self.manifest, &self.items[k].files, n)).cloned().collect();
        let mut surplus: VecDeque<usize> =
            self.items[k].files.iter().copied().filter(|f| !want.contains(&self.manifest.entries[*f].number)).collect();

        // A file in a wrong folder goes to one that needs it, the photo itself first.
        for number in missing {
            match surplus.pop_front() {
                Some(f) => self.shift(k, f, number, journal)?,
                None => {
                    let from = self.items[k].files[0];
                    let e = &self.manifest.entries[from];
                    let dst = copy_file(Path::new(&e.dst), &self.folder(number.as_deref()))?;
                    let entry = self.entry_by_hand(from, number, &dst, Op::Copy, None);
                    self.add(k, entry, journal)?;
                }
            }
        }
        // What is left over is one file too many.
        for f in surplus {
            let too_many = if self.manifest.entries[f].op == Op::Move {
                // The photo itself stays and takes the place of one of its copies.
                let copy = *self.items[k].files.iter().find(|c| **c != f && want.contains(&self.manifest.entries[**c].number)).context("no other file of this photo")?;
                let number = self.manifest.entries[copy].number.clone();
                self.remove_copy(k, copy, f, journal)?;
                self.shift(k, f, number, journal)?;
                continue;
            } else {
                f
            };
            let other = *self.items[k].files.iter().find(|c| **c != f).context("no other file of this photo")?;
            self.remove_copy(k, too_many, other, journal)?;
        }
        Ok(())
    }

    /// Move the file of entry `f` to the folder of `number`.
    fn shift(&mut self, k: usize, f: usize, number: Option<String>, journal: &mut Journal) -> Result<()> {
        let old = PathBuf::from(&self.manifest.entries[f].dst);
        if !old.is_file() {
            bail!("{} is not there any more", old.display());
        }
        let dst = move_file(&old, &self.folder(number.as_deref()))?;
        let entry = self.entry_by_hand(f, number, &dst, self.manifest.entries[f].op, Some(self.manifest.entries[f].dst.clone()));
        self.manifest.entries[f].gone = true;
        self.items[k].files.retain(|x| *x != f);
        self.add(k, entry, journal)?;
        self.tidy(&old);
        Ok(())
    }

    /// Delete the file of entry `copy`, after making sure that `other` is the same photo.
    fn remove_copy(&mut self, k: usize, copy: usize, other: usize, journal: &mut Journal) -> Result<()> {
        let (path, twin) = (PathBuf::from(&self.manifest.entries[copy].dst), PathBuf::from(&self.manifest.entries[other].dst));
        if path.exists() {
            let same = same_content(&path, &twin).with_context(|| format!("comparing {} with {}", path.display(), twin.display()))?;
            if !same {
                bail!("{} was changed after sorting, so it stays where it is", path.display());
            }
            std::fs::remove_file(&path).with_context(|| format!("removing the copy {}", path.display()))?;
        }
        self.manifest.entries[copy].gone = true;
        self.items[k].files.retain(|x| *x != copy);
        journal.gone(&self.manifest.entries[copy].dst)?;
        self.tidy(&path);
        Ok(())
    }

    fn entry_by_hand(&self, like: usize, number: Option<String>, dst: &Path, op: Op, from: Option<String>) -> Entry {
        let e = &self.manifest.entries[like];
        Entry {
            src: e.src.clone(),
            dst: dst.to_string_lossy().into_owned(),
            op,
            number,
            confidence: 1.0,
            reason: Reason::Manual,
            candidates: e.candidates.clone(),
            timestamp: e.timestamp.clone(),
            resolved: false,
            from,
            gone: false,
            error: e.error.clone(),
            size: None,
            mtime_ms: None,
        }
        .with_identity_of(dst)
    }

    /// The file is where it has to be: write that down before anything else can fail.
    fn add(&mut self, k: usize, entry: Entry, journal: &mut Journal) -> Result<()> {
        let written = journal.entry(&entry);
        let i = self.manifest.entries.len();
        let original = entry.op == Op::Move;
        self.manifest.entries.push(entry);
        if original {
            self.items[k].files.insert(0, i);
        } else {
            self.items[k].files.push(i);
        }
        if written.is_err() {
            // The disk may be full: the complete record is another chance.
            self.manifest.save()?;
        }
        Ok(())
    }

    /// The folder of a number that turned out to be wrong disappears with its last photo.
    fn tidy(&self, file: &Path) {
        if let Some(dir) = file.parent() {
            if dir != self.output() && dir.starts_with(self.output()) {
                remove_dir_if_empty(dir);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fileops::undo;
    use crate::manifest::now_rfc3339;
    use crate::types::{Candidate, FileMode, RunConfig};

    /// Photos `p0`, `p1`, ... of a finished run, each in the folders given.
    struct Fixture {
        _tmp: tempfile::TempDir,
        source: PathBuf,
        output: PathBuf,
        run_id: String,
    }

    fn fixture(mode: FileMode, folders: &[&[&str]]) -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("Halle");
        let output = source.join("Gesorteerd");
        std::fs::create_dir_all(&source).unwrap();
        let mut cfg = RunConfig { file_mode: mode, ..RunConfig::default() };
        cfg.source = source.to_string_lossy().into_owned();
        cfg.output = output.to_string_lossy().into_owned();
        let mut m = Manifest::new("20260908-120000-0009", &cfg, "Onbekend");
        let mut j = Journal::create(&m).unwrap();
        for (i, numbers) in folders.iter().enumerate() {
            let src = source.join(format!("p{i}.jpg"));
            std::fs::write(&src, format!("photo {i}")).unwrap();
            let targets: Vec<Option<&str>> = if numbers.is_empty() { vec![None] } else { numbers.iter().copied().map(Some).collect() };
            let mut here = src.clone();
            for (n, number) in targets.into_iter().enumerate() {
                let dir = output.join(number.unwrap_or("Onbekend"));
                let op = if n == 0 { Op::from(mode) } else { Op::Copy };
                let dst = if op == Op::Move { move_file(&here, &dir) } else { copy_file(&here, &dir) }.unwrap();
                if op == Op::Move {
                    here = dst.clone();
                }
                let e = Entry {
                    src: src.to_string_lossy().into_owned(),
                    dst: dst.to_string_lossy().into_owned(),
                    op,
                    number: number.map(str::to_string),
                    confidence: 0.9,
                    reason: if number.is_some() { Reason::Ocr } else { Reason::Unknown },
                    candidates: vec![Candidate { number: "18".into(), score: 0.4, area: None }],
                    timestamp: Some(format!("2026-09-08T12:00:{:02}.000", 30 - i)),
                    resolved: false,
                    from: None,
                    gone: false,
                    error: None,
                    size: None,
                    mtime_ms: None,
                }
                .with_identity_of(&dst);
                j.entry(&e).unwrap();
                m.entries.push(e);
            }
        }
        m.finished_at = Some(now_rfc3339());
        m.recount();
        m.save().unwrap();
        Fixture { _tmp: tmp, source, output, run_id: m.run_id }
    }

    impl Fixture {
        fn race(&self) -> Race {
            Race::load(&self.output, &self.run_id).unwrap()
        }
        fn id(&self, i: usize) -> String {
            photo_id(&self.source.join(format!("p{i}.jpg")))
        }
        /// Files of photo `i` as `folder/name`, looked up on the disk.
        fn on_disk(&self, i: usize) -> Vec<String> {
            let mut v = Vec::new();
            for d in std::fs::read_dir(&self.output).unwrap().flatten().filter(|d| d.path().is_dir() && d.file_name() != ".mxsorter") {
                for f in std::fs::read_dir(d.path()).unwrap().flatten() {
                    if std::fs::read_to_string(f.path()).unwrap() == format!("photo {i}") {
                        v.push(format!("{}/{}", d.file_name().to_string_lossy(), f.file_name().to_string_lossy()));
                    }
                }
            }
            v.sort();
            v
        }
        fn set(&self, race: &mut Race, i: usize, numbers: &[&str]) -> Photo {
            let numbers: Vec<String> = numbers.iter().map(|n| n.to_string()).collect();
            race.set_numbers(&self.id(i), &numbers, true).unwrap()
        }
        fn undo_and_check(&self, photos: usize) {
            let mut m = Manifest::load(&self.output, &self.run_id).unwrap();
            let u = undo(&mut m).unwrap();
            assert!(u.failed.is_empty(), "{:?}", u.failed);
            for i in 0..photos {
                assert_eq!(std::fs::read_to_string(self.source.join(format!("p{i}.jpg"))).unwrap(), format!("photo {i}"));
                assert!(self.on_disk(i).is_empty(), "photo {i} is still in {:?}", self.on_disk(i));
            }
            let left: Vec<String> = std::fs::read_dir(&self.output).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            assert_eq!(left, [".mxsorter"]);
        }
    }

    #[test]
    fn photos_are_listed_in_the_order_they_were_taken() {
        let f = fixture(FileMode::Move, &[&["18"], &[], &["67", "68"]]);
        let photos = f.race().photos();
        let list: Vec<(&str, Vec<&str>, bool)> = photos.iter().map(|p| (p.name.as_str(), p.numbers.iter().map(String::as_str).collect(), p.open)).collect();
        assert_eq!(list, [("p2.jpg", vec!["67", "68"], false), ("p1.jpg", vec![], true), ("p0.jpg", vec!["18"], false)]);
        assert_eq!(photos[1].by, Reason::Unknown);
        assert_eq!(photos[1].candidates[0].number, "18");
        assert_eq!(f.race().file(&f.id(0)).unwrap(), f.output.join("18/p0.jpg"));
    }

    #[test]
    fn an_unknown_photo_gets_one_or_more_riders() {
        for mode in [FileMode::Move, FileMode::Copy] {
            let f = fixture(mode, &[&[], &[], &["18"]]);
            let mut race = f.race();
            let p = f.set(&mut race, 0, &[" 67 ", "68", "67"]);
            assert_eq!((p.numbers, p.by, p.open), (vec!["67".to_string(), "68".into()], Reason::Manual, false));
            assert_eq!(f.on_disk(0), ["67/p0.jpg", "68/p0.jpg"]);
            // Looked at, but nobody can read it.
            let p = f.set(&mut race, 1, &[]);
            assert_eq!((p.numbers.len(), p.open, p.by), (0, false, Reason::Manual));
            assert_eq!(race.manifest.stats.multi, 1);
            assert_eq!(race.manifest.open(), 0);
            // The same after a restart, from the journal alone.
            std::fs::remove_file(race.manifest.path()).unwrap();
            assert_eq!(f.race().photos(), race.photos(), "{mode:?}");
            // And back: as if nobody had looked.
            assert!(race.set_numbers(&f.id(0), &[], false).unwrap().open);
            assert_eq!(f.on_disk(0), ["Onbekend/p0.jpg"]);
            assert!(!f.output.join("67").exists() && !f.output.join("68").exists(), "empty folders go");
            f.undo_and_check(3);
        }
    }

    #[test]
    fn a_wrong_number_is_put_right() {
        for mode in [FileMode::Move, FileMode::Copy] {
            let f = fixture(mode, &[&["67", "68"], &["450"], &["7"]]);
            let mut race = f.race();
            // Only 68 was right: the photo itself moves there, the copy goes.
            assert_eq!(f.set(&mut race, 0, &["68"]).numbers, ["68"]);
            assert_eq!(f.on_disk(0), ["68/p0.jpg"]);
            // Only the second one was wrong.
            assert_eq!(f.set(&mut race, 0, &["68", "14"]).numbers, ["68", "14"]);
            assert_eq!(f.set(&mut race, 0, &["68", "41"]).numbers, ["68", "41"]);
            assert_eq!(f.on_disk(0), ["41/p0.jpg", "68/p0.jpg"]);
            // Another one, and back again.
            f.set(&mut race, 1, &["45"]);
            f.set(&mut race, 1, &["450"]);
            f.set(&mut race, 1, &["45"]);
            assert_eq!(f.on_disk(1), ["45/p1.jpg"]);
            assert!(!f.output.join("450").exists());
            assert_eq!(f.race().photos(), race.photos());
            f.undo_and_check(3);
        }
    }

    #[test]
    fn a_change_that_is_taken_back_leaves_no_trace() {
        let f = fixture(FileMode::Move, &[&["18"], &[], &["67", "68"]]);
        let mut race = f.race();
        let before = race.photos();
        assert_eq!(f.set(&mut race, 0, &["81"]).by, Reason::Manual);
        assert_eq!(f.set(&mut race, 2, &["67"]).by, Reason::Manual);
        assert_eq!(f.set(&mut race, 1, &[]).by, Reason::Manual); // looked at
        for (i, numbers) in [(0, &["18"][..]), (1, &[]), (2, &["67", "68"])] {
            let numbers: Vec<String> = numbers.iter().map(|n| n.to_string()).collect();
            race.set_numbers(&f.id(i), &numbers, false).unwrap();
        }
        for photos in [race.photos(), f.race().photos()] {
            for (now, then) in photos.iter().zip(&before) {
                assert_eq!((&now.id, now.by, now.open), (&then.id, then.by, then.open));
                assert_eq!(now.numbers.len(), then.numbers.len());
                assert!(then.numbers.iter().all(|n| now.numbers.contains(n)));
            }
        }
        f.undo_and_check(3);
    }

    /// Another name for the folder of the race, another disk, or a copy of it all.
    #[test]
    fn a_race_goes_along_with_its_folder() {
        for mode in [FileMode::Move, FileMode::Copy] {
            let mut f = fixture(mode, &[&["18"], &[], &["67", "68"]]);
            f.set(&mut f.race(), 1, &["7"]);
            let old = f.source.clone();
            f.source = old.with_file_name("2026-09-20 Halle");
            f.output = f.source.join("Gesorteerd");
            std::fs::rename(&old, &f.source).unwrap();

            let mut race = f.race();
            assert_eq!(race.file(&f.id(0)).unwrap(), f.output.join("18/p0.jpg"));
            assert_eq!(race.photo(&f.id(1)).unwrap().numbers, ["7"]);
            f.set(&mut race, 0, &["81"]);
            f.set(&mut race, 1, &["7", "9"]);
            assert_eq!((f.on_disk(0), f.on_disk(1)), (vec!["81/p0.jpg".to_string()], vec!["7/p1.jpg".into(), "9/p1.jpg".into()]));
            assert!(!old.exists(), "nothing goes to where the race was");

            // Only the journal is left, and the folder moves once more.
            let run = format!("run-{}.json", f.run_id);
            std::fs::remove_file(f.output.join(".mxsorter").join(run)).unwrap();
            let before = f.race().photos().into_iter().map(|p| (p.name, p.numbers)).collect::<Vec<_>>();
            let second = f.source.clone();
            f.source = second.with_file_name("Klaar");
            f.output = f.source.join("Gesorteerd");
            std::fs::rename(&second, &f.source).unwrap();
            assert_eq!(f.race().photos().into_iter().map(|p| (p.name, p.numbers)).collect::<Vec<_>>(), before);
            f.undo_and_check(3);
            assert!(!old.exists() && !second.exists());
        }
    }

    #[test]
    fn nothing_is_lost_when_something_is_wrong() {
        let f = fixture(FileMode::Move, &[&["67", "68"], &["7"]]);
        let mut race = f.race();
        // The copy was edited by the photographer: it is not a copy any more.
        std::fs::write(f.output.join("68/p0.jpg"), "cropped").unwrap();
        let e = race.set_numbers(&f.id(0), &["67".into()], true).unwrap_err().to_string();
        assert!(e.contains("was changed"), "{e}");
        assert!(f.output.join("67/p0.jpg").exists() && f.output.join("68/p0.jpg").exists());
        assert_eq!(f.race().photo(&f.id(0)).unwrap().numbers, ["67", "68"]);
        // A photo that was taken out of its folder by hand.
        std::fs::remove_file(f.output.join("7/p1.jpg")).unwrap();
        assert!(race.set_numbers(&f.id(1), &["8".into()], true).is_err());
        for bad in ["12/3", "12345", "../7"] {
            assert!(race.set_numbers(&f.id(0), &[bad.into()], true).is_err(), "{bad}");
        }
        assert!(race.set_numbers("ffff", &[], true).is_err());
    }
}
