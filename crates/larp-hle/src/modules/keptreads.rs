//! What the title reads of its files from a disk that seeks, kept together
//! in one file in the order it was first read.
//!
//! The title's archives are over 130 GB and it reads them in pieces of a
//! few bytes to a few tens of kilobytes spread over all of them. On a hard
//! disk each piece is a seek: the disk gives 4 to 10 MB a second of the 150
//! it can. A start, the load of a save and two minutes of the city, read
//! from such a disk with nothing in memory, were 166,000 reads of 2.0 GB in
//! 21,000 places, and the disk was busy for every second of them.
//!
//! So the pages read are copied to `data.bin`, one after another, while the
//! disk is calm, and the next run is given them from there. That file is
//! read a block of 1 MB at a time, so what was read together once comes in
//! together, and a thread reads the blocks the last run used ahead of the
//! title, from the start of the run. Nothing is held in memory of ours: the
//! blocks read stay in Windows' file cache, which gives them up when it has
//! to.
//!
//! - A page is kept once, by the file it is of (path, size and time of its
//!   last change) and its number there. A read is served only if all its
//!   pages are kept; another goes to the title's file as before, and its
//!   pages are noted for the writer, which reads them again (from the
//!   cache, as they were just read) and appends them.
//! - `index.bin` holds records of a length, a kind, the contents and their
//!   CRC-32: a file, or a run of its pages with where they are in `data.bin`
//!   and each page's CRC-32. It is read whole at the start; from the first
//!   record that does not hold on, it is cut off.
//! - `order.bin` is one such record: the blocks to read ahead in the next
//!   run. First those this one used in its first minutes, as it came to
//!   them (the start and the load of a save); then the others, what was
//!   used last first (where the save is); then what only runs before used.
//! - A block is checked against its pages' CRCs when a run first reads it.
//!   One that does not hold is never served from again. A run appends from
//!   a new block on, so no block has pages of two runs.
//! - Where the store is on a disk that does not seek, or behind OpenWinCache,
//!   a read of the title's brings in, and checks, only the 64 KB it lies in:
//!   a whole block costs sixteen times as much there and makes the other
//!   reads wait (`VODKA_KEPT_PARTS=0`: whole blocks, `=1`: parts). What is
//!   read ahead still is whole blocks.
//! - A small read that is not served brings in the 128 KB it lies in, once
//!   a run: a seek costs the disk as much as a megabyte, and the title's
//!   next reads are often near (a third fewer seeks in the run above).
//! - Only with the title on a disk that seeks (one behind OpenWinCache does
//!   too, though it does not say so), unless `LARP_KEPT_READS=1`
//!   (`=0`: never). `LARP_KEPT_READS_DIR` is the folder (by default `reads`
//!   in the cache), `LARP_KEPT_READS_GB` the most it grows to (16), and it
//!   stops before its disk has less than 8 GB free.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::File;
use std::io;
use std::ops::Range;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{
    AtomicBool, AtomicU8, AtomicU32, AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::{Duration, Instant};

use super::keptplaces::{BUDGET_BYTES, BUDGET_MS, Budget, Cell, Places, cell_of, coming};

const PAGE: u64 = 4096;
/// What is read of `data.bin` at once.
const BLOCK: u64 = 1 << 20;
const BLOCK_PAGES: u64 = BLOCK / PAGE;
/// What a read of the title's brings in of a block instead of all of it,
/// where the store's disk does not seek ([`by_parts`]): one of OpenWinCache's
/// own blocks.
const PART: u64 = 64 << 10;
const PARTS: u64 = BLOCK / PART;
/// Every part of a block, a bit each.
const ALL_PARTS: u32 = (1 << PARTS) - 1;
/// The most pieces of `data.bin` one read is put together from.
const PIECES: usize = 16;
/// Reads past this are no seeks to speak of, and are not kept.
const LONGEST: u64 = 8 << 20;
/// What a small read brings in of the title's file.
const AROUND: u64 = 128 << 10;
/// What the store leaves free on its disk.
const RESERVE: u64 = 8 << 30;
const DEFAULT_CAP_GB: u64 = 16;
/// Blocks first used within this are read ahead in the order they were used.
const START: Duration = Duration::from_secs(300);
/// The most blocks the next run is told to read ahead.
const MOST_AHEAD: usize = 8192;
/// The blocks of a start, which are wanted before anything else is.
const START_BLOCKS: usize = 768;
/// The start reads ahead as much as the `1/n`th of the free memory holds
/// (the blocks stay in the file cache, which Windows gives back when asked):
/// a half (4.0: a third).
const AHEAD_SHARE: u64 = 2;
/// A zone ahead shows on the textures bar from this much on, so that small
/// reads do not make it blink.
const ZONE_BAR_FROM: u64 = 16 << 20;
/// How long the title must have left the disk alone before a block after
/// the start's is read ahead (`VODKA_KEPT_YIELD_MS`; 0: no waiting).
const YIELD_MS: u64 = 150;
/// However busy the title keeps the disk, one such block this often.
const FLOOR_MS: u64 = 1000;
/// The blocks read ahead after one the title asks for first in a run
/// ([`Kept::follow`]).
const FOLLOW_BLOCKS: u64 = 48;
/// The most blocks waiting to be read so.
const FOLLOW_QUEUE: usize = 4096;

const MAGIC: &[u8; 16] = b"larp kept reads1";
const KIND_FILE: u8 = 1;
const KIND_RUN: u8 = 2;
const KIND_ORDER: u8 = 3;

const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;

pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    zlib_rs::crc32::crc32(0, bytes)
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// A file of the title's as the store tells it apart.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Name {
    path: Box<str>,
    size: u64,
    time: u64,
}

/// Pages that follow one another both in the title's file and in `data.bin`,
/// where they are from page `at` on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    pages: u32,
    at: u64,
}

/// The runs of a file, by their first page.
#[derive(Default)]
struct Runs(BTreeMap<u64, Run>);

impl Runs {
    /// Adds a run none of whose pages is there yet.
    fn add(&mut self, first: u64, run: Run) {
        if let Some((&before, last)) = self.0.range_mut(..first).next_back() {
            let pages = u64::from(last.pages);
            if before + pages == first
                && last.at + pages == run.at
                && let Some(together) = last.pages.checked_add(run.pages)
            {
                last.pages = together;
                return;
            }
        }
        self.0.insert(first, run);
    }

    /// Where `page` is kept, and how many pages follow it there.
    fn find(&self, page: u64) -> Option<(u64, u64)> {
        let (&first, run) = self.0.range(..=page).next_back()?;
        let into = page - first;
        let pages = u64::from(run.pages);
        (into < pages).then(|| (run.at + into, pages - into))
    }
}

/// Pieces of `data.bin`: where each starts, in bytes, and its length.
struct Pieces {
    at: [(u64, u32); PIECES],
    n: usize,
}

impl Pieces {
    fn iter(&self) -> impl Iterator<Item = (u64, u32)> + '_ {
        self.at[..self.n].iter().copied()
    }
}

/// `n` bits, all zero.
fn bits(n: u64) -> Box<[AtomicU64]> {
    (0..n.div_ceil(64)).map(|_| AtomicU64::new(0)).collect()
}

/// A file the title reads.
pub(crate) struct Source {
    id: u32,
    size: u64,
    /// The writer's handle on it.
    file: File,
    runs: RwLock<Runs>,
    /// A bit for each page given to the writer in this run of the title.
    noted: Box<[AtomicU64]>,
    /// A bit for each [`AROUND`] bytes brought in around a small read.
    near: Box<[AtomicU64]>,
}

impl Source {
    /// The pieces that hold the bytes from `offset` on, if all are kept.
    fn pieces(&self, offset: u64, len: u64) -> Option<Pieces> {
        let end = offset.checked_add(len).filter(|&end| len > 0 && end <= self.size)?;
        let runs = self.runs.read().unwrap_or_else(|e| e.into_inner());
        let mut pieces = Pieces { at: [(0, 0); PIECES], n: 0 };
        let mut from = offset;
        while from < end {
            let (at, pages) = runs.find(from / PAGE)?;
            let into = from % PAGE;
            let bytes = (pages * PAGE - into).min(end - from);
            *pieces.at.get_mut(pieces.n)? = (at * PAGE + into, u32::try_from(bytes).ok()?);
            pieces.n += 1;
            from += bytes;
        }
        Some(pieces)
    }

    /// The ranges of pages (first, how many) the bytes from `offset` on are
    /// in that were not noted before. Those are noted now.
    fn note(&self, offset: u64, len: u64) -> Vec<(u64, u32)> {
        let mut new: Vec<(u64, u32)> = Vec::new();
        if len == 0 || offset >= self.size {
            return new;
        }
        let last = (offset.saturating_add(len).min(self.size) - 1) / PAGE;
        for page in offset / PAGE..=last {
            let bit = 1u64 << (page % 64);
            let Some(word) = self.noted.get((page / 64) as usize) else { break };
            if word.load(Relaxed) & bit != 0 || word.fetch_or(bit, Relaxed) & bit != 0 {
                continue;
            }
            match new.last_mut() {
                Some((first, pages)) if *first + u64::from(*pages) == page => *pages += 1,
                _ => new.push((page, 1)),
            }
        }
        new
    }

    /// The stretch of the file to bring in before a small read of it: what
    /// lies around the read and was not brought in yet (where it starts, its
    /// length).
    fn around(&self, offset: u64, len: u64) -> Option<(u64, u64)> {
        let end = offset.checked_add(len).filter(|&end| len > 0 && len < AROUND && end <= self.size)?;
        let mut stretch = None;
        for part in offset / AROUND..=(end - 1) / AROUND {
            let bit = 1u64 << (part % 64);
            if self.near[(part / 64) as usize].fetch_or(bit, Relaxed) & bit != 0 {
                continue;
            }
            let (from, to) = (part * AROUND, ((part + 1) * AROUND).min(self.size));
            stretch = Some((stretch.map_or(from, |(first, _)| first), to));
        }
        stretch.map(|(from, to)| (from, to - from))
    }

    fn keeps(&self, page: u64) -> bool {
        self.runs.read().unwrap_or_else(|e| e.into_inner()).find(page).is_some()
    }
}

/// A block's states.
const UNREAD: u8 = 0;
/// Read (and checked) in this run, or written by it.
const GOOD: u8 = 1;
const BAD: u8 = 2;
/// Checked in this run, but no longer in memory when last read.
const COLD: u8 = 3;

struct Block {
    state: AtomicU8,
    /// Of a block not read whole, a bit for each part read in this run that
    /// is in memory still, and [`PARTS`] bits up one for each that was
    /// checked.
    parts: AtomicU32,
    /// Its pages in use, from its start.
    pages: AtomicU32,
    /// When this run first and last used it, in ms from the start (0: it
    /// did not).
    first: AtomicU32,
    last: AtomicU32,
}

/// Pages for the writer, and the cell the camera was in when the title
/// read them.
struct Wanted {
    source: Arc<Source>,
    first: u64,
    pages: u32,
    cell: Option<Cell>,
}

/// The two files, and how far they go: the writer's.
struct Files {
    data: File,
    index: File,
    /// The next page of `data.bin`.
    end: u64,
    index_end: u64,
}

#[derive(Default)]
struct Counts {
    served: AtomicU64,
    served_bytes: AtomicU64,
    missed: AtomicU64,
    missed_bytes: AtomicU64,
    blocks_read: AtomicU64,
    /// What was read of `data.bin` into memory, whole blocks or parts.
    read_bytes: AtomicU64,
    blocks_bad: AtomicU64,
    kept_bytes: AtomicU64,
}

struct Kept {
    dir: PathBuf,
    started: Instant,
    /// In pages.
    cap: u64,
    sources: Mutex<HashMap<Name, Arc<Source>>>,
    /// Runs read from the index whose file the title has not opened yet,
    /// with the file's number.
    listed: Mutex<HashMap<Name, (u32, Runs)>>,
    next_id: AtomicU32,
    blocks: Box<[Block]>,
    crcs: Box<[AtomicU32]>,
    reading: [Mutex<()>; 64],
    files: Mutex<Files>,
    wanted: Mutex<VecDeque<Wanted>>,
    wanted_pages: AtomicU64,
    wake: Condvar,
    /// When the title's files were last read, in ms from the start.
    last_miss: AtomicU64,
    /// When the title last waited for the disk (its files, or a block of
    /// ours not in memory), in ms from the start (0: not yet).
    last_title_disk: AtomicU64,
    /// Whether what came after a block the title asks for first is read
    /// ahead (`VODKA_KEPT_FOLLOW`).
    following: AtomicBool,
    follow_queue: Mutex<VecDeque<u64>>,
    /// A block's bit: it is in `follow_queue`.
    follow_queued: Box<[AtomicBool]>,
    follow_wake: Condvar,
    /// What following may read in this run, and what it has read.
    follow_budget: AtomicU64,
    follow_bytes: AtomicU64,
    full: AtomicBool,
    counts: Counts,
    /// Whether the title's reads bring in parts of a block ([`by_parts`]).
    parts: AtomicBool,
    /// The blocks to read ahead, as the run before left them.
    before: Vec<u32>,
    /// Whether blocks are read ahead by place (`VODKA_KEPT_PLACES`).
    places_on: AtomicBool,
    /// The cell the camera is in, if it is known.
    here: Mutex<Option<Cell>>,
    /// The blocks the title waited for in each cell, in this run and the
    /// ones before (`lugares.bin`).
    places: Mutex<Places>,
    /// Whether `places` has something `lugares.bin` has not.
    places_new: AtomicBool,
    /// What reading by place queued to be read.
    place_bytes: AtomicU64,
    /// What the start's read ahead has read, and means to, in bytes: the
    /// textures bar ([`larp_gpu::loadbar::startup`]).
    ahead_done: AtomicU64,
    ahead_of: AtomicU64,
}

/// Appends a record to `out`: its length, kind and contents, then the
/// CRC-32 of all that.
fn record(out: &mut Vec<u8>, kind: u8, contents: impl FnOnce(&mut Vec<u8>)) {
    let start = out.len();
    out.extend_from_slice(&[0; 4]);
    out.push(kind);
    contents(out);
    let len = (out.len() - start - 4) as u32;
    out[start..start + 4].copy_from_slice(&len.to_le_bytes());
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_le_bytes());
}

/// The record at the start of `bytes` (its kind and contents) and its whole
/// length, if it holds.
fn read_record(bytes: &[u8]) -> Option<(u8, &[u8], usize)> {
    let len = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let whole = len.checked_add(8)?;
    let record = bytes.get(..whole)?;
    let crc = u32::from_le_bytes(record[4 + len..].try_into().ok()?);
    if len == 0 || crc32(&record[..4 + len]) != crc {
        return None;
    }
    Some((record[4], &record[5..4 + len], whole))
}

fn word32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn word64(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

fn write_all_at(file: &File, mut bytes: &[u8], mut at: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        let n = file.seek_write(bytes, at)?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        bytes = &bytes[n..];
        at += n as u64;
    }
    Ok(())
}

/// Reads up to `out.len()` bytes, fewer only at the file's end.
fn read_at(file: &File, out: &mut [u8], at: u64) -> io::Result<usize> {
    let mut done = 0;
    while done < out.len() {
        match file.seek_read(&mut out[done..], at + done as u64)? {
            0 => break,
            n => done += n,
        }
    }
    Ok(done)
}

impl Kept {
    /// Opens the store in `dir`, which grows to at most `cap` bytes.
    fn open(dir: &Path, cap: u64) -> io::Result<Kept> {
        std::fs::create_dir_all(dir)?;
        let open = |name: &str| {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                // No second writer: another run of the engine does without.
                .share_mode(FILE_SHARE_READ)
                .open(dir.join(name))
        };
        let (data, index) = (open("data.bin")?, open("index.bin")?);
        let mut bytes = vec![0; usize::try_from(index.metadata()?.len()).map_err(|_| io::ErrorKind::InvalidData)?];
        let n = read_at(&index, &mut bytes, 0)?;
        bytes.truncate(n);
        if bytes.get(..MAGIC.len()) != Some(MAGIC) {
            index.set_len(0)?;
            data.set_len(0)?;
            write_all_at(&index, MAGIC, 0)?;
            bytes = MAGIC.to_vec();
        }
        let cap = cap / BLOCK * BLOCK_PAGES;
        let block = || Block {
            state: AtomicU8::new(UNREAD),
            parts: AtomicU32::new(0),
            pages: AtomicU32::new(0),
            first: AtomicU32::new(0),
            last: AtomicU32::new(0),
        };
        let mut kept = Kept {
            dir: dir.to_path_buf(),
            started: Instant::now(),
            cap,
            sources: Mutex::default(),
            listed: Mutex::default(),
            next_id: AtomicU32::new(0),
            blocks: (0..cap / BLOCK_PAGES).map(|_| block()).collect(),
            crcs: (0..cap).map(|_| AtomicU32::new(0)).collect(),
            reading: [const { Mutex::new(()) }; 64],
            files: Mutex::new(Files { data, index, end: 0, index_end: MAGIC.len() as u64 }),
            wanted: Mutex::default(),
            wanted_pages: AtomicU64::new(0),
            wake: Condvar::new(),
            last_miss: AtomicU64::new(0),
            last_title_disk: AtomicU64::new(0),
            following: AtomicBool::new(false),
            follow_queue: Mutex::default(),
            follow_queued: (0..cap / BLOCK_PAGES).map(|_| AtomicBool::new(false)).collect(),
            follow_wake: Condvar::new(),
            follow_budget: AtomicU64::new(u64::MAX),
            follow_bytes: AtomicU64::new(0),
            full: AtomicBool::new(false),
            counts: Counts::default(),
            parts: AtomicBool::new(false),
            before: Vec::new(),
            places_on: AtomicBool::new(false),
            here: Mutex::new(None),
            places: Mutex::default(),
            places_new: AtomicBool::new(false),
            place_bytes: AtomicU64::new(0),
            ahead_done: AtomicU64::new(0),
            ahead_of: AtomicU64::new(0),
        };
        kept.read_index(&bytes)?;
        kept.before = kept.read_order();
        kept.places = Mutex::new(kept.read_places_file());
        Ok(kept)
    }

    /// Takes in the index's records, and cuts the index off after the last
    /// that holds and lies within `data.bin`.
    fn read_index(&self, bytes: &[u8]) -> io::Result<()> {
        let mut files = locked(&self.files);
        let data_pages = files.data.metadata()?.len() / PAGE;
        let mut names: Vec<(Name, Runs)> = Vec::new();
        let mut at = MAGIC.len();
        while let Some((kind, contents, whole)) = read_record(&bytes[at..]) {
            let taken = match kind {
                KIND_FILE => read_file(contents, &mut names),
                KIND_RUN => self.read_run(contents, data_pages, &mut names, &mut files.end),
                _ => None,
            };
            if taken.is_none() {
                break;
            }
            at += whole;
        }
        files.index_end = at as u64;
        if bytes.len() > at {
            files.index.set_len(at as u64)?;
        }
        // Pages no record names: a run ended between the two writes.
        if data_pages > files.end {
            files.data.set_len(files.end * PAGE)?;
        }
        // What this run of the engine appends is in blocks of its own.
        files.end = files.end.next_multiple_of(BLOCK_PAGES);
        self.next_id.store(names.len() as u32, Relaxed);
        // A file changed since has another name: its old pages stay unused.
        *locked(&self.listed) =
            (0u32..).zip(names).map(|(id, (name, runs))| (name, (id, runs))).collect();
        Ok(())
    }

    fn read_run(&self, contents: &[u8], data_pages: u64, names: &mut [(Name, Runs)], end: &mut u64) -> Option<()> {
        let (id, first, at) = (word32(contents, 0)?, word64(contents, 4)?, word64(contents, 12)?);
        let crcs = contents.get(20..)?;
        let pages = (crcs.len() / 4) as u64;
        let last = at.checked_add(pages)?;
        if pages == 0 || crcs.len() % 4 != 0 || last > self.cap || last > data_pages || at < *end {
            return None;
        }
        names.get_mut(id as usize)?.1.add(first, Run { pages: pages as u32, at });
        for (page, crc) in (at..).zip(crcs.chunks_exact(4)) {
            self.crcs[page as usize].store(word32(crc, 0)?, Relaxed);
        }
        self.fill(at, pages);
        *end = last;
        Some(())
    }

    /// Counts pages `at` and on as in use in their blocks.
    fn fill(&self, at: u64, pages: u64) {
        for block in at / BLOCK_PAGES..=(at + pages - 1) / BLOCK_PAGES {
            let used = (at + pages).min((block + 1) * BLOCK_PAGES) - block * BLOCK_PAGES;
            self.blocks[block as usize].pages.fetch_max(used as u32, Release);
        }
    }

    /// The file the title opened as `path`, with `file` a handle for the
    /// writer.
    fn source(&self, path: &str, file: File) -> io::Result<Arc<Source>> {
        let meta = file.metadata()?;
        let name = Name { path: path.to_lowercase().into(), size: meta.file_size(), time: meta.last_write_time() };
        let mut sources = locked(&self.sources);
        if let Some(source) = sources.get(&name) {
            return Ok(source.clone());
        }
        let listed = locked(&self.listed).remove(&name);
        let (id, runs) = match listed {
            Some(listed) => listed,
            None => {
                let mut files = locked(&self.files);
                let id = self.next_id.load(Relaxed);
                let mut bytes = Vec::new();
                record(&mut bytes, KIND_FILE, |out| {
                    out.extend_from_slice(&id.to_le_bytes());
                    out.extend_from_slice(&name.size.to_le_bytes());
                    out.extend_from_slice(&name.time.to_le_bytes());
                    out.extend_from_slice(name.path.as_bytes());
                });
                write_all_at(&files.index, &bytes, files.index_end)?;
                files.index_end += bytes.len() as u64;
                self.next_id.store(id + 1, Relaxed);
                (id, Runs::default())
            }
        };
        let source = Arc::new(Source {
            id,
            size: name.size,
            file,
            runs: RwLock::new(runs),
            noted: bits(name.size.div_ceil(PAGE)),
            near: bits(name.size.div_ceil(AROUND)),
        });
        sources.insert(name, source.clone());
        Ok(source)
    }

    /// Where in `data.bin` the bytes of `source` from `offset` on are, with
    /// every block they are in read; `None` if the title's file is to be
    /// read for them.
    fn find(&self, source: &Source, offset: u64, len: u64, reader: &File) -> Option<Pieces> {
        let pieces = source.pieces(offset, len)?;
        let now = self.started.elapsed();
        let by_parts = self.parts.load(Relaxed);
        for (at, len) in pieces.iter() {
            let last = at + u64::from(len) - 1;
            for block in at / BLOCK..=last / BLOCK {
                let wanted = if by_parts { parts_of(block, at, last) } else { ALL_PARTS };
                let in_memory = self.blocks.get(block as usize).is_some_and(|b| {
                    b.state.load(Acquire) == GOOD || by_parts && wanted & !b.parts.load(Acquire) == 0
                });
                if !(if by_parts { self.ready_parts(block, wanted, reader) } else { self.ready(block, reader) }) {
                    return None;
                }
                if !in_memory {
                    self.note_title_disk();
                    self.follow(block);
                    self.note_place(block);
                }
                self.touch(block, now);
            }
        }
        Some(pieces)
    }

    /// Whether `block` may be served from: read whole the first time.
    fn ready(&self, block: u64, reader: &File) -> bool {
        let Some(entry) = self.blocks.get(block as usize) else { return false };
        match entry.state.load(Acquire) {
            GOOD => return true,
            BAD => return false,
            _ => {}
        }
        let _one = locked(&self.reading[block as usize % self.reading.len()]);
        let before = entry.state.load(Acquire);
        match before {
            GOOD => return true,
            BAD => return false,
            _ => {}
        }
        thread_local! {
            static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let pages = entry.pages.load(Acquire) as usize;
        let good = SCRATCH.with_borrow_mut(|scratch| {
            scratch.resize(BLOCK as usize, 0);
            let bytes = &mut scratch[..pages * PAGE as usize];
            if !read_at(reader, bytes, block * BLOCK).is_ok_and(|n| n == bytes.len()) {
                return false;
            }
            before == COLD
                || bytes
                    .chunks_exact(PAGE as usize)
                    .zip(&self.crcs[(block * BLOCK_PAGES) as usize..])
                    .all(|(page, crc)| crc32(page) == crc.load(Relaxed))
        });
        self.counts.blocks_read.fetch_add(1, Relaxed);
        self.counts.read_bytes.fetch_add((pages as u64) * PAGE, Relaxed);
        if !good {
            self.counts.blocks_bad.fetch_add(1, Relaxed);
        }
        entry.state.store(if good { GOOD } else { BAD }, Release);
        good
    }

    /// As [`Kept::ready`], but only for the parts `wanted` (a bit each):
    /// those not in memory are read, and checked the first time.
    fn ready_parts(&self, block: u64, wanted: u32, reader: &File) -> bool {
        let Some(entry) = self.blocks.get(block as usize) else { return false };
        // Whether that is known already, and the wanted parts to read if not.
        let look = || match entry.state.load(Acquire) {
            GOOD => Ok(true),
            BAD => Ok(false),
            _ => match wanted & !entry.parts.load(Acquire) {
                0 => Ok(true),
                left => Err(left),
            },
        };
        let left = match look() {
            Ok(known) => return known,
            Err(left) => left,
        };
        // Reads of other parts of the block go on meanwhile.
        let lock = block * PARTS + u64::from(left.trailing_zeros());
        let _one = locked(&self.reading[lock as usize % self.reading.len()]);
        let left = match look() {
            Ok(known) => return known,
            Err(left) => left,
        };
        thread_local! {
            static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let checked = match entry.state.load(Acquire) {
            COLD => ALL_PARTS,
            _ => entry.parts.load(Acquire) >> PARTS,
        };
        let end = u64::from(entry.pages.load(Acquire)) * PAGE;
        let good = SCRATCH.with_borrow_mut(|scratch| {
            // The parts that follow one another in one read.
            let mut rest = left;
            while rest != 0 {
                let first = rest.trailing_zeros();
                let count = (rest >> first).trailing_ones();
                rest &= !(((1 << count) - 1) << first);
                let from = u64::from(first) * PART;
                let to = (from + u64::from(count) * PART).min(end);
                if from >= to {
                    return false;
                }
                scratch.resize((to - from) as usize, 0);
                if !read_at(reader, scratch, block * BLOCK + from).is_ok_and(|n| n == scratch.len()) {
                    return false;
                }
                self.counts.read_bytes.fetch_add(to - from, Relaxed);
                let crcs = &self.crcs[(block * BLOCK_PAGES + from / PAGE) as usize..];
                let holds = (from..to).step_by(PAGE as usize).zip(scratch.chunks_exact(PAGE as usize)).zip(crcs).all(
                    |((at, page), crc)| checked & 1 << (at / PART) != 0 || crc32(page) == crc.load(Relaxed),
                );
                if !holds {
                    return false;
                }
            }
            true
        });
        self.counts.blocks_read.fetch_add(1, Relaxed);
        if good {
            entry.parts.fetch_or(left | left << PARTS, Release);
        } else {
            self.counts.blocks_bad.fetch_add(1, Relaxed);
            entry.state.store(BAD, Release);
        }
        good
    }

    /// The block at `at`, or its part there, was not in memory any more.
    fn cold(&self, at: u64) {
        if let Some(block) = self.blocks.get((at / BLOCK) as usize) {
            // Of one read whole no part is known to be there still.
            let gone = match block.state.compare_exchange(GOOD, COLD, Release, Relaxed) {
                Ok(_) => ALL_PARTS,
                Err(_) => 1 << (at % BLOCK / PART),
            };
            block.parts.fetch_and(!gone, Release);
        }
    }

    /// This run used `block`, so long after its start.
    fn touch(&self, block: u64, at: Duration) {
        let Some(block) = self.blocks.get(block as usize) else { return };
        let at = u32::try_from(at.as_millis()).unwrap_or(u32::MAX).max(1);
        if block.first.load(Relaxed) == 0 {
            let _ = block.first.compare_exchange(0, at, Relaxed, Relaxed);
        }
        block.last.store(at, Relaxed);
    }

    /// Fills `out` with the bytes of `source` from `offset` on, if all are
    /// kept.
    fn read(&self, source: &Source, offset: u64, out: &mut [u8], reader: &File) -> bool {
        let Some(pieces) = self.find(source, offset, out.len() as u64, reader) else { return false };
        let mut done = 0;
        for (at, len) in pieces.iter() {
            let piece = &mut out[done..done + len as usize];
            let began = Instant::now();
            if !read_at(reader, piece, at).is_ok_and(|n| n == piece.len()) {
                return false;
            }
            // From memory it is microseconds.
            if began.elapsed() > Duration::from_millis(3) {
                self.cold(at);
            }
            done += piece.len();
        }
        self.counts.served.fetch_add(1, Relaxed);
        self.counts.served_bytes.fetch_add(out.len() as u64, Relaxed);
        true
    }

    /// The title's file was read for these bytes: they are kept when the
    /// disk is calm.
    fn missed(&self, source: &Arc<Source>, offset: u64, len: u64) {
        self.counts.missed.fetch_add(1, Relaxed);
        self.counts.missed_bytes.fetch_add(len, Relaxed);
        self.last_miss.store(self.started.elapsed().as_millis() as u64, Relaxed);
        self.note_title_disk();
        if len > LONGEST || self.full.load(Relaxed) {
            return;
        }
        let new = source.note(offset, len);
        if new.is_empty() {
            return;
        }
        let pages: u64 = new.iter().map(|&(_, pages)| u64::from(pages)).sum();
        self.wanted_pages.fetch_add(pages, Relaxed);
        let cell = *locked(&self.here);
        locked(&self.wanted)
            .extend(new.into_iter().map(|(first, pages)| Wanted { source: source.clone(), first, pages, cell }));
        self.wake.notify_one();
    }

    /// Appends up to about `most` bytes of the pages noted. Returns how many
    /// bytes it wrote. One thread's.
    fn write_some(&self, most: u64) -> io::Result<u64> {
        // Nobody else moves the end.
        let start = locked(&self.files).end;
        let mut data: Vec<u8> = Vec::new();
        let mut runs: Vec<(Arc<Source>, u64, Run)> = Vec::new();
        // Where the camera was for each run: (cell, first page in data.bin, pages).
        let mut placed: Vec<(Cell, u64, u64)> = Vec::new();
        while (data.len() as u64) < most && !self.full.load(Relaxed) {
            let Some(Wanted { source, first, pages, cell }) = locked(&self.wanted).pop_front() else { break };
            self.wanted_pages.fetch_sub(u64::from(pages), Relaxed);
            let end = first + u64::from(pages);
            let mut page = first;
            while page < end {
                if source.keeps(page) {
                    page += 1;
                    continue;
                }
                let at = start + data.len() as u64 / PAGE;
                let new = 1 + (page + 1..end).take_while(|&next| !source.keeps(next)).count() as u64;
                let take = new.min(self.cap.saturating_sub(at));
                if take < new {
                    self.full.store(true, Relaxed);
                }
                if take == 0 {
                    break;
                }
                let from = data.len();
                data.resize(from + (take * PAGE) as usize, 0);
                // Short only where the file ends: the rest of the page stays zero.
                let want = (source.size - page * PAGE).min(take * PAGE) as usize;
                if read_at(&source.file, &mut data[from..from + want], page * PAGE)? != want {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                runs.push((source.clone(), page, Run { pages: take as u32, at }));
                if let Some(cell) = cell {
                    placed.push((cell, at, take));
                }
                page += take;
            }
        }
        if runs.is_empty() {
            return Ok(0);
        }
        let mut index = Vec::new();
        for (source, first, run) in &runs {
            let from = ((run.at - start) * PAGE) as usize;
            record(&mut index, KIND_RUN, |out| {
                out.extend_from_slice(&source.id.to_le_bytes());
                out.extend_from_slice(&first.to_le_bytes());
                out.extend_from_slice(&run.at.to_le_bytes());
                for (page, bytes) in (run.at..).zip(data[from..].chunks_exact(PAGE as usize)).take(run.pages as usize) {
                    let crc = crc32(bytes);
                    self.crcs[page as usize].store(crc, Relaxed);
                    out.extend_from_slice(&crc.to_le_bytes());
                }
            });
        }
        let pages = data.len() as u64 / PAGE;
        {
            let mut files = locked(&self.files);
            write_all_at(&files.data, &data, start * PAGE)?;
            write_all_at(&files.index, &index, files.index_end)?;
            files.index_end += index.len() as u64;
            files.end = start + pages;
        }
        self.fill(start, pages);
        for (cell, at, pages) in placed {
            for block in at / BLOCK_PAGES..=(at + pages - 1) / BLOCK_PAGES {
                self.note_place_in(cell, block);
            }
        }
        let now = self.started.elapsed();
        for block in start / BLOCK_PAGES..=(start + pages - 1) / BLOCK_PAGES {
            self.blocks[block as usize].state.store(GOOD, Release);
            self.touch(block, now);
        }
        for (source, first, run) in runs {
            source.runs.write().unwrap_or_else(|e| e.into_inner()).add(first, run);
        }
        self.counts.kept_bytes.fetch_add(data.len() as u64, Relaxed);
        Ok(data.len() as u64)
    }

    /// The blocks the next run had best read ahead, the most pressing first.
    fn order(&self) -> Vec<u32> {
        let (mut start, mut later) = (Vec::new(), Vec::new());
        for (number, block) in (0u32..).zip(&self.blocks) {
            match block.first.load(Relaxed) {
                0 => {}
                first if u128::from(first) <= START.as_millis() => start.push((first, number)),
                _ => later.push((u32::MAX - block.last.load(Relaxed), number)),
            }
        }
        start.sort_unstable();
        later.sort_unstable();
        let unused = |&number: &u32| self.blocks[number as usize].first.load(Relaxed) == 0;
        let used = start.into_iter().chain(later).map(|(_, number)| number);
        used.chain(self.before.iter().copied().filter(unused)).take(MOST_AHEAD).collect()
    }

    fn save_order(&self) -> io::Result<()> {
        let mut bytes = Vec::new();
        record(&mut bytes, KIND_ORDER, |out| {
            for block in self.order() {
                out.extend_from_slice(&block.to_le_bytes());
            }
        });
        let new = self.dir.join("order.new");
        std::fs::write(&new, bytes)?;
        std::fs::rename(new, self.dir.join("order.bin"))
    }

    /// The order the last run left, then the blocks it does not name.
    fn read_order(&self) -> Vec<u32> {
        let blocks = self.used_blocks();
        let bytes = std::fs::read(self.dir.join("order.bin")).unwrap_or_default();
        let saved = match read_record(&bytes) {
            Some((KIND_ORDER, contents, _)) => contents,
            _ => &[],
        };
        let mut named = vec![false; blocks as usize];
        let mut order = Vec::with_capacity(named.len());
        for block in saved.chunks_exact(4).filter_map(|block| word32(block, 0)).chain(0..blocks as u32) {
            if let Some(named) = named.get_mut(block as usize)
                && !std::mem::replace(named, true)
            {
                order.push(block);
            }
        }
        order
    }

    /// Reads the blocks to read ahead from the `from`th up to the `to`th.
    /// Returns how many bytes that was.
    fn read_ahead(&self, from: usize, to: usize) -> io::Result<u64> {
        let reader = self.reader()?;
        let mut blocks = self.before.get(from..to.min(self.before.len())).unwrap_or_default().to_vec();
        let mut bytes = 0;
        // Near ones as they lie on the disk.
        for some in blocks.chunks_mut(64) {
            some.sort_unstable();
            for &block in &*some {
                if self.ready(u64::from(block), &reader) {
                    bytes += BLOCK;
                }
                self.ahead_went(BLOCK);
            }
        }
        Ok(bytes)
    }

    /// The start's read ahead went `bytes` further: the textures bar shows
    /// it while there is more to read.
    fn ahead_went(&self, bytes: u64) {
        let done = self.ahead_done.fetch_add(bytes, Relaxed) + bytes;
        let of = self.ahead_of.load(Relaxed);
        if of > 0 {
            larp_gpu::loadbar::startup(done.min(of), of);
        }
    }

    /// The title asked for `block` first in this run: what came after it in
    /// `data.bin`, which an earlier run read right after it, is read ahead.
    fn follow(&self, block: u64) {
        if self.following.load(Relaxed) {
            self.enqueue(follow_on(block, self.used_blocks(), FOLLOW_BLOCKS));
        }
    }

    /// Queues those of `blocks` neither in memory nor queued yet, up to
    /// [`FOLLOW_QUEUE`] in all.
    fn enqueue(&self, blocks: Range<u64>) {
        let mut queue = locked(&self.follow_queue);
        let before = queue.len();
        for block in blocks {
            if queue.len() >= FOLLOW_QUEUE {
                break;
            }
            let at = block as usize;
            let (Some(entry), Some(bit)) = (self.blocks.get(at), self.follow_queued.get(at)) else {
                break;
            };
            if entry.state.load(Acquire) == GOOD || bit.swap(true, Relaxed) {
                continue;
            }
            queue.push_back(block);
        }
        if queue.len() > before {
            self.follow_wake.notify_one();
        }
    }

    /// Reads up to `most` of the queued blocks, while the budget lasts.
    /// Returns the bytes read. Only [`Kept::ready`]: nothing it reads is
    /// followed in turn.
    fn follow_some(&self, reader: &File, most: usize) -> u64 {
        let mut bytes = 0;
        for _ in 0..most {
            if self.follow_bytes.load(Relaxed) >= self.follow_budget.load(Relaxed) {
                break;
            }
            let Some(block) = locked(&self.follow_queue).pop_front() else { break };
            if let Some(bit) = self.follow_queued.get(block as usize) {
                bit.store(false, Relaxed);
            }
            let in_memory = self.blocks.get(block as usize).is_some_and(|b| b.state.load(Acquire) == GOOD);
            if !in_memory && self.ready(block, reader) {
                bytes += BLOCK;
                self.follow_bytes.fetch_add(BLOCK, Relaxed);
            }
        }
        bytes
    }

    /// The title waited for `block` (it was not in memory): noted in the
    /// cell the camera is in, if it is known.
    fn note_place(&self, block: u64) {
        if let Some(cell) = *locked(&self.here) {
            self.note_place_in(cell, block);
        }
    }

    fn note_place_in(&self, cell: Cell, block: u64) {
        if let Ok(block) = u32::try_from(block)
            && locked(&self.places).note(cell, block)
        {
            self.places_new.store(true, Relaxed);
        }
    }

    /// Queues for the follower the blocks the title waited for in `cells`,
    /// in their order, those not in memory nor queued yet, while `budget`
    /// lets them. Returns how many it queued.
    fn read_places(&self, cells: &[Cell], budget: &mut Budget, now_ms: u64) -> u64 {
        let blocks = locked(&self.places).blocks(cells);
        let mut queue = locked(&self.follow_queue);
        let mut queued = 0;
        for block in blocks.into_iter().map(u64::from) {
            let at = block as usize;
            let (Some(entry), Some(bit)) = (self.blocks.get(at), self.follow_queued.get(at)) else {
                continue;
            };
            if entry.state.load(Acquire) == GOOD || bit.load(Relaxed) {
                continue;
            }
            if queue.len() >= FOLLOW_QUEUE || !budget.take(now_ms, BLOCK) {
                break;
            }
            bit.store(true, Relaxed);
            queue.push_back(block);
            queued += 1;
        }
        drop(queue);
        if queued > 0 {
            self.place_bytes.fetch_add(queued * BLOCK, Relaxed);
            self.follow_wake.notify_one();
        }
        queued
    }

    /// Empties the follower's queue.
    fn clear_follow_queue(&self) {
        for block in locked(&self.follow_queue).drain(..) {
            if let Some(bit) = self.follow_queued.get(block as usize) {
                bit.store(false, Relaxed);
            }
        }
    }

    /// The places of `lugares.bin`, if it holds and belongs to this
    /// `data.bin`; none otherwise.
    fn read_places_file(&self) -> Places {
        let Ok(bytes) = std::fs::read(self.dir.join("lugares.bin")) else { return Places::default() };
        let data_len = locked(&self.files).data.metadata().map_or(0, |data| data.len());
        Places::decode(&bytes, data_len, self.used_blocks()).unwrap_or_default()
    }

    /// Writes the places to `lugares.bin`, through a file put in its place.
    fn save_places(&self) -> io::Result<()> {
        let data_len = locked(&self.files).data.metadata()?.len();
        let bytes = locked(&self.places).encode(data_len);
        let new = self.dir.join("lugares.bin.tmp");
        std::fs::write(&new, bytes)?;
        std::fs::rename(new, self.dir.join("lugares.bin"))
    }

    /// The title waits for the disk now.
    fn note_title_disk(&self) {
        self.last_title_disk.store((self.started.elapsed().as_millis() as u64).max(1), Relaxed);
    }

    /// As [`Kept::read_ahead`], but a block not in memory yet waits until
    /// [`may_read_ahead`] lets it: the title's reads go first.
    fn read_ahead_yielding(&self, from: usize, to: usize, yield_ms: u64, floor_ms: u64) -> io::Result<u64> {
        let reader = self.reader()?;
        let mut blocks = self.before.get(from..to.min(self.before.len())).unwrap_or_default().to_vec();
        let ms = || self.started.elapsed().as_millis() as u64;
        let mut ours = ms();
        let mut bytes = 0;
        for some in blocks.chunks_mut(64) {
            some.sort_unstable();
            for &block in &*some {
                let in_memory =
                    self.blocks.get(block as usize).is_some_and(|b| b.state.load(Acquire) == GOOD);
                while !in_memory
                    && yield_ms > 0
                    && !may_read_ahead(ms(), self.last_title_disk.load(Relaxed), ours, yield_ms, floor_ms)
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                if self.ready(u64::from(block), &reader) {
                    bytes += BLOCK;
                }
                self.ahead_went(BLOCK);
                if !in_memory {
                    ours = ms();
                }
            }
        }
        Ok(bytes)
    }

    /// A handle to read `data.bin` with.
    fn reader(&self) -> io::Result<File> {
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(self.dir.join("data.bin"))
    }

    /// The blocks in use.
    fn used_blocks(&self) -> u64 {
        self.blocks.iter().take_while(|block| block.pages.load(Relaxed) > 0).count() as u64
    }

    /// Logs the counts since the last time, if there are any.
    fn say(&self) {
        let taken = |count: &AtomicU64| count.swap(0, Relaxed);
        let counts = &self.counts;
        let (served, missed) = (taken(&counts.served), taken(&counts.missed));
        if served + missed == 0 {
            return;
        }
        tracing::info!(
            served,
            served_mb = taken(&counts.served_bytes) >> 20,
            missed,
            missed_mb = taken(&counts.missed_bytes) >> 20,
            blocks_read = taken(&counts.blocks_read),
            blocks_bad = taken(&counts.blocks_bad),
            read_mb = taken(&counts.read_bytes) >> 20,
            kept_mb = taken(&counts.kept_bytes) >> 20,
            waiting_mb = (self.wanted_pages.load(Relaxed) * PAGE) >> 20,
            mb = self.used_blocks(),
            followed_mb = self.follow_bytes.load(Relaxed) >> 20,
            place_mb = self.place_bytes.load(Relaxed) >> 20,
            places = locked(&self.places).cells(),
            "kept reads"
        );
    }
}

/// Whether a block may be read ahead now, `now_ms` from the start: the
/// title has left the disk alone `yield_ms` since `last_title_ms`, or our
/// last block, at `last_ours_ms`, was `floor_ms` ago.
fn may_read_ahead(now_ms: u64, last_title_ms: u64, last_ours_ms: u64, yield_ms: u64, floor_ms: u64) -> bool {
    now_ms.saturating_sub(last_title_ms) >= yield_ms || now_ms.saturating_sub(last_ours_ms) >= floor_ms
}

/// The parts of `block`, a bit each, that the bytes of `data.bin` from
/// `first` to `last` are in.
fn parts_of(block: u64, first: u64, last: u64) -> u32 {
    let start = block * BLOCK;
    let from = first.saturating_sub(start) / PART;
    let to = (last - start).min(BLOCK - 1) / PART;
    (ALL_PARTS >> (PARTS - 1 - to)) & (ALL_PARTS << from)
}

/// The blocks after `block`, `ahead` of them at most, short of `used`.
fn follow_on(block: u64, used: u64, ahead: u64) -> Range<u64> {
    let first = block.saturating_add(1).min(used);
    first..first.saturating_add(ahead).min(used)
}

/// Whether `VODKA_KEPT_FOLLOW` lets [`Kept::follow`] read ahead (only `1`).
fn following() -> bool {
    follow_setting(std::env::var("VODKA_KEPT_FOLLOW").ok().as_deref())
}

/// The share of the free memory the start reads ahead, its `1/n`th: as
/// `VODKA_KEPT_AHEAD_SHARE` says (1 to 8), else [`AHEAD_SHARE`].
fn ahead_share(value: Option<&str>) -> u64 {
    value.and_then(|v| v.trim().parse().ok()).filter(|n| (1..=8).contains(n)).unwrap_or(AHEAD_SHARE)
}

/// The zone's wave the textures bar shows, in bytes: none until reading by
/// place queues [`ZONE_BAR_FROM`] at once (and with it what was queued
/// before, `pending` in all), then grown by what it queues (`queued`), and
/// over once nothing is queued.
fn zone_wave(wave: Option<u64>, queued: u64, pending: u64) -> Option<u64> {
    match wave {
        None => (queued >= ZONE_BAR_FROM).then_some(queued.max(pending)),
        Some(_) if pending == 0 => None,
        Some(of) => Some((of + queued).max(pending)),
    }
}

/// Whether the value of `VODKA_KEPT_PLACES` leaves reading by place on: on
/// unless `0`.
fn places_setting(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim() != "0")
}

/// Whether the value of `VODKA_KEPT_FOLLOW` turns following on: off unless `1`.
fn follow_setting(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// `VODKA_KEPT_YIELD_MS`, else [`YIELD_MS`].
fn yield_ms() -> u64 {
    std::env::var("VODKA_KEPT_YIELD_MS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(YIELD_MS)
}

fn read_file(contents: &[u8], names: &mut Vec<(Name, Runs)>) -> Option<()> {
    let (id, size, time) = (word32(contents, 0)?, word64(contents, 4)?, word64(contents, 12)?);
    let path = std::str::from_utf8(contents.get(20..)?).ok()?;
    if id as usize != names.len() {
        return None;
    }
    names.push((Name { path: path.into(), size, time }, Runs::default()));
    Some(())
}

/// The most the store may grow to, with `used` bytes of it on a disk with
/// `free` more. What is there already stays, to the end of its last block.
fn cap_for(most: u64, used: u64, free: u64) -> u64 {
    most.min((used + free).saturating_sub(RESERVE).max(used.next_multiple_of(BLOCK)))
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// The kind of disk something is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Disk {
    /// One that seeks.
    Hard,
    /// One that seeks, behind OpenWinCache: what was read of it lately is on an
    /// SSD too, the rest is as far as ever. It shows a disk of its own, which
    /// does not tell whether it seeks.
    CachedHard,
    /// One that does not seek.
    Solid,
    /// It does not tell.
    Unknown,
}

impl Disk {
    fn seeks(self) -> bool {
        matches!(self, Disk::Hard | Disk::CachedHard)
    }
}

/// The kind of a disk that says whether it seeks, or gives these names.
fn disk_kind(seeks: Option<bool>, vendor: &str, product: &str) -> Disk {
    match seeks {
        Some(true) => Disk::Hard,
        Some(false) => Disk::Solid,
        None if vendor.trim() == "OWCACHE" || product.trim() == "OpenWinCacheDisk" => Disk::CachedHard,
        None => Disk::Unknown,
    }
}

/// Whether reads are kept, as `LARP_KEPT_READS` asks or by the title's disk.
fn wants_kept(asked: Option<&str>, disk: Disk) -> bool {
    match asked {
        Some("0") => false,
        Some("1") => true,
        _ => disk.seeks(),
    }
}

/// Whether a read of the title's brings in only its parts of a block
/// ([`PART`]), with the store on `disk`, as `VODKA_KEPT_PARTS` asks.
fn by_parts(asked: Option<&str>, disk: Disk) -> bool {
    match asked.map(str::trim) {
        Some("0") => false,
        Some("1") => true,
        _ => matches!(disk, Disk::CachedHard | Disk::Solid),
    }
}

/// The disk `path` is on.
fn disk_of(path: &Path) -> Disk {
    let Some(volume) = volume_of(path) else { return Disk::Unknown };
    let seeks = seeks(&volume);
    let (vendor, product) = if seeks.is_none() { names_of(&volume) } else { Default::default() };
    disk_kind(seeks, &vendor, &product)
}

/// The volume `path` is on, to ask it things.
fn volume_of(path: &Path) -> Option<std::fs::File> {
    use windows_sys::Win32::Storage::FileSystem::{GetVolumeNameForVolumeMountPointW, GetVolumePathNameW};
    if path.as_os_str().is_empty() {
        return None;
    }
    let path = wide(path);
    let mut mount = vec![0u16; path.len().max(260)];
    let mut volume = [0u16; 64];
    // SAFETY: NUL-terminated names, and room as told.
    let named = unsafe {
        GetVolumePathNameW(path.as_ptr(), mount.as_mut_ptr(), mount.len() as u32) != 0
            && GetVolumeNameForVolumeMountPointW(mount.as_ptr(), volume.as_mut_ptr(), volume.len() as u32) != 0
    };
    if !named {
        return None;
    }
    // With its last backslash it would be the volume's root folder.
    let end = volume.iter().position(|&c| c == 0)?.checked_sub(1)?;
    std::fs::OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(std::ffi::OsString::from_wide(&volume[..end]))
        .ok()
}

/// What the disk of `volume` says of `property`, as much as `answer` holds:
/// how many bytes; `None` if it does not answer.
fn ask(volume: &std::fs::File, property: i32, answer: &mut [u8]) -> Option<usize> {
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_PROPERTY_QUERY,
    };
    let query =
        STORAGE_PROPERTY_QUERY { PropertyId: property, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
    let mut n = 0;
    // SAFETY: an open handle, and both buffers are as long as told.
    let done = unsafe {
        DeviceIoControl(
            volume.as_raw_handle(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const query).cast(),
            size_of_val(&query) as u32,
            answer.as_mut_ptr().cast(),
            answer.len() as u32,
            &mut n,
            std::ptr::null_mut(),
        )
    };
    (done != 0).then_some((n as usize).min(answer.len()))
}

/// Whether the disk of `volume` seeks; `None` if it does not tell.
fn seeks(volume: &std::fs::File) -> Option<bool> {
    // A `DEVICE_SEEK_PENALTY_DESCRIPTOR`: two words, then the answer.
    let mut answer = [0u8; 12];
    let n = ask(volume, windows_sys::Win32::System::Ioctl::StorageDeviceSeekPenaltyProperty, &mut answer)?;
    (n == answer.len()).then_some(answer[8] != 0)
}

/// The maker's and the product's name that the disk of `volume` gives.
fn names_of(volume: &std::fs::File) -> (String, String) {
    let mut answer = [0u8; 1024];
    let Some(n) = ask(volume, windows_sys::Win32::System::Ioctl::StorageDeviceProperty, &mut answer) else {
        return Default::default();
    };
    // A `STORAGE_DEVICE_DESCRIPTOR`: where each name begins is in its fourth
    // and fifth words.
    (text_at(&answer[..n], 12), text_at(&answer[..n], 16))
}

/// The text that begins in `answer` where its word at `at` says; empty if that
/// is 0 (it has none) or past the end.
fn text_at(answer: &[u8], at: usize) -> String {
    let text = word32(answer, at).filter(|from| *from != 0).and_then(|from| answer.get(from as usize..)).unwrap_or(&[]);
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf8_lossy(&text[..end]).trim().to_string()
}

/// The bytes free on the disk `dir` is on.
fn free_space(dir: &Path) -> Option<u64> {
    let mut free = 0;
    // SAFETY: a NUL-terminated path and room for the answer.
    let done = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            wide(dir).as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (done != 0).then_some(free)
}

/// The memory no process uses (what the file cache may take).
fn free_memory() -> u64 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: plain data.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: its length is set.
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 { 0 } else { status.ullAvailPhys }
}

static KEPT: OnceLock<Kept> = OnceLock::new();
static SEEKS: OnceLock<bool> = OnceLock::new();

/// Whether the title's files are on a disk that seeks.
fn title_seeks() -> bool {
    SEEKS.get().copied().unwrap_or(false)
}

/// Opens the store in `dir` if the title, in folder `title`, is on a disk
/// that seeks, and begins to read ahead what the title will read.
pub fn open(dir: PathBuf, title: &Path) {
    let disk = disk_of(title);
    let slow = disk.seeks();
    let _ = SEEKS.set(slow);
    let asked = std::env::var("LARP_KEPT_READS").ok();
    let on = wants_kept(asked.as_deref(), disk);
    tracing::info!(?disk, asked = asked.as_deref().unwrap_or("nothing"), on, "kept reads: the title's disk");
    let kept = if on { open_store(dir) } else { None };
    if kept.is_none() && !slow {
        return;
    }
    let title = title.to_path_buf();
    let thread = |name: &str, run: Box<dyn FnOnce() + Send>| {
        if let Err(error) = std::thread::Builder::new().name(name.into()).spawn(run) {
            tracing::warn!(name, %error, "kept reads: a thread did not start");
        }
    };
    thread("larp-kept-ahead", Box::new(move || read_ahead(kept, &title)));
    if let Some(kept) = kept {
        thread("larp-kept-write", Box::new(move || write(kept)));
        let places = places_setting(std::env::var("VODKA_KEPT_PLACES").ok().as_deref());
        kept.places_on.store(places, Relaxed);
        if following() {
            kept.follow_budget.store(free_memory() / 3, Relaxed);
            kept.following.store(true, Relaxed);
        }
        if following() || places {
            thread("larp-kept-follow", Box::new(move || follow(kept)));
        }
        if places {
            thread("larp-kept-places", Box::new(move || read_by_place(kept)));
        }
    }
}

fn open_store(dir: PathBuf) -> Option<&'static Kept> {
    let dir = std::env::var_os("LARP_KEPT_READS_DIR").map_or(dir, PathBuf::from);
    let most: u64 = std::env::var("LARP_KEPT_READS_GB").ok().and_then(|gb| gb.parse().ok()).unwrap_or(DEFAULT_CAP_GB);
    let opened = std::fs::create_dir_all(&dir).and_then(|()| {
        let used = std::fs::metadata(dir.join("data.bin")).map_or(0, |data| data.len());
        Kept::open(&dir, cap_for(most.saturating_mul(1 << 30), used, free_space(&dir).unwrap_or(0)))
    });
    match opened {
        Ok(kept) => {
            let (disk, asked) = (disk_of(&dir), std::env::var("VODKA_KEPT_PARTS").ok());
            let parts = by_parts(asked.as_deref(), disk);
            kept.parts.store(parts, Relaxed);
            let (mb, cap_mb) = (kept.used_blocks(), (kept.cap * PAGE) >> 20);
            tracing::info!(dir = %dir.display(), mb, cap_mb, ?disk, parts, "kept reads: on");
            Some(KEPT.get_or_init(|| kept))
        }
        Err(error) => {
            tracing::warn!(dir = %dir.display(), %error, "kept reads: off, the store did not open");
            None
        }
    }
}

/// The thread that reads ahead: the start's blocks, then the one file the
/// title reads through itself ([`buffered`]), then the other blocks, as many
/// as a share of the memory free now holds ([`ahead_share`]), on the
/// textures bar while it goes.
fn read_ahead(kept: Option<&'static Kept>, title: &Path) {
    let began = Instant::now();
    let ms = || began.elapsed().as_millis() as u64;
    let share = ahead_share(std::env::var("VODKA_KEPT_AHEAD_SHARE").ok().as_deref());
    let most = (free_memory() / share / BLOCK) as usize;
    let shaders_path = title.join("shaders.rpf");
    let read_shaders = title_seeks() && buffered();
    if let Some(kept) = kept {
        let shaders = if read_shaders { std::fs::metadata(&shaders_path).map_or(0, |file| file.len()) } else { 0 };
        kept.ahead_of.store(most.min(kept.before.len()) as u64 * BLOCK + shaders, Relaxed);
    }
    let blocks = |from: usize, to: usize| {
        let Some(kept) = kept else { return 0 };
        kept.read_ahead(from, to).unwrap_or_else(|error| {
            tracing::warn!(%error, "kept reads: reading ahead failed");
            0
        })
    };
    let start = blocks(0, most.min(START_BLOCKS));
    let start_ms = ms();
    let shaders = if read_shaders { read_through(&shaders_path).unwrap_or(0) } else { 0 };
    if let Some(kept) = kept {
        kept.ahead_went(shaders);
    }
    let shaders_ms = ms() - start_ms;
    // After the start's, the title's own reads go first.
    let yielding = yield_ms();
    let rest = kept.map_or(0, |kept| {
        kept.read_ahead_yielding(START_BLOCKS, most, yielding, FLOOR_MS).unwrap_or_else(|error| {
            tracing::warn!(%error, "kept reads: reading ahead failed");
            0
        })
    });
    larp_gpu::loadbar::startup(0, 0);
    tracing::info!(
        share,
        start_mb = start >> 20,
        start_ms,
        shaders_mb = shaders >> 20,
        shaders_ms,
        rest_mb = rest >> 20,
        rest_ms = ms() - start_ms - shaders_ms,
        yield_ms = yielding,
        "kept reads: read ahead"
    );
}

/// The thread that reads what came after a block the title asked for first
/// ([`Kept::follow`]), a block at a time, giving the disk to the title's
/// reads first ([`may_read_ahead`]), until its budget is spent.
fn follow(kept: &'static Kept) {
    let Ok(reader) = kept.reader() else { return };
    let yielding = yield_ms();
    let ms = || kept.started.elapsed().as_millis() as u64;
    let mut ours = 0;
    loop {
        let waited = kept.follow_wake.wait_while(locked(&kept.follow_queue), |queue| queue.is_empty());
        drop(waited.unwrap_or_else(|e| e.into_inner()));
        while yielding > 0 && !may_read_ahead(ms(), kept.last_title_disk.load(Relaxed), ours, yielding, FLOOR_MS) {
            std::thread::sleep(Duration::from_millis(10));
        }
        if kept.follow_some(&reader, 1) > 0 {
            ours = ms();
        }
        if kept.follow_bytes.load(Relaxed) >= kept.follow_budget.load(Relaxed) {
            kept.following.store(false, Relaxed);
            kept.clear_follow_queue();
            tracing::info!(mb = kept.follow_bytes.load(Relaxed) >> 20, "kept reads: following stopped at its budget");
            if !kept.places_on.load(Relaxed) {
                return;
            }
            // Reading by place goes on, within its own budget.
            kept.follow_budget.store(u64::MAX, Relaxed);
        }
    }
}

/// The thread that reads by place: each second, where the camera is, and
/// the blocks the title waited for in the cells on its way, queued for the
/// follower ([`Kept::read_places`]).
fn read_by_place(kept: &'static Kept) {
    let mut budget = Budget::new(BUDGET_BYTES, BUDGET_MS);
    let mut before: Option<([f32; 2], Instant)> = None;
    let mut first = true;
    let mut wave = None;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let at = larp_gpu::dlssfg::camera_position().map(|[x, y, _]| [x, y]);
        *locked(&kept.here) = at.map(|[x, y]| cell_of(x, y));
        let queued = if let Some(here) = at {
            if std::mem::replace(&mut first, false) {
                let cell = cell_of(here[0], here[1]);
                tracing::info!(x = here[0], y = here[1], cell = ?cell, "kept reads: places on, first position");
            }
            let way = before.map(|(there, when)| (there, when.elapsed().as_secs_f32()));
            let cells = coming(here, way.map(|(there, _)| there), way.map_or(1.0, |(_, secs)| secs));
            let blocks = kept.read_places(&cells, &mut budget, kept.started.elapsed().as_millis() as u64);
            before = Some((here, Instant::now()));
            blocks * BLOCK
        } else {
            before = None;
            0
        };
        // The textures bar: the zone ahead, while what it queued is read.
        let pending = locked(&kept.follow_queue).len() as u64 * BLOCK;
        wave = zone_wave(wave, queued, pending);
        let (done, of) = wave.map_or((0, 0), |of| (of.saturating_sub(pending), of));
        larp_gpu::loadbar::zone(done, of);
    }
}

/// Reads a file from end to end, for Windows to have it in memory.
fn read_through(path: &Path) -> io::Result<u64> {
    let mut file = File::open(path)?;
    let mut bytes = vec![0; BLOCK as usize];
    let mut done = 0;
    loop {
        match io::Read::read(&mut file, &mut bytes)? {
            0 => return Ok(done),
            n => done += n as u64,
        }
    }
}

/// The writer: keeps the pages noted once the disk is calm, or they are
/// many, or have waited long; and every half minute says what to read ahead
/// in the next run (this one may end at any time).
fn write(kept: &'static Kept) {
    const CALM: Duration = Duration::from_millis(300);
    const LONG: Duration = Duration::from_secs(10);
    const MANY: u64 = (64 << 20) / PAGE;
    const EVERY: Duration = Duration::from_secs(30);
    let mut saved = Instant::now();
    let mut failed = false;
    let mut places_failed = false;
    loop {
        let waited = kept.wake.wait_timeout_while(locked(&kept.wanted), EVERY, |wanted| wanted.is_empty());
        drop(waited.unwrap_or_else(|e| e.into_inner()));
        let began = Instant::now();
        let calm = || kept.started.elapsed() > Duration::from_millis(kept.last_miss.load(Relaxed)) + CALM;
        while !calm() && kept.wanted_pages.load(Relaxed) < MANY && began.elapsed() < LONG {
            std::thread::sleep(Duration::from_millis(100));
        }
        if let Err(error) = kept.write_some(8 * BLOCK) {
            tracing::warn!(%error, "kept reads: a write failed; nothing more is kept in this run");
            kept.full.store(true, Relaxed);
        }
        if kept.full.load(Relaxed) {
            locked(&kept.wanted).clear();
            kept.wanted_pages.store(0, Relaxed);
        }
        if saved.elapsed() >= EVERY {
            if let Err(error) = kept.save_order()
                && !std::mem::replace(&mut failed, true)
            {
                tracing::warn!(%error, "kept reads: the order for the next run was not saved");
            }
            if kept.places_new.swap(false, Relaxed)
                && let Err(error) = kept.save_places()
                && !std::mem::replace(&mut places_failed, true)
            {
                tracing::warn!(%error, "kept reads: the places for the next run were not saved");
            }
            kept.say();
            saved = Instant::now();
        }
    }
}

/// Whether the title's own reads of its files go through Windows' cache.
///
/// It opens its archives to be read past it, as a console's disk is best
/// read, and then reads 876 MB of `shaders.rpf` in 105,000 reads of mostly
/// 4 KB: a minute of every start on a hard disk, whatever Windows had in
/// memory. `LARP_UNBUFFERED_READS=1`: as the title asks.
pub(crate) fn buffered() -> bool {
    static BUFFERED: OnceLock<bool> = OnceLock::new();
    *BUFFERED.get_or_init(|| std::env::var_os("LARP_UNBUFFERED_READS").is_none_or(|v| v != "1"))
}

/// The flags a file of the title's is opened with, for `access` and in
/// `disposition`: see [`buffered`].
pub(crate) fn open_flags(access: u32, disposition: u32, flags: u32) -> u32 {
    if buffered() { through_cache(access, disposition, flags) } else { flags }
}

/// `flags` without the one that keeps reads from Windows' cache, if the file
/// is there already, is only read, and each read is done when it returns.
fn through_cache(access: u32, disposition: u32, flags: u32) -> u32 {
    use windows_sys::Win32::Foundation::{GENERIC_ALL, GENERIC_WRITE};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_APPEND_DATA, FILE_FLAG_NO_BUFFERING, FILE_FLAG_OVERLAPPED, FILE_WRITE_DATA, OPEN_EXISTING,
    };
    let writes = access & (GENERIC_WRITE | GENERIC_ALL | FILE_WRITE_DATA | FILE_APPEND_DATA) != 0;
    if writes || disposition != OPEN_EXISTING || flags & FILE_FLAG_OVERLAPPED != 0 {
        return flags;
    }
    flags & !FILE_FLAG_NO_BUFFERING
}

/// The file the title opened for DirectStorage as `path`, if its reads are
/// kept.
pub(crate) fn source(path: &str, file: &File) -> Option<Arc<Source>> {
    let kept = KEPT.get()?;
    file.try_clone()
        .and_then(|file| kept.source(path, file))
        .inspect_err(|error| tracing::warn!(path, %error, "kept reads: a file's reads are not kept"))
        .ok()
}

/// Fills `out` with the bytes of `source` from `offset` on, if all are kept.
pub(crate) fn read(source: &Source, offset: u64, out: &mut [u8]) -> bool {
    thread_local! {
        static READER: std::cell::OnceCell<Option<File>> = const { std::cell::OnceCell::new() };
    }
    let Some(kept) = KEPT.get() else { return false };
    READER.with(|reader| match reader.get_or_init(|| kept.reader().ok()) {
        Some(reader) => kept.read(source, offset, out, reader),
        None => false,
    })
}

/// Before the title's file is read through `file` for a few bytes: brings
/// what lies around them into memory.
pub(crate) fn bring_around(source: &Source, offset: u64, len: usize, file: &File) {
    thread_local! {
        static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    if title_seeks()
        && let Some((from, len)) = source.around(offset, len as u64)
    {
        SCRATCH.with_borrow_mut(|scratch| {
            scratch.resize(len as usize, 0);
            // Only for the cache: what the title asked for is read, and
            // checked, after this.
            let _ = read_at(file, scratch, from);
        });
    }
}

/// The title's file was read for these bytes.
pub(crate) fn missed(source: &Arc<Source>, offset: u64, len: usize) {
    if let Some(kept) = KEPT.get() {
        kept.missed(source, offset, len as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("larp-kept-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }

        fn kept(&self) -> Kept {
            Kept::open(&self.0.join("kept"), 64 * BLOCK).unwrap()
        }

        /// A file of `len` bytes that repeat nowhere.
        fn file(&self, name: &str, len: usize) -> Vec<u8> {
            let mut x = len as u32 | 1;
            let bytes: Vec<u8> = (0..len)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    x as u8
                })
                .collect();
            std::fs::write(self.0.join(name), &bytes).unwrap();
            bytes
        }

        fn open(&self, name: &str) -> File {
            File::open(self.0.join(name)).unwrap()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Reads as the title would: from the store, or else from the file.
    /// Returns whether it was from the store.
    fn read(kept: &Kept, source: &Arc<Source>, offset: u64, len: usize, whole: &[u8]) -> bool {
        let mut out = vec![0; len];
        let served = kept.read(source, offset, &mut out, &kept.reader().unwrap());
        if served {
            assert!(out == whole[offset as usize..offset as usize + len], "other bytes: {offset} {len}");
        } else {
            kept.missed(source, offset, len as u64);
        }
        served
    }

    #[test]
    fn runs_join_only_where_both_files_go_on() {
        let mut runs = Runs::default();
        runs.add(10, Run { pages: 2, at: 100 });
        runs.add(12, Run { pages: 3, at: 102 });
        runs.add(15, Run { pages: 1, at: 200 });
        assert_eq!(runs.0.len(), 2);
        assert_eq!(runs.find(9), None);
        assert_eq!(runs.find(10), Some((100, 5)));
        assert_eq!(runs.find(14), Some((104, 1)));
        assert_eq!(runs.find(15), Some((200, 1)));
        assert_eq!(runs.find(16), None);
    }

    #[test]
    fn a_read_is_served_once_its_pages_are_kept() {
        let dir = Dir::new("served");
        let whole = dir.file("a.rpf", 300_000);
        let kept = dir.kept();
        let source = kept.source(r"G:\a.rpf", dir.open("a.rpf")).unwrap();
        assert!(!read(&kept, &source, 5_000, 16, &whole));
        assert!(!read(&kept, &source, 100_000, 70_000, &whole));
        assert!(kept.write_some(u64::MAX).unwrap() > 70_000);
        assert!(read(&kept, &source, 5_000, 16, &whole));
        assert!(read(&kept, &source, 100_000, 70_000, &whole));
        // Others of the same pages, and some of a page that is not kept.
        assert!(read(&kept, &source, 4_096, 4_096, &whole));
        assert!(!read(&kept, &source, 4_096, 4_097, &whole));
    }

    #[test]
    fn the_next_run_is_served_without_the_titles_file() {
        let dir = Dir::new("again");
        let whole = dir.file("a.rpf", 3 << 20);
        {
            let kept = dir.kept();
            let source = kept.source(r"G:\a.rpf", dir.open("a.rpf")).unwrap();
            for offset in [2_000_000, 0, 1_000_000, 2_004_096] {
                assert!(!read(&kept, &source, offset, 64 << 10, &whole));
            }
            kept.write_some(u64::MAX).unwrap();
        }
        let kept = dir.kept();
        let source = kept.source(r"g:\A.rpf", dir.open("a.rpf")).unwrap();
        for offset in [0, 1_000_000, 2_000_000, 2_004_096] {
            assert!(read(&kept, &source, offset, 64 << 10, &whole));
        }
        assert_eq!(kept.counts.missed.load(Relaxed), 0);
        // All of it in the order it was first read, so in one block.
        assert_eq!(kept.counts.blocks_read.load(Relaxed), 1);
    }

    #[test]
    fn the_end_of_a_file_that_is_no_whole_page_is_kept() {
        let dir = Dir::new("end");
        let whole = dir.file("a.rpf", 10_000);
        let kept = dir.kept();
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        assert!(!read(&kept, &source, 9_990, 10, &whole));
        kept.write_some(u64::MAX).unwrap();
        assert!(read(&kept, &source, 9_990, 10, &whole));
        // Past the end there is nothing to serve.
        let mut out = [0; 11];
        assert!(!kept.read(&source, 9_990, &mut out, &kept.reader().unwrap()));
    }

    #[test]
    fn a_page_is_kept_once() {
        let dir = Dir::new("once");
        let whole = dir.file("a.rpf", 1 << 20);
        let kept = dir.kept();
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        for _ in 0..3 {
            assert!(!read(&kept, &source, 0, 8_192, &whole));
            assert!(!read(&kept, &source, 4_096, 8_192, &whole));
        }
        assert_eq!(kept.write_some(u64::MAX).unwrap(), 3 * PAGE);
        assert_eq!(kept.write_some(u64::MAX).unwrap(), 0);
        // In another run too, where part of a read is there already.
        drop(source);
        drop(kept);
        let kept = dir.kept();
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        assert!(!read(&kept, &source, 8_192, 8_192, &whole));
        assert_eq!(kept.write_some(u64::MAX).unwrap(), PAGE);
        assert!(read(&kept, &source, 0, 16_384, &whole));
    }

    #[test]
    fn a_file_that_changed_is_read_anew() {
        let dir = Dir::new("changed");
        let whole = dir.file("a.rpf", 100_000);
        {
            let kept = dir.kept();
            let source = kept.source("a", dir.open("a.rpf")).unwrap();
            assert!(!read(&kept, &source, 0, 100_000, &whole));
            kept.write_some(u64::MAX).unwrap();
        }
        let whole = dir.file("a.rpf", 100_001);
        let kept = dir.kept();
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        assert!(!read(&kept, &source, 0, 100_000, &whole));
        kept.write_some(u64::MAX).unwrap();
        assert!(read(&kept, &source, 0, 100_000, &whole));
    }

    #[test]
    fn a_file_as_long_but_written_since_is_read_anew() {
        let dir = Dir::new("written");
        let whole = dir.file("a.rpf", 100_000);
        {
            let kept = dir.kept();
            let source = kept.source("a", dir.open("a.rpf")).unwrap();
            assert!(!read(&kept, &source, 0, 100_000, &whole));
            kept.write_some(u64::MAX).unwrap();
        }
        let other: Vec<u8> = whole.iter().map(|byte| !byte).collect();
        std::fs::write(dir.0.join("a.rpf"), &other).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(dir.0.join("a.rpf")).unwrap();
        file.set_modified(std::time::SystemTime::now() + Duration::from_secs(5)).unwrap();
        drop(file);
        let kept = dir.kept();
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        assert!(!read(&kept, &source, 0, 100_000, &other));
        kept.write_some(u64::MAX).unwrap();
        assert!(read(&kept, &source, 0, 100_000, &other));
    }

    #[test]
    fn what_a_run_adds_does_not_pass_for_what_was_there() {
        let dir = Dir::new("apart");
        let whole = dir.file("a.rpf", 1 << 20);
        {
            let kept = dir.kept();
            let source = kept.source("a", dir.open("a.rpf")).unwrap();
            assert!(!read(&kept, &source, 0, 12_288, &whole));
            kept.write_some(u64::MAX).unwrap();
        }
        let data = std::fs::OpenOptions::new().write(true).open(dir.0.join("kept/data.bin")).unwrap();
        data.seek_write(&[!whole[5_000]], 5_000).unwrap();
        drop(data);
        let kept = dir.kept();
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        assert!(!read(&kept, &source, 500_000, 4_096, &whole));
        kept.write_some(u64::MAX).unwrap();
        assert!(read(&kept, &source, 500_000, 4_096, &whole));
        // Its block was not read in this run yet, and does not hold.
        assert!(!read(&kept, &source, 4_096, 4_096, &whole));
    }

    #[test]
    fn a_block_whose_bytes_changed_is_not_served() {
        let dir = Dir::new("damaged");
        let whole = dir.file("a.rpf", 3 << 20);
        {
            let kept = dir.kept();
            let source = kept.source("a", dir.open("a.rpf")).unwrap();
            assert!(!read(&kept, &source, 0, 3 << 20, &whole));
            kept.write_some(u64::MAX).unwrap();
        }
        let data = std::fs::OpenOptions::new().write(true).open(dir.0.join("kept/data.bin")).unwrap();
        data.seek_write(&[!whole[(1 << 20) + 77]], (1 << 20) + 77).unwrap();
        drop(data);
        let kept = dir.kept();
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        assert!(read(&kept, &source, 0, 1 << 20, &whole));
        assert!(!read(&kept, &source, 1 << 20, 16, &whole));
        assert!(read(&kept, &source, 2 << 20, 1 << 20, &whole));
        assert_eq!(kept.counts.blocks_bad.load(Relaxed), 1);
    }

    #[test]
    fn a_torn_index_keeps_what_comes_before() {
        let dir = Dir::new("torn");
        let whole = dir.file("a.rpf", 1 << 20);
        {
            let kept = dir.kept();
            let source = kept.source("a", dir.open("a.rpf")).unwrap();
            for offset in [0, 500_000] {
                assert!(!read(&kept, &source, offset, 5_000, &whole));
                kept.write_some(u64::MAX).unwrap();
            }
        }
        // A record of two pages less its last bytes, then some of another's.
        let path = dir.0.join("kept/index.bin");
        let index = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        let whole_records = index.metadata().unwrap().len() - (5 + 20 + 2 * 4 + 4);
        index.set_len(whole_records + 34).unwrap();
        index.seek_write(&[9; 100], whole_records + 34).unwrap();
        drop(index);
        for mended in [false, true] {
            let kept = dir.kept();
            if !mended {
                assert_eq!(std::fs::metadata(&path).unwrap().len(), whole_records);
            }
            let source = kept.source("a", dir.open("a.rpf")).unwrap();
            assert!(read(&kept, &source, 0, 5_000, &whole));
            if !read(&kept, &source, 500_000, 5_000, &whole) {
                kept.write_some(u64::MAX).unwrap();
            }
            assert!(read(&kept, &source, 500_000, 5_000, &whole));
        }
    }

    #[test]
    fn files_of_another_kind_are_emptied() {
        let dir = Dir::new("other");
        std::fs::create_dir_all(dir.0.join("kept")).unwrap();
        std::fs::write(dir.0.join("kept/index.bin"), b"something else altogether").unwrap();
        std::fs::write(dir.0.join("kept/data.bin"), vec![7; 10_000]).unwrap();
        let whole = dir.file("a.rpf", 10_000);
        let kept = dir.kept();
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        assert!(!read(&kept, &source, 0, 10_000, &whole));
        kept.write_some(u64::MAX).unwrap();
        assert!(read(&kept, &source, 0, 10_000, &whole));
    }

    #[test]
    fn it_grows_to_its_cap_and_no_further() {
        let dir = Dir::new("cap");
        let whole = dir.file("a.rpf", 4 << 20);
        let kept = Kept::open(&dir.0.join("kept"), 2 * BLOCK).unwrap();
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        assert!(!read(&kept, &source, 0, 4 << 20, &whole));
        assert_eq!(kept.write_some(u64::MAX).unwrap(), 2 * BLOCK);
        assert!(read(&kept, &source, 0, 2 << 20, &whole));
        assert!(!read(&kept, &source, 2 << 20, 16, &whole));
        assert_eq!(kept.write_some(u64::MAX).unwrap(), 0);
        assert_eq!(std::fs::metadata(dir.0.join("kept/data.bin")).unwrap().len(), 2 * BLOCK);
    }

    #[test]
    fn a_small_read_brings_in_what_is_around_it_once() {
        let dir = Dir::new("around");
        dir.file("a.rpf", (1 << 20) + 5_000);
        let kept = dir.kept();
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        assert_eq!(source.around(130_000, 16), Some((0, 131_072)));
        assert_eq!(source.around(10, 4_096), None);
        // Over the edge of the next one: only that one is not there yet.
        assert_eq!(source.around(131_000, 200), Some((131_072, 131_072)));
        // Both at once.
        assert_eq!(source.around(393_000, 1_000), Some((262_144, 262_144)));
        // As far as the file goes.
        assert_eq!(source.around(1 << 20, 5_000), Some((1 << 20, 5_000)));
        assert_eq!(source.around((1 << 20) + 4_999, 2), None);
        // A long read has its own share of the disk's time already.
        assert_eq!(source.around(600_000, 200_000), None);
        assert_eq!(source.around(600_000, 0), None);
    }

    #[test]
    fn the_next_run_reads_ahead_what_this_one_read_first() {
        let dir = Dir::new("order");
        let mut kept = dir.kept();
        kept.before = vec![11, 3, 10];
        for (block, seconds) in [(5, 1), (3, 2), (9, 400), (2, 500), (5, 600), (7, 600)] {
            kept.touch(block, Duration::from_secs(seconds));
        }
        // The start in its order, then what was used last, then what only
        // the run before used.
        assert_eq!(kept.order(), [5, 3, 7, 2, 9, 11, 10]);
    }

    #[test]
    fn the_order_is_there_for_the_next_run() {
        let dir = Dir::new("ordered");
        let whole = dir.file("a.rpf", 3 << 20);
        {
            let kept = dir.kept();
            let source = kept.source("a", dir.open("a.rpf")).unwrap();
            assert!(!read(&kept, &source, 0, 3 << 20, &whole));
            kept.write_some(u64::MAX).unwrap();
        }
        {
            let kept = dir.kept();
            assert_eq!(kept.before, [0, 1, 2]);
            let source = kept.source("a", dir.open("a.rpf")).unwrap();
            assert!(read(&kept, &source, (2 << 20) + 5, 10, &whole));
            std::thread::sleep(Duration::from_millis(5));
            assert!(read(&kept, &source, 5, 10, &whole));
            kept.save_order().unwrap();
        }
        {
            let kept = dir.kept();
            assert_eq!(kept.before, [2, 0, 1]);
            kept.save_order().unwrap();
        }
        // One that does not hold is none: from the first block on.
        let path = dir.0.join("kept/order.bin");
        let mut bytes = std::fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(dir.kept().before, [0, 1, 2]);
    }

    #[test]
    fn what_was_read_ahead_is_not_read_again() {
        let dir = Dir::new("ahead");
        let whole = dir.file("a.rpf", 3 << 20);
        {
            let kept = dir.kept();
            let source = kept.source("a", dir.open("a.rpf")).unwrap();
            assert!(!read(&kept, &source, 0, 3 << 20, &whole));
            kept.write_some(u64::MAX).unwrap();
        }
        let kept = dir.kept();
        assert_eq!(kept.read_ahead(0, 2).unwrap(), 2 * BLOCK);
        assert_eq!(kept.read_ahead(7, 9).unwrap(), 0);
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        assert!(read(&kept, &source, 0, 2 << 20, &whole));
        assert_eq!(kept.counts.blocks_read.load(Relaxed), 2);
        assert!(read(&kept, &source, 2 << 20, 1 << 20, &whole));
        assert_eq!(kept.counts.blocks_read.load(Relaxed), 3);
    }

    /// [`four_blocks`], its reads by parts.
    fn four_blocks_by_parts(dir: &Dir) -> (Kept, Arc<Source>, Vec<u8>) {
        let (kept, source, whole) = four_blocks(dir);
        kept.following.store(false, Relaxed);
        kept.parts.store(true, Relaxed);
        (kept, source, whole)
    }

    #[test]
    fn a_read_by_parts_brings_in_only_its_own() {
        let dir = Dir::new("parts");
        let (kept, source, whole) = four_blocks_by_parts(&dir);
        let read_bytes = || kept.counts.read_bytes.load(Relaxed);
        assert!(read(&kept, &source, 5, 10, &whole));
        assert_eq!(read_bytes(), PART);
        // Another read of that part is served from memory, one past it is not.
        assert!(read(&kept, &source, PART - 10, 10, &whole));
        assert_eq!(read_bytes(), PART);
        assert!(read(&kept, &source, PART - 10, 11, &whole));
        assert_eq!(read_bytes(), 2 * PART);
    }

    #[test]
    fn a_read_by_parts_goes_on_into_the_next_block() {
        let dir = Dir::new("parts-across");
        let (kept, source, whole) = four_blocks_by_parts(&dir);
        // 100,000 bytes to each side of where a block ends: two parts of each.
        assert!(read(&kept, &source, BLOCK - 100_000, 200_000, &whole));
        assert_eq!(kept.counts.read_bytes.load(Relaxed), 4 * PART);
        // A read of a whole block and more is right too.
        assert!(read(&kept, &source, BLOCK / 2, 2 * BLOCK as usize, &whole));
    }

    #[test]
    fn a_part_that_does_not_hold_ends_its_block() {
        let dir = Dir::new("parts-damaged");
        let whole = {
            let (_, _, whole) = four_blocks(&dir);
            whole
        };
        let at = BLOCK + PART + 77;
        let data = std::fs::OpenOptions::new().write(true).open(dir.0.join("kept/data.bin")).unwrap();
        data.seek_write(&[!whole[at as usize]], at).unwrap();
        drop(data);
        let kept = dir.kept();
        kept.parts.store(true, Relaxed);
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        // The part before it holds; once the damage is seen, nothing of that
        // block is served, and the others are.
        assert!(read(&kept, &source, BLOCK, 16, &whole));
        assert!(!read(&kept, &source, BLOCK + PART, 16, &whole));
        assert!(!read(&kept, &source, BLOCK, 16, &whole));
        assert!(read(&kept, &source, 2 * BLOCK, 16, &whole));
        assert_eq!(kept.counts.blocks_bad.load(Relaxed), 1);
    }

    #[test]
    fn a_part_no_longer_in_memory_is_read_alone() {
        let dir = Dir::new("parts-cold");
        let (kept, source, whole) = four_blocks_by_parts(&dir);
        let read_bytes = || kept.counts.read_bytes.load(Relaxed);
        assert!(read(&kept, &source, 5, 10, &whole));
        kept.cold(5);
        assert!(read(&kept, &source, 5, 10, &whole));
        assert_eq!(read_bytes(), 2 * PART);
        // The same in a block that was read ahead whole.
        assert!(kept.ready(1, &kept.reader().unwrap()));
        assert_eq!(read_bytes(), 2 * PART + BLOCK);
        assert!(read(&kept, &source, BLOCK + 5, 10, &whole));
        assert_eq!(read_bytes(), 2 * PART + BLOCK);
        kept.cold(BLOCK + 5);
        assert!(read(&kept, &source, BLOCK + 5, 10, &whole));
        assert_eq!(read_bytes(), 3 * PART + BLOCK);
    }

    #[test]
    fn a_part_waited_for_is_noted_once() {
        let dir = Dir::new("parts-place");
        let (kept, source, whole) = four_blocks_by_parts(&dir);
        *locked(&kept.here) = Some((3, -2));
        assert!(read(&kept, &source, 2 * BLOCK, 10, &whole));
        assert!(kept.last_title_disk.load(Relaxed) > 0);
        kept.last_title_disk.store(0, Relaxed);
        assert!(read(&kept, &source, 2 * BLOCK + 50, 10, &whole));
        assert_eq!(kept.last_title_disk.load(Relaxed), 0);
        assert!(read(&kept, &source, 2 * BLOCK + PART, 10, &whole));
        assert!(kept.last_title_disk.load(Relaxed) > 0);
        assert_eq!(locked(&kept.places).blocks(&[(3, -2)]), vec![2]);
    }

    #[test]
    fn the_last_part_of_the_store_may_be_short() {
        let dir = Dir::new("parts-short");
        let whole = dir.file("a.rpf", 70_000);
        {
            let kept = dir.kept();
            let source = kept.source("a", dir.open("a.rpf")).unwrap();
            assert!(!read(&kept, &source, 0, 70_000, &whole));
            kept.write_some(u64::MAX).unwrap();
        }
        let kept = dir.kept();
        kept.parts.store(true, Relaxed);
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        assert!(read(&kept, &source, 69_990, 10, &whole));
        // Its 18 pages are a whole part and two pages.
        assert_eq!(kept.counts.read_bytes.load(Relaxed), 2 * PAGE);
        assert!(read(&kept, &source, 0, 70_000, &whole));
        assert_eq!(kept.counts.read_bytes.load(Relaxed), 18 * PAGE);
    }

    #[test]
    fn a_reads_parts_are_those_it_touches() {
        assert_eq!(parts_of(3, 3 * BLOCK, 3 * BLOCK), 1);
        assert_eq!(parts_of(3, 3 * BLOCK + PART - 1, 3 * BLOCK + PART), 0b11);
        assert_eq!(parts_of(3, 4 * BLOCK - 1, 4 * BLOCK - 1), 1 << (PARTS - 1));
        // What it has before and after the block is not this one's.
        assert_eq!(parts_of(3, 2 * BLOCK + 5, 3 * BLOCK + 5), 1);
        assert_eq!(parts_of(3, 3 * BLOCK + 14 * PART, 5 * BLOCK), 0b11 << 14);
        assert_eq!(parts_of(3, 0, 9 * BLOCK), ALL_PARTS);
    }

    #[test]
    fn whole_blocks_are_for_a_disk_that_seeks() {
        // A seek costs a hard disk as much as a megabyte. OpenWinCache gives
        // its SSD's blocks one at a time, all those of a megabyte while the
        // other reads wait (2026-12-22: 61 ms a read in the game, 0.7 without).
        assert!(!by_parts(None, Disk::Hard));
        assert!(!by_parts(None, Disk::Unknown));
        assert!(by_parts(None, Disk::CachedHard));
        assert!(by_parts(None, Disk::Solid));
        assert!(!by_parts(Some("0"), Disk::CachedHard));
        assert!(by_parts(Some(" 1 "), Disk::Hard));
    }

    #[test]
    fn the_title_first() {
        // Our last block was 100 ms ago. The title read the disk 50 ms ago:
        // not yet; 200 ms ago: yes.
        assert!(!may_read_ahead(1_000, 950, 900, 150, 1_000));
        assert!(may_read_ahead(1_000, 800, 900, 150, 1_000));
    }

    #[test]
    fn a_busy_title_still_gets_the_floor() {
        // Our last block was 1.1 s ago: one more, however busy the title.
        assert!(may_read_ahead(5_000, 4_990, 3_900, 150, 1_000));
        assert!(!may_read_ahead(5_000, 4_990, 4_500, 150, 1_000));
    }

    #[test]
    fn yielding_reads_what_the_plain_one_did() {
        let dir = Dir::new("yielding");
        let whole = dir.file("a.rpf", 3 << 20);
        {
            let kept = dir.kept();
            let source = kept.source("a", dir.open("a.rpf")).unwrap();
            assert!(!read(&kept, &source, 0, 3 << 20, &whole));
            kept.write_some(u64::MAX).unwrap();
        }
        let kept = dir.kept();
        assert_eq!(kept.read_ahead_yielding(0, 2, 0, 1_000).unwrap(), 2 * BLOCK);
        assert_eq!(kept.counts.blocks_read.load(Relaxed), 2);
    }

    #[test]
    fn a_title_read_from_disk_is_noted() {
        let dir = Dir::new("noted");
        let whole = dir.file("a.rpf", 2 << 20);
        {
            let kept = dir.kept();
            let source = kept.source("a", dir.open("a.rpf")).unwrap();
            assert!(!read(&kept, &source, 0, 2 << 20, &whole));
            kept.write_some(u64::MAX).unwrap();
        }
        let kept = dir.kept();
        assert_eq!(kept.last_title_disk.load(Relaxed), 0);
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        assert!(read(&kept, &source, 5, 10, &whole));
        assert!(kept.last_title_disk.load(Relaxed) > 0);
    }

    /// A store of four blocks (a file of 4 MB, read once), opened anew
    /// with the following on.
    fn four_blocks(dir: &Dir) -> (Kept, Arc<Source>, Vec<u8>) {
        let whole = dir.file("a.rpf", 4 << 20);
        {
            let kept = dir.kept();
            let source = kept.source("a", dir.open("a.rpf")).unwrap();
            assert!(!read(&kept, &source, 0, 4 << 20, &whole));
            kept.write_some(u64::MAX).unwrap();
        }
        let kept = dir.kept();
        kept.following.store(true, Relaxed);
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        (kept, source, whole)
    }

    fn queued(kept: &Kept) -> Vec<u64> {
        locked(&kept.follow_queue).iter().copied().collect()
    }

    #[test]
    fn following_is_off_unless_asked() {
        // A 67-min session (2026-12-15) read 6 GB ahead from the hard disk the title streams from,
        // with no gain shown: off until a measurement says otherwise.
        assert!(!follow_setting(None));
        assert!(!follow_setting(Some("0")));
        assert!(!follow_setting(Some("")));
        assert!(follow_setting(Some("1")));
        assert!(follow_setting(Some(" 1 ")));
    }

    #[test]
    fn follow_on_stops_at_the_end() {
        assert_eq!(follow_on(10, 100, 48), 11..59);
        assert_eq!(follow_on(90, 100, 48), 91..100);
        assert!(follow_on(99, 100, 48).is_empty());
    }

    #[test]
    fn a_first_title_read_queues_what_came_after() {
        let dir = Dir::new("follow");
        let (kept, source, whole) = four_blocks(&dir);
        assert!(read(&kept, &source, 5, 10, &whole));
        assert_eq!(queued(&kept), [1, 2, 3]);
        // The same block again queues nothing more.
        assert!(read(&kept, &source, 50, 10, &whole));
        assert_eq!(queued(&kept), [1, 2, 3]);
    }

    #[test]
    fn good_blocks_are_not_followed() {
        let dir = Dir::new("good");
        let (kept, source, whole) = four_blocks(&dir);
        assert!(kept.ready(1, &kept.reader().unwrap()));
        assert!(read(&kept, &source, 5, 10, &whole));
        assert_eq!(queued(&kept), [2, 3]);
    }

    #[test]
    fn the_follower_does_not_follow_itself() {
        let dir = Dir::new("itself");
        let (kept, source, whole) = four_blocks(&dir);
        assert!(read(&kept, &source, 5, 10, &whole));
        assert_eq!(kept.follow_some(&kept.reader().unwrap(), 10), 3 * BLOCK);
        assert!(queued(&kept).is_empty());
        assert_eq!(kept.counts.blocks_read.load(Relaxed), 4);
        // What it read is served from memory, and queues nothing.
        assert!(read(&kept, &source, (3 << 20) + 5, 10, &whole));
        assert!(queued(&kept).is_empty());
    }

    #[test]
    fn nothing_is_followed_while_it_is_off() {
        let dir = Dir::new("off");
        let (kept, source, whole) = four_blocks(&dir);
        kept.following.store(false, Relaxed);
        assert!(read(&kept, &source, 5, 10, &whole));
        assert!(queued(&kept).is_empty());
    }

    #[test]
    fn the_queue_has_a_cap() {
        let dir = Dir::new("queue-cap");
        let kept = Kept::open(&dir.0.join("big"), (FOLLOW_QUEUE as u64 + 100) * BLOCK).unwrap();
        kept.following.store(true, Relaxed);
        kept.enqueue(0..FOLLOW_QUEUE as u64 + 10);
        assert_eq!(queued(&kept).len(), FOLLOW_QUEUE);
    }

    #[test]
    fn the_follower_stops_at_its_budget() {
        let dir = Dir::new("budget");
        let (kept, source, whole) = four_blocks(&dir);
        kept.follow_budget.store(BLOCK, Relaxed);
        assert!(read(&kept, &source, 5, 10, &whole));
        assert_eq!(kept.follow_some(&kept.reader().unwrap(), 10), BLOCK);
        assert_eq!(kept.follow_some(&kept.reader().unwrap(), 10), 0);
    }

    #[test]
    fn openwincache_counts_as_a_hard_disk() {
        assert_eq!(disk_kind(None, "OWCACHE ", "OpenWinCacheDisk"), Disk::CachedHard);
        assert!(wants_kept(None, Disk::CachedHard));
        assert_eq!(disk_kind(None, "", ""), Disk::Unknown);
        assert!(!wants_kept(None, Disk::Unknown));
    }

    #[test]
    fn a_plain_ssd_still_needs_no_kept_reads() {
        assert_eq!(disk_kind(Some(false), "", ""), Disk::Solid);
        assert!(!wants_kept(None, Disk::Solid));
    }

    #[test]
    fn an_answer_of_the_disk_wins() {
        assert_eq!(disk_kind(Some(true), "OWCACHE", "OpenWinCacheDisk"), Disk::Hard);
        assert_eq!(disk_kind(Some(false), "OWCACHE", "OpenWinCacheDisk"), Disk::Solid);
    }

    #[test]
    fn asking_by_name_still_decides() {
        assert!(!wants_kept(Some("0"), Disk::Hard));
        assert!(wants_kept(Some("1"), Disk::Solid));
        assert!(wants_kept(Some(""), Disk::Hard));
    }

    #[test]
    fn the_names_a_disk_gives_are_read_where_it_says() {
        let mut answer = vec![b'x'; 40];
        answer[12..16].copy_from_slice(&40u32.to_le_bytes());
        answer[16..20].copy_from_slice(&50u32.to_le_bytes());
        answer[20..24].fill(0);
        answer.extend(b"OWCACHE \0\0");
        answer.extend(b"OpenWinCacheDisk\0");
        assert_eq!(text_at(&answer, 12), "OWCACHE");
        assert_eq!(text_at(&answer, 16), "OpenWinCacheDisk");
        // It gives none, or one past the end of what it answered.
        assert_eq!(text_at(&answer, 20), "");
        answer[20..24].copy_from_slice(&9999u32.to_le_bytes());
        assert_eq!(text_at(&answer, 20), "");
        assert_eq!(text_at(&answer[..8], 12), "");
    }

    #[test]
    fn a_disk_tells_whether_it_seeks() {
        let dir = Dir::new("seeks");
        assert_ne!(disk_of(&dir.0), Disk::Unknown);
        assert_eq!(disk_of(&dir.0.join("not there")), disk_of(&dir.0));
        assert_eq!(disk_of(Path::new("")), Disk::Unknown);
    }

    #[test]
    fn the_cap_leaves_the_disk_room() {
        const GB: u64 = 1 << 30;
        assert_eq!(cap_for(16 * GB, 0, 200 * GB), 16 * GB);
        // What is there already stays in use.
        assert_eq!(cap_for(16 * GB, 2 * GB, 5 * GB), 2 * GB);
        assert_eq!(cap_for(16 * GB, 2 * GB, 11 * GB), 2 * GB + 11 * GB - RESERVE);
        assert_eq!(cap_for(GB, 2 * GB, 200 * GB), GB);
        // The last block too, which is seldom whole.
        assert_eq!(cap_for(16 * GB, 2 * GB + 5 * PAGE, 5 * GB), 2 * GB + BLOCK);
    }

    #[test]
    fn only_reads_done_at_once_go_through_the_cache() {
        const READ: u32 = 0x8000_0000;
        const WRITE: u32 = 0x4000_0000;
        const CREATE_ALWAYS: u32 = 2;
        const OPEN_EXISTING: u32 = 3;
        const OVERLAPPED: u32 = 0x4000_0000;
        const UNBUFFERED: u32 = 0x2000_0000;
        const RANDOM: u32 = 0x1000_0000;
        assert_eq!(through_cache(READ, OPEN_EXISTING, UNBUFFERED), 0);
        assert_eq!(through_cache(READ, OPEN_EXISTING, UNBUFFERED | RANDOM), RANDOM);
        assert_eq!(through_cache(READ, OPEN_EXISTING, 0x80), 0x80);
        for (access, disposition, flags) in [
            (READ | WRITE, OPEN_EXISTING, UNBUFFERED),
            (READ, CREATE_ALWAYS, UNBUFFERED),
            (READ, OPEN_EXISTING, UNBUFFERED | OVERLAPPED),
        ] {
            assert_eq!(through_cache(access, disposition, flags), flags);
        }
    }

    #[test]
    fn a_second_engine_does_without() {
        let dir = Dir::new("second");
        let _first = dir.kept();
        assert!(Kept::open(&dir.0.join("kept"), 64 * BLOCK).is_err());
    }

    #[test]
    fn the_start_reads_half_the_free_memory_unless_told() {
        assert_eq!(ahead_share(None), 2);
        assert_eq!(ahead_share(Some("3")), 3);
        assert_eq!(ahead_share(Some(" 1 ")), 1);
        assert_eq!(ahead_share(Some("8")), 8);
        for wrong in ["0", "x", "9", ""] {
            assert_eq!(ahead_share(Some(wrong)), 2, "{wrong:?}");
        }
    }

    #[test]
    fn a_zone_bar_starts_at_16_mb() {
        assert_eq!(zone_wave(None, 8 << 20, 8 << 20), None);
        assert_eq!(zone_wave(None, 20 << 20, 20 << 20), Some(20 << 20));
        // What was queued before counts in the wave.
        assert_eq!(zone_wave(None, 16 << 20, 22 << 20), Some(22 << 20));
    }

    #[test]
    fn a_zone_bar_grows_and_ends() {
        assert_eq!(zone_wave(Some(20 << 20), 4 << 20, 10 << 20), Some(24 << 20));
        assert_eq!(zone_wave(Some(24 << 20), 0, 0), None);
    }

    #[test]
    fn reading_ahead_counts_for_the_bar() {
        let dir = Dir::new("ahead-bar");
        let (kept, _source, _whole) = four_blocks(&dir);
        kept.ahead_of.store(4 * BLOCK, Relaxed);
        kept.read_ahead(0, 2).unwrap();
        assert_eq!(kept.ahead_done.load(Relaxed), 2 * BLOCK);
        kept.read_ahead_yielding(2, 4, 0, FLOOR_MS).unwrap();
        assert_eq!(kept.ahead_done.load(Relaxed), 4 * BLOCK);
    }

    #[test]
    fn places_are_on_unless_turned_off() {
        assert!(places_setting(None));
        assert!(places_setting(Some("1")));
        assert!(!places_setting(Some("0")));
    }

    #[test]
    fn a_block_read_from_disk_is_noted_where_the_camera_was() {
        let dir = Dir::new("place-note");
        let (kept, source, _) = four_blocks(&dir);
        *locked(&kept.here) = Some((3, -2));
        let reader = kept.reader().unwrap();
        assert!(kept.find(&source, 2 << 20, 4096, &reader).is_some());
        assert_eq!(locked(&kept.places).blocks(&[(3, -2)]), vec![2]);
    }

    #[test]
    fn no_camera_no_places() {
        let dir = Dir::new("place-none");
        let (kept, source, _) = four_blocks(&dir);
        let reader = kept.reader().unwrap();
        assert!(kept.find(&source, 2 << 20, 4096, &reader).is_some());
        assert_eq!(locked(&kept.places).cells(), 0);
    }

    #[test]
    fn going_to_a_place_queues_its_blocks() {
        let dir = Dir::new("place-go");
        let (kept, _, _) = four_blocks(&dir);
        locked(&kept.places).note((1, 0), 3);
        locked(&kept.places).note((1, 0), 1);
        let mut budget = Budget::new(BUDGET_BYTES, BUDGET_MS);
        assert_eq!(kept.read_places(&[(0, 0), (1, 0)], &mut budget, 1_000), 2);
        assert_eq!(queued(&kept), vec![3, 1]);
    }

    #[test]
    fn cells_in_memory_cost_nothing() {
        let dir = Dir::new("place-free");
        let (kept, _, _) = four_blocks(&dir);
        let reader = kept.reader().unwrap();
        assert!(kept.ready(3, &reader));
        locked(&kept.places).note((1, 0), 3);
        let mut budget = Budget::new(1 << 20, BUDGET_MS);
        assert_eq!(kept.read_places(&[(1, 0)], &mut budget, 1_000), 0);
        assert!(budget.take(1_000, 1 << 20));
    }

    #[test]
    fn places_stay_within_their_budget() {
        let dir = Dir::new("place-budget");
        let (kept, _, _) = four_blocks(&dir);
        for block in 0..4 {
            locked(&kept.places).note((0, 0), block);
        }
        let mut budget = Budget::new(2 << 20, BUDGET_MS);
        assert_eq!(kept.read_places(&[(0, 0)], &mut budget, 1_000), 2);
    }

    #[test]
    fn places_are_there_next_run() {
        let dir = Dir::new("place-save");
        {
            let (kept, _, _) = four_blocks(&dir);
            locked(&kept.places).note((5, 5), 2);
            kept.save_places().unwrap();
        }
        let kept = dir.kept();
        assert_eq!(locked(&kept.places).blocks(&[(5, 5)]), vec![2]);
    }

    #[test]
    fn pages_kept_for_the_first_time_are_noted_where_the_camera_was() {
        let dir = Dir::new("place-miss");
        let whole = dir.file("a.rpf", 2 << 20);
        let kept = dir.kept();
        *locked(&kept.here) = Some((1, 1));
        let source = kept.source("a", dir.open("a.rpf")).unwrap();
        assert!(!read(&kept, &source, 0, 2 << 20, &whole));
        kept.write_some(u64::MAX).unwrap();
        assert_eq!(locked(&kept.places).blocks(&[(1, 1)]), vec![0, 1]);
    }
}
