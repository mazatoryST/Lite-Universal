//! Reading ahead by place, for [`super::keptreads`]: the title's world in
//! square cells, which blocks of `data.bin` the title waited for in each,
//! and which cells come next on the way the camera goes.

use std::collections::{HashMap, HashSet, VecDeque};

use super::keptreads::crc32;

/// A square of the title's world, [`CELL_M`] on a side: (x, y).
pub(crate) type Cell = (i32, i32);

/// A cell's side, in metres.
pub(crate) const CELL_M: f32 = 150.0;
/// The most blocks a cell keeps.
pub(crate) const PER_CELL: usize = 384;
/// How far ahead the way is read: as far as the camera goes in this many
/// seconds, going as it goes now (4.0: 8).
pub(crate) const LOOK_S: f32 = 12.0;
/// What reading by place may read: `BUDGET_BYTES` in any `BUDGET_MS`
/// (4.0: 64 MB).
pub(crate) const BUDGET_BYTES: u64 = 128 << 20;
pub(crate) const BUDGET_MS: u64 = 10_000;
/// Faster than this, in metres a second, is a jump (a teleport, a load),
/// not a way to go.
const FASTEST: f32 = 120.0;
/// The most cells read ahead (4.0: 4).
const MOST_AHEAD: usize = 6;
const MAGIC: &[u8; 16] = b"hyper30x places1";

/// The cell a point of the world is in.
pub(crate) fn cell_of(x: f32, y: f32) -> Cell {
    ((x / CELL_M).floor() as i32, (y / CELL_M).floor() as i32)
}

/// The cells to read for, nearest the camera first: the one it is in
/// (`here`), those ahead on its way from `before`, `secs` ago, and the
/// cells around it.
pub(crate) fn coming(here: [f32; 2], before: Option<[f32; 2]>, secs: f32) -> Vec<Cell> {
    let at = cell_of(here[0], here[1]);
    let mut cells = vec![at];
    if let Some(before) = before
        && secs > 0.0
    {
        let way = [(here[0] - before[0]) / secs, (here[1] - before[1]) / secs];
        let speed = way[0].hypot(way[1]);
        if speed > 0.0 && speed <= FASTEST {
            let reach = speed * LOOK_S;
            let mut far = CELL_M / 2.0;
            let mut ahead = 0;
            loop {
                let d = far.min(reach) / speed;
                let cell = cell_of(here[0] + way[0] * d, here[1] + way[1] * d);
                if !cells.contains(&cell) {
                    if ahead == MOST_AHEAD {
                        break;
                    }
                    cells.push(cell);
                    ahead += 1;
                }
                if far >= reach {
                    break;
                }
                far += CELL_M / 2.0;
            }
        }
    }
    for dy in -1..=1 {
        for dx in -1..=1 {
            let cell = (at.0 + dx, at.1 + dy);
            if !cells.contains(&cell) {
                cells.push(cell);
            }
        }
    }
    cells
}

/// Which blocks of `data.bin` the title waited for in each cell, in the
/// order it did.
#[derive(Default)]
pub(crate) struct Places {
    cells: HashMap<Cell, Vec<u32>>,
}

impl Places {
    /// Notes that the title waited for `block` in `cell`. Whether it is new
    /// there (a cell keeps [`PER_CELL`] at most).
    pub(crate) fn note(&mut self, cell: Cell, block: u32) -> bool {
        let blocks = self.cells.entry(cell).or_default();
        if blocks.len() >= PER_CELL || blocks.contains(&block) {
            return false;
        }
        blocks.push(block);
        true
    }

    /// The blocks of `cells`, in their order, each once.
    pub(crate) fn blocks(&self, cells: &[Cell]) -> Vec<u32> {
        let mut seen = HashSet::new();
        cells.iter().filter_map(|cell| self.cells.get(cell)).flatten().copied().filter(|&b| seen.insert(b)).collect()
    }

    /// How many cells have blocks.
    pub(crate) fn cells(&self) -> usize {
        self.cells.len()
    }

    /// The places file for a `data.bin` `data_len` bytes long: the magic,
    /// that length, the cells (x, y, count, blocks) and the CRC-32 of all.
    pub(crate) fn encode(&self, data_len: u64) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend(data_len.to_le_bytes());
        out.extend((self.cells.len() as u32).to_le_bytes());
        let mut cells: Vec<_> = self.cells.iter().collect();
        cells.sort_unstable_by_key(|&(&cell, _)| cell);
        for (&(x, y), blocks) in cells {
            out.extend(x.to_le_bytes());
            out.extend(y.to_le_bytes());
            out.extend((blocks.len() as u32).to_le_bytes());
            blocks.iter().for_each(|block| out.extend(block.to_le_bytes()));
        }
        let crc = crc32(&out);
        out.extend(crc.to_le_bytes());
        out
    }

    /// The places of a file [`Places::encode`] made, for a `data.bin` now
    /// `data_len` bytes long with `used_blocks` in use: none if the file is
    /// damaged or `data.bin` was made again since (it is shorter); blocks
    /// past those in use are left out.
    pub(crate) fn decode(bytes: &[u8], data_len: u64, used_blocks: u64) -> Option<Places> {
        let (body, crc) = bytes.split_last_chunk::<4>()?;
        if body.get(..MAGIC.len())? != MAGIC || crc32(body) != u32::from_le_bytes(*crc) {
            return None;
        }
        let mut rest = &body[MAGIC.len()..];
        let mut word = |n: usize| {
            let (head, tail) = rest.split_at_checked(n)?;
            rest = tail;
            Some(head.iter().rev().fold(0u64, |v, &b| v << 8 | u64::from(b)))
        };
        if word(8)? > data_len {
            return None;
        }
        let mut places = Places::default();
        for _ in 0..word(4)? {
            let cell = (word(4)? as u32 as i32, word(4)? as u32 as i32);
            let count = word(4)? as usize;
            if count > PER_CELL {
                return None;
            }
            for _ in 0..count {
                let block = word(4)? as u32;
                if u64::from(block) < used_blocks {
                    places.note(cell, block);
                }
            }
        }
        word(1).is_none().then_some(places)
    }
}

/// What may be read in a window of time: at most `most` bytes in any
/// `window_ms`.
pub(crate) struct Budget {
    most: u64,
    window_ms: u64,
    spent: VecDeque<(u64, u64)>,
    sum: u64,
}

impl Budget {
    pub(crate) fn new(most: u64, window_ms: u64) -> Budget {
        Budget { most, window_ms, spent: VecDeque::new(), sum: 0 }
    }

    /// Takes `bytes` at `now_ms`, if the window has room for them.
    pub(crate) fn take(&mut self, now_ms: u64, bytes: u64) -> bool {
        while let Some(&(at, spent)) = self.spent.front()
            && now_ms.saturating_sub(at) >= self.window_ms
        {
            self.spent.pop_front();
            self.sum -= spent;
        }
        if self.sum + bytes > self.most {
            return false;
        }
        self.spent.push_back((now_ms, bytes));
        self.sum += bytes;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_are_150_m() {
        assert_eq!(cell_of(-5347.4, 3577.4), (-36, 23));
        assert_eq!(cell_of(0.0, 149.9), (0, 0));
        assert_eq!(cell_of(150.0, -0.1), (1, -1));
    }

    #[test]
    fn standing_still_reads_the_cell_and_its_neighbours() {
        let cells = coming([75.0, 75.0], Some([75.0, 75.0]), 1.0);
        assert_eq!(cells[0], (0, 0));
        assert_eq!(cells.len(), 9);
    }

    #[test]
    fn a_car_going_east_reads_what_is_ahead_first() {
        // 30 m/s for 12 s: 360 m ahead, still two cells.
        let cells = coming([75.0, 75.0], Some([45.0, 75.0]), 1.0);
        assert_eq!(&cells[..3], &[(0, 0), (1, 0), (2, 0)]);
        assert_eq!(cells.len(), 10);
    }

    #[test]
    fn a_fast_car_reads_twelve_seconds_ahead() {
        // 60 m/s for 12 s: 720 m ahead, five cells.
        let cells = coming([75.0, 75.0], Some([15.0, 75.0]), 1.0);
        assert_eq!(&cells[..6], &[(0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0)]);
        assert_eq!(cells.len(), 13);
    }

    #[test]
    fn the_most_cells_ahead_are_six() {
        let cells = coming([75.0, 75.0], Some([-25.0, 75.0]), 1.0);
        assert_eq!(&cells[..7], &[(0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0), (6, 0)]);
        assert_eq!(cells.len(), 14);
    }

    #[test]
    fn a_jump_reads_no_cells_ahead() {
        // 5 km in a second is a teleport, not a drive.
        let cells = coming([75.0, 75.0], Some([-4925.0, 75.0]), 1.0);
        assert_eq!(cells.len(), 9);
    }

    #[test]
    fn a_cell_keeps_384_blocks_at_most_and_no_repeats() {
        let mut places = Places::default();
        assert!(places.note((0, 0), 7));
        assert!(!places.note((0, 0), 7));
        for block in 0..1000 {
            places.note((1, 1), block);
        }
        assert_eq!(places.blocks(&[(1, 1)]).len(), 384);
    }

    #[test]
    fn blocks_come_in_the_cells_order_once() {
        let mut places = Places::default();
        places.note((1, 0), 5);
        places.note((0, 0), 3);
        places.note((1, 0), 3);
        assert_eq!(places.blocks(&[(0, 0), (1, 0)]), vec![3, 5]);
    }

    #[test]
    fn the_budget_is_128_mb_each_10_s() {
        let mut budget = Budget::new(BUDGET_BYTES, BUDGET_MS);
        for _ in 0..128 {
            assert!(budget.take(1_000, 1 << 20));
        }
        assert!(!budget.take(1_000, 1 << 20));
        assert!(budget.take(11_001, 1 << 20));
    }

    #[test]
    fn places_survive_a_save() {
        let mut places = Places::default();
        places.note((-36, 23), 10);
        places.note((2, 0), 11);
        let bytes = places.encode(64 << 20);
        let back = Places::decode(&bytes, 64 << 20, 64).unwrap();
        assert_eq!(back.blocks(&[(-36, 23), (2, 0)]), vec![10, 11]);
    }

    #[test]
    fn a_damaged_places_file_is_ignored() {
        let mut places = Places::default();
        places.note((0, 0), 1);
        let mut bytes = places.encode(1 << 20);
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        assert!(Places::decode(&bytes, 1 << 20, 64).is_none());
        assert!(Places::decode(b"nonsense", 1 << 20, 64).is_none());
    }

    #[test]
    fn places_of_a_rebuilt_store_are_dropped() {
        let mut places = Places::default();
        places.note((0, 0), 1);
        places.note((0, 0), 90);
        let bytes = places.encode(100 << 20);
        // data.bin got shorter: made again.
        assert!(Places::decode(&bytes, 50 << 20, 50).is_none());
        // Block 90 is past the blocks in use.
        let back = Places::decode(&bytes, 100 << 20, 50).unwrap();
        assert_eq!(back.blocks(&[(0, 0)]), vec![1]);
    }
}
