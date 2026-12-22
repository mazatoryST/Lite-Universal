//! The files a start reads, read together at the beginning of the next one.
//!
//! With every shader translated and every pipeline compiled, a start still
//! opens some 22,600 small files of those two caches, each when a worker
//! comes to it, and there are no more workers than the driver's compiler is
//! safe with. That is nothing while the files are in memory. After the PC
//! was off each open waits for the disk, one at a time to a worker: on a SATA
//! SSD the pipelines of a start took 15 s instead of 5. A disk answers 32
//! reads asked of it together in little more than the time of one.
//!
//! So a run notes the files its start reads ([`note`], until [`finish`]), in
//! the order it reads them, and the next one reads them all from its first
//! moment on ([`start`]), into the system's file cache, where the workers
//! then find them. The files are only read: one that is gone is passed over,
//! and one that is new is read when it is wanted, as without this.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Instant;

/// Reads under way at once: as many as a SATA disk takes.
const THREADS: usize = 32;
/// What is read of a file at once.
const PIECE: usize = 256 << 10;

/// The folders whose files are noted, and the list of them.
struct Ahead {
    list: PathBuf,
    folders: Vec<PathBuf>,
    /// What this run has read so far, a line of the list each (with
    /// repeats); `None` once the start is over.
    noted: Mutex<Option<Vec<String>>>,
}

static AHEAD: OnceLock<Ahead> = OnceLock::new();

/// Reads ahead the files named in `list`, on threads of its own, and notes
/// from now on those this start reads in `folders` (`LARP_FILES_AHEAD=0`:
/// neither). Call it as early as can be.
pub fn start(list: PathBuf, folders: &[PathBuf]) {
    if std::env::var("LARP_FILES_AHEAD").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    let ahead = Ahead {
        list,
        folders: folders.to_vec(),
        noted: Mutex::new(Some(Vec::new())),
    };
    if AHEAD.set(ahead).is_err() {
        return;
    }
    let read = || {
        let began = Instant::now();
        let Some((files, bytes)) = AHEAD.get().and_then(|ahead| ahead.read().ok()) else {
            return;
        };
        tracing::info!(
            files,
            mb = bytes >> 20,
            ms = began.elapsed().as_millis() as u64,
            "files of the last start: read ahead"
        );
    };
    if let Err(error) = std::thread::Builder::new()
        .name("larp-files-ahead".into())
        .spawn(read)
    {
        tracing::warn!(%error, "files of the last start: not read ahead");
    }
}

/// `path` is about to be read: while the title starts, the next start is to
/// read it ahead.
pub fn note(path: &Path) {
    if let Some(ahead) = AHEAD.get() {
        ahead.note(path);
    }
}

/// The start is over: its files are the list for the next one.
pub fn finish() {
    let Some(ahead) = AHEAD.get() else { return };
    match ahead.finish() {
        Ok(Some(files)) => tracing::debug!(files, "files of this start: noted for the next one"),
        Ok(None) => {}
        Err(error) => tracing::warn!(%error, "files of this start: not noted for the next one"),
    }
}

impl Ahead {
    fn noted(&self) -> MutexGuard<'_, Option<Vec<String>>> {
        self.noted.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A file's line in the list: its folder's number, then where it is
    /// there, its parts between `/` whichever way the path was written.
    fn line(&self, path: &Path) -> Option<String> {
        self.folders.iter().enumerate().find_map(|(i, folder)| {
            let parts = path
                .strip_prefix(folder)
                .ok()?
                .components()
                .map(|part| match part {
                    Component::Normal(name) => name.to_str(),
                    _ => None,
                });
            Some(format!(
                "{i} {}",
                parts.collect::<Option<Vec<_>>>()?.join("/")
            ))
        })
    }

    /// The file of a line, which is nowhere but in its folder.
    fn path(&self, line: &str) -> Option<PathBuf> {
        let (folder, file) = line.split_once(' ')?;
        let folder = self.folders.get(folder.parse::<usize>().ok()?)?;
        let file = Path::new(file);
        file.components()
            .all(|part| matches!(part, Component::Normal(_)))
            .then(|| folder.join(file))
    }

    fn note(&self, path: &Path) {
        let Some(line) = self.line(path) else { return };
        if let Some(noted) = self.noted().as_mut() {
            noted.push(line);
        }
    }

    /// Writes the list, once; how many files it names.
    fn finish(&self) -> io::Result<Option<usize>> {
        let Some(noted) = self.noted().take() else {
            return Ok(None);
        };
        let mut known = HashSet::with_capacity(noted.len());
        let mut text = String::new();
        for line in noted.iter().filter(|line| known.insert(line.as_str())) {
            text.push_str(line);
            text.push('\n');
        }
        // Never half a list: written beside it, then put in its place.
        let new = self.list.with_extension("new");
        std::fs::write(&new, text)?;
        std::fs::rename(&new, &self.list)?;
        Ok(Some(known.len()))
    }

    /// Reads the files of the list, [`THREADS`] at a time and in its order;
    /// how many were there, and their bytes.
    fn read(&self) -> io::Result<(u64, u64)> {
        let text = std::fs::read_to_string(&self.list)?;
        let lines: Vec<&str> = text.lines().collect();
        let (next, files, bytes) = (AtomicUsize::new(0), AtomicU64::new(0), AtomicU64::new(0));
        std::thread::scope(|scope| {
            let read = || {
                let mut piece = vec![0; PIECE];
                while let Some(line) = lines.get(next.fetch_add(1, Relaxed)) {
                    if let Some(n) = self
                        .path(line)
                        .and_then(|path| read_through(&path, &mut piece).ok())
                    {
                        files.fetch_add(1, Relaxed);
                        bytes.fetch_add(n, Relaxed);
                    }
                }
            };
            for _ in 1..THREADS.min(lines.len()) {
                // One that does not start leaves its share to the others.
                let _ = std::thread::Builder::new().spawn_scoped(scope, read);
            }
            read();
        });
        Ok((files.into_inner(), bytes.into_inner()))
    }
}

/// Reads a file from end to end, for the system to have it in memory.
fn read_through(path: &Path, piece: &mut [u8]) -> io::Result<u64> {
    let mut file = File::open(path)?;
    let mut done = 0;
    loop {
        match file.read(piece)? {
            0 => return Ok(done),
            n => done += n as u64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder with two to note files of, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let dir =
                std::env::temp_dir().join(format!("larp-ahead-{name}-{}", std::process::id()));
            std::fs::create_dir_all(dir.join("a").join("00")).unwrap();
            std::fs::create_dir_all(dir.join("b")).unwrap();
            Scratch(dir)
        }

        fn run(&self) -> Ahead {
            Ahead {
                list: self.0.join("files.txt"),
                folders: vec![self.0.join("a"), self.0.join("b")],
                noted: Mutex::new(Some(Vec::new())),
            }
        }

        fn file(&self, name: &str, len: usize) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, vec![7u8; len]).unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_next_start_reads_what_this_one_did() {
        let scratch = Scratch::new("next");
        let (small, large) = (
            scratch.file("a/00/small", 10),
            scratch.file("b/large", 2 * PIECE + 1),
        );
        let first = scratch.run();
        // Nothing is known at the first start of all.
        assert!(first.read().is_err());
        for path in [&large, &small, &large] {
            first.note(path);
        }
        assert_eq!(first.finish().unwrap(), Some(2));
        let list = std::fs::read_to_string(scratch.0.join("files.txt")).unwrap();
        assert_eq!(list.lines().collect::<Vec<_>>(), ["1 large", "0 00/small"]);
        assert_eq!(scratch.run().read().unwrap(), (2, 2 * PIECE as u64 + 11));
    }

    #[test]
    fn a_file_has_one_line_however_its_path_is_written() {
        let scratch = Scratch::new("written");
        let run = scratch.run();
        for path in [
            scratch.0.join("a").join("00").join("x"),
            scratch.0.join("a/00/x"),
        ] {
            assert_eq!(
                run.line(&path).as_deref(),
                Some("0 00/x"),
                "{}",
                path.display()
            );
        }
        assert_eq!(
            run.path("0 00/x"),
            Some(scratch.0.join("a").join("00").join("x"))
        );
    }

    #[test]
    fn a_file_that_is_gone_is_passed_over() {
        let scratch = Scratch::new("gone");
        let paths = ["a/one", "a/two", "a/three"].map(|name| scratch.file(name, 5));
        let run = scratch.run();
        paths.iter().for_each(|path| run.note(path));
        run.finish().unwrap();
        std::fs::remove_file(&paths[1]).unwrap();
        assert_eq!(scratch.run().read().unwrap(), (2, 10));
    }

    #[test]
    fn nothing_is_noted_once_the_start_is_over() {
        let scratch = Scratch::new("over");
        let run = scratch.run();
        run.note(&scratch.file("a/early", 1));
        assert_eq!(run.finish().unwrap(), Some(1));
        run.note(&scratch.file("a/late", 1));
        assert_eq!(run.finish().unwrap(), None);
        assert_eq!(std::fs::read_to_string(&run.list).unwrap(), "0 early\n");
    }

    #[test]
    fn files_elsewhere_are_neither_noted_nor_read() {
        let scratch = Scratch::new("elsewhere");
        let outside = scratch.file("outside", 3);
        let run = scratch.run();
        run.note(&outside);
        assert_eq!(run.finish().unwrap(), Some(0));
        let away = outside.to_str().unwrap();
        for line in [
            "0 ../outside",
            "7 outside",
            "outside",
            "",
            &format!("0 {away}"),
        ] {
            assert_eq!(run.path(line), None, "{line}");
        }
        std::fs::write(&run.list, format!("0 ../outside\n9 x\n\n0 {away}\n")).unwrap();
        assert_eq!(run.read().unwrap(), (0, 0));
    }
}
