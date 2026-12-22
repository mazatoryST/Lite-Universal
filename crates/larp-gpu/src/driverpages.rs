//! The pages of AMD's shader cache that a start touches, read ahead at the
//! next one.
//!
//! While the device is created the driver maps its compiled shaders
//! (`%LOCALAPPDATA%\AMD\DxcCache\*.parc`, 9 GB for this title) and goes
//! through them entry by entry. With nothing of them in memory yet (the first
//! start of a day) that is one page fault after another, each of 64 KiB: 37 s
//! of a SATA SSD's time, at a quarter of its speed, with nothing on the
//! screen. The pages it touches are some 12 % and the same at every start:
//! they are noted from the working set once the title runs, and read all at
//! once when the next process begins. The files themselves are only read.

use std::fs::File;
use std::io;
use std::os::windows::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const PAGE: usize = 4096;
const MAGIC: &[u8; 16] = b"larp driver pgs1";
/// Pages between two touched ones that are read along with them: cheaper
/// than a read of its own.
const GAP: u32 = 2;
/// The longest read.
const PIECE: usize = 256 << 10;
/// Reads under way at once: as many as a SATA SSD takes.
const THREADS: usize = 32;
/// Never more than this share of the memory that is free.
const SHARE: u64 = 4;
/// How long the title has drawn its world before the pages are noted.
const SETTLED: Duration = Duration::from_secs(60);

/// Some pages one after another: the first and how many.
type Run = (u32, u32);

/// What was touched of one file.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Touched {
    name: String,
    /// The file then: its length and the time it was last written.
    len: u64,
    written: u64,
    runs: Vec<Run>,
}

/// The runs of touched pages among `pages`, taking in gaps of [`GAP`].
#[derive(Default)]
struct Runs {
    runs: Vec<Run>,
}

impl Runs {
    fn touched(&mut self, page: u32) {
        match self.runs.last_mut() {
            Some((first, n)) if page <= *first + *n + GAP => *n = page - *first + 1,
            _ => self.runs.push((page, 1)),
        }
    }
}

/// The bytes of `runs` in a file of `len` bytes, in reads of at most
/// [`PIECE`].
fn reads(runs: &[Run], len: u64) -> Vec<(u64, usize)> {
    let mut out = Vec::with_capacity(runs.len());
    for &(first, n) in runs {
        let mut at = u64::from(first) * PAGE as u64;
        let end = (at + u64::from(n) * PAGE as u64).min(len);
        while at < end {
            let n = (end - at).min(PIECE as u64);
            out.push((at, n as usize));
            at += n;
        }
    }
    out
}

fn encode(files: &[Touched]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend((files.len() as u32).to_le_bytes());
    for file in files {
        out.extend((file.name.len() as u32).to_le_bytes());
        out.extend(file.name.as_bytes());
        out.extend(file.len.to_le_bytes());
        out.extend(file.written.to_le_bytes());
        out.extend((file.runs.len() as u32).to_le_bytes());
        for (first, n) in &file.runs {
            out.extend(first.to_le_bytes());
            out.extend(n.to_le_bytes());
        }
    }
    let sum = blake3::hash(&out);
    out.extend(&sum.as_bytes()[..16]);
    out
}

fn decode(bytes: &[u8]) -> Option<Vec<Touched>> {
    let (bytes, sum) = bytes.split_at_checked(bytes.len().checked_sub(16)?)?;
    if blake3::hash(bytes).as_bytes()[..16] != *sum {
        return None;
    }
    let mut left = bytes.strip_prefix(MAGIC)?;
    let mut take = |n: usize| {
        let (head, tail) = left.split_at_checked(n)?;
        left = tail;
        Some(head)
    };
    let word = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
    let long = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap());
    let mut files = Vec::new();
    for _ in 0..word(take(4)?) {
        let n = word(take(4)?) as usize;
        let name = std::str::from_utf8(take(n)?).ok()?.to_owned();
        let (len, written) = (long(take(8)?), long(take(8)?));
        let n = word(take(4)?) as usize;
        let runs = take(n.checked_mul(8)?)?
            .chunks_exact(8)
            .map(|b| (word(&b[..4]), word(&b[4..])))
            .collect();
        files.push(Touched {
            name,
            len,
            written,
            runs,
        });
    }
    Some(files)
}

/// Reads those bytes of the file through the system's cache, [`THREADS`] at a
/// time; how many it read. Each thread has a handle of its own: the system
/// does the reads of one handle one after another, which took the SSD from
/// 4 s to more than 90.
fn bring(path: &Path, reads: &[(u64, usize)]) -> u64 {
    let (next, read) = (AtomicUsize::new(0), AtomicU64::new(0));
    std::thread::scope(|scope| {
        for _ in 0..THREADS.min(reads.len()) {
            scope.spawn(|| {
                let Ok((file, ..)) = open(path) else { return };
                let mut bytes = vec![0u8; PIECE];
                while let Some(&(at, n)) = reads.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let Ok(got) = file.seek_read(&mut bytes[..n], at) else {
                        return;
                    };
                    read.fetch_add(got as u64, Ordering::Relaxed);
                }
            });
        }
    });
    read.into_inner()
}

/// A file of the cache for reading, as it is now; nothing is kept from the
/// driver, which opens it for writing.
fn open(path: &Path) -> io::Result<(File, u64, u64)> {
    const FILE_FLAG_RANDOM_ACCESS: u32 = 0x1000_0000;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_RANDOM_ACCESS)
        .open(path)?;
    let now = file.metadata()?;
    Ok((file, now.len(), now.last_write_time()))
}

fn driver_cache() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join("AMD")
        .join("DxcCache");
    dir.is_dir().then_some(dir)
}

/// The name of a file of AMD's cache, by its path as the system gives it
/// (`\Device\HarddiskVolumeN\...\AMD\DxcCache\x.parc`).
fn cache_file(path: &str) -> Option<&str> {
    let (dir, name) = path.rsplit_once('\\')?;
    (dir.to_ascii_lowercase().ends_with("\\amd\\dxccache")
        && name.to_ascii_lowercase().ends_with(".parc"))
    .then_some(name)
}

/// Where the list is kept and what it held when the process began.
struct Kept {
    list: PathBuf,
    cache: PathBuf,
    files: Vec<Touched>,
}

static KEPT: OnceLock<Kept> = OnceLock::new();

/// Reads ahead what the last start touched, on a thread of its own, and
/// notes what this one does (`LARP_DRIVER_PAGES=0`: neither). Called as
/// early as can be, before the device is created.
pub fn start(dir: &Path) {
    if std::env::var("LARP_DRIVER_PAGES").is_ok_and(|v| v.trim() == "0") || crate::host::on_wine() {
        return;
    }
    let Some(cache) = driver_cache() else { return };
    let list = dir.join("pages.bin");
    let files = std::fs::read(&list)
        .ok()
        .and_then(|b| decode(&b))
        .unwrap_or_default();
    if KEPT.set(Kept { list, cache, files }).is_err() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("larp-driver-pages".into())
        .spawn(|| {
            let Some(kept) = KEPT.get() else { return };
            ahead(kept);
            note(kept);
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "the driver's shader cache is not read ahead");
    }
}

fn ahead(kept: &Kept) {
    let started = Instant::now();
    let free = crate::pipeline::avail_memory_headroom().map_or(0, |(_, ram)| ram);
    let mut room = free / SHARE;
    let (mut bytes, mut parts) = (0, 0);
    for touched in &kept.files {
        let path = kept.cache.join(&touched.name);
        let Ok((_, len, _)) = open(&path) else {
            continue;
        };
        let mut reads = reads(&touched.runs, len);
        reads.retain(|&(_, n)| {
            let fits = n as u64 <= room;
            room -= if fits { n as u64 } else { 0 };
            fits
        });
        parts += reads.len();
        bytes += bring(&path, &reads);
    }
    if parts != 0 {
        tracing::info!(
            mb = bytes >> 20,
            parts,
            ms = started.elapsed().as_millis() as u64,
            "driver shader cache: read ahead what the last start touched"
        );
    }
}

/// Once the title has drawn its world for a while: the pages of the driver's
/// views that are in the working set, if a file is not as it was when they
/// were last noted.
fn note(kept: &Kept) {
    let mut drawn = crate::draw::drawn();
    let mut settled = Duration::ZERO;
    while settled < SETTLED {
        const LOOK: Duration = Duration::from_secs(1);
        std::thread::sleep(LOOK);
        let now = crate::draw::drawn();
        let busy = now.saturating_sub(drawn) >= 10_000;
        settled = if busy { settled + LOOK } else { Duration::ZERO };
        drawn = now;
    }
    let started = Instant::now();
    let mut files = Vec::new();
    let mut new = false;
    for view in crate::drivercache::views(|path| cache_file(path).is_some()) {
        let Some(name) = cache_file(&view.path) else {
            continue;
        };
        let Ok((_, len, written)) = open(&kept.cache.join(name)) else {
            continue;
        };
        let before = kept.files.iter().find(|f| f.name == name);
        if let Some(before) = before.filter(|f| (f.len, f.written) == (len, written)) {
            files.push(before.clone());
            continue;
        }
        new = true;
        let runs = in_working_set(view.base, view.len.min(len as usize));
        files.push(Touched {
            name: name.to_owned(),
            len,
            written,
            runs,
        });
    }
    if !new {
        return;
    }
    let pages: u64 = files
        .iter()
        .flat_map(|f| &f.runs)
        .map(|r| u64::from(r.1))
        .sum();
    let saved = save(&kept.list, &encode(&files));
    tracing::info!(
        files = files.len(),
        runs = files.iter().map(|f| f.runs.len()).sum::<usize>(),
        mb = pages * PAGE as u64 >> 20,
        ms = started.elapsed().as_millis() as u64,
        saved = saved.is_ok(),
        "driver shader cache: noted what this start touched, for the next one"
    );
}

/// The pages of `[base, base + len)` in the working set. Each question holds
/// the lock a page fault needs, so they are short and far between.
fn in_working_set(base: usize, len: usize) -> Vec<Run> {
    use windows_sys::Win32::System::ProcessStatus::K32QueryWorkingSetEx;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    const ASKED: usize = 256;
    let mut runs = Runs::default();
    let mut asked: Vec<[usize; 2]> = Vec::with_capacity(ASKED);
    let pages = len / PAGE;
    for from in (0..pages).step_by(ASKED) {
        asked.clear();
        asked.extend((from..pages.min(from + ASKED)).map(|i| [base + i * PAGE, 0]));
        let started = Instant::now();
        // SAFETY: our own process; `asked` holds that many entries of two
        // words (address, attributes), as the call's structure is laid out.
        let ok = unsafe {
            K32QueryWorkingSetEx(
                GetCurrentProcess(),
                asked.as_mut_ptr().cast(),
                size_of_val(&asked[..]) as u32,
            )
        };
        if ok == 0 {
            break;
        }
        for (i, entry) in asked.iter().enumerate() {
            if entry[1] & 1 != 0 {
                runs.touched((from + i) as u32);
            }
        }
        std::thread::sleep(
            (started.elapsed() * 4).clamp(Duration::from_millis(1), Duration::from_millis(50)),
        );
    }
    runs.runs
}

/// Never half a list: written beside it, then put in its place.
fn save(list: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = list.with_extension("new");
    std::fs::write(&new, bytes)?;
    std::fs::rename(&new, list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("larp-driver-pages-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pages_close_together_are_one_run() {
        let mut runs = Runs::default();
        for page in [3, 4, 7, 11, 12, 100] {
            runs.touched(page);
        }
        // 5 and 6 are read along with 7; 8 to 10 are three pages, too many.
        assert_eq!(runs.runs, [(3, 5), (11, 2), (100, 1)]);
    }

    #[test]
    fn reads_are_cut_to_the_piece_and_to_the_file() {
        let page = PAGE as u64;
        assert_eq!(reads(&[(1, 2)], 100 * page), [(page, 2 * PAGE)]);
        assert_eq!(
            reads(&[(0, (PIECE / PAGE) as u32 + 44)], 1 << 30),
            [(0, PIECE), (PIECE as u64, 44 * PAGE)]
        );
        // The file became shorter: the part it still has, then nothing.
        assert_eq!(
            reads(&[(1, 2), (5, 1)], 2 * page + 100),
            [(page, PAGE + 100)]
        );
    }

    #[test]
    fn a_list_comes_back_whole_or_not_at_all() {
        let files = vec![
            Touched {
                name: "a.0.parc".into(),
                len: 7 << 30,
                written: 5,
                runs: vec![(0, 1), (9, 4)],
            },
            Touched {
                name: "\u{e1}.parc".into(),
                len: 0,
                written: u64::MAX,
                runs: vec![],
            },
        ];
        let bytes = encode(&files);
        assert_eq!(decode(&bytes), Some(files));
        for cut in [0, 10, 16, 20, 40, bytes.len() - 1] {
            assert_eq!(decode(&bytes[..cut]), None, "cut at {cut}");
        }
        for at in 0..bytes.len() {
            let mut bad = bytes.clone();
            bad[at] ^= 1;
            assert_eq!(decode(&bad), None, "changed at {at}");
        }
    }

    #[test]
    fn only_files_of_the_dx12_cache_are_named() {
        let volume = r"\Device\HarddiskVolume3\Users\x\AppData\Local";
        assert_eq!(
            cache_file(&format!(r"{volume}\AMD\DxcCache\97ff.0.parc")),
            Some("97ff.0.parc")
        );
        assert_eq!(
            cache_file(&format!(r"{volume}\AMD\DxCache\97ff.0.parc")),
            None
        );
        assert_eq!(
            cache_file(&format!(r"{volume}\AMD\DxcCache\other.bin")),
            None
        );
        assert_eq!(cache_file("97ff.0.parc"), None);
    }

    #[test]
    fn what_was_touched_is_brought() {
        let dir = folder("bring");
        let path = dir.join("x.parc");
        std::fs::write(&path, vec![7u8; 600 * PAGE + 10]).unwrap();
        let (file, len, _) = open(&path).unwrap();
        // While it is open here the driver can still open it for writing.
        drop(std::fs::OpenOptions::new().write(true).open(&path).unwrap());
        let reads = reads(&[(0, 1), (10, 300), (600, 5)], len);
        assert_eq!(bring(&path, &reads), 301 * PAGE as u64 + 10);
        assert_eq!(bring(&path, &[]), 0);
        assert_eq!(bring(&dir.join("gone.parc"), &reads), 0);
        drop(file);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn touched_pages_of_a_mapped_file_are_found() {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Memory::{
            CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY, UnmapViewOfFile,
        };
        let dir = folder("touched");
        let path = dir.join("x.parc");
        const PAGES: usize = 2048;
        std::fs::write(&path, vec![1u8; PAGES * PAGE]).unwrap();
        let file = File::open(&path).unwrap();
        // SAFETY: a read-only view of our file, unmapped below.
        unsafe {
            let section = CreateFileMappingW(
                file.as_raw_handle(),
                std::ptr::null(),
                PAGE_READONLY,
                0,
                0,
                std::ptr::null(),
            );
            assert!(!section.is_null());
            let view = MapViewOfFile(section, FILE_MAP_READ, 0, 0, 0);
            let base = view.Value as usize;
            assert_ne!(base, 0);
            for page in [5usize, 900, 1700] {
                std::ptr::read_volatile((base + page * PAGE) as *const u8);
            }
            let runs = in_working_set(base, PAGES * PAGE);
            let has = |page: u32| {
                runs.iter()
                    .any(|&(first, n)| (first..first + n).contains(&page))
            };
            assert!(has(5) && has(900) && has(1700), "{runs:?}");
            assert!(!has(400) && !has(1300) && !has(2047), "{runs:?}");
            UnmapViewOfFile(view);
            CloseHandle(section);
        }
        drop(file);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_list_is_put_in_the_place_of_the_last() {
        let dir = folder("save");
        let list = dir.join("pages.bin");
        for bytes in [b"first".as_slice(), b"second"] {
            save(&list, bytes).unwrap();
            assert_eq!(std::fs::read(&list).unwrap(), bytes);
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
