//! More room for the constants of the title's shaders (Series 1.0.2.1).
//!
//! Every object that streams in takes the constants of its shaders from one heap (allocator title+0xF9F00), 18 MiB in
//! units of 16 bytes with a bit for each. With no run of free units left the title does not fail: it marks the whole
//! heap used, one locked write a unit, gives out the 16 bytes ahead of the heap, and no caller looks. The picture then
//! freezes for seconds at a time until the run ends.
//!
//! The heap lies in one memory region with the pool of draw records behind it ([`crate::record_room`]), and the rest of
//! that region stays unused. Where the title makes the heap it gets that rest here, but for what the pool needs at its
//! most: half as much room again, with no memory added. The title makes the bitmap for the size it is told, and puts
//! the pool behind the heap by the size it finds written down.
//!
//! When even that is full, the [`SPARE`] bytes behind the heap, which no bit stands for, are every block that finds no
//! room. The objects that share them can look wrong until they stream in again; the run goes on.
//!
//! PengVIn found what a full heap does and described the allocator (its `constant_heap.rs`, GPL-3.0-or-later). It gives
//! the heap an overflow behind the title's regions, where the card's copy of them ends here.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use larp_game::hooks::{CallSite, Function, RecordRoom};
use larp_loader::DetourError;

/// The build the offsets are for.
const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
/// Where the title makes the heap: `make(first byte, bytes)`. It has just written the bytes down (u64), and reads them
/// back behind the call to place the pool.
const MAKE: usize = 0x5AC_F0E0;
const CALL: CallSite = CallSite { rva: 0xCC_8863, bytes: [0xE8, 0x78, 0x68, 0xE0, 0x04] };
const BYTES: usize = 0x77A_E388;
/// The allocator's two dead ends: no run after its second look (`mov r8d,-1; mov r14d,r15d`), and no free unit at all
/// (`mov r14d,-1; jmp`, with -1 in r8d; `mov r14d,r8d` and the same jump are next).
const NO_RUN: Function =
    Function { rva: 0xF_A018, entry: &[0x41, 0xB8, 0xFF, 0xFF, 0xFF, 0xFF, 0x45, 0x89, 0xFE], rip_relative: &[] };
const NO_UNIT: Function =
    Function { rva: 0xF_9FE9, entry: &[0x41, 0xBE, 0xFF, 0xFF, 0xFF, 0xFF, 0xEB, 0x14], rip_relative: &[] };
/// Its last lines: `mov [rcx],rax; mov qword [rcx+8],0`, then its registers back and `ret`. rax is the block.
const GIVEN: Function = Function {
    rva: 0xF_A09A,
    entry: &[0x48, 0x89, 0x01, 0x48, 0xC7, 0x41, 0x08, 0x00, 0x00, 0x00, 0x00],
    rip_relative: &[],
};
/// `free(block, bytes, 16)`: sets the bits of the block, wherever that is.
const FREE: Function = Function { rva: 0x4FB_0330, entry: &[0x4A, 0x8D, 0x44, 0x02, 0xFF], rip_relative: &[] };
/// The bitmap (a pointer; a set bit is a free unit), its length in 32-bit words and the units it stands for (u32 each).
const BITMAP: usize = 0x760_E170;
const WORDS: usize = 0x760_E178;
const UNITS: usize = 0x760_E17C;

const UNIT: usize = 16;
/// The one block for those that find no room: no block is larger, as their sizes are 16 bits wide.
const SPARE: usize = 64 << 10;
/// The heap grows by whole pages of this size, and one is left for what the title rounds the pool's place by.
const PAGE: usize = 64 << 10;

const _: () = {
    let [_, a, b, c, d] = CALL.bytes;
    assert!(CALL.rva + 5 + u32::from_le_bytes([a, b, c, d]) as usize == MAKE);
};

/// The block for those that find no room (0: none yet), and how many were given it, as [`stub`]'s code reaches them.
#[repr(C)]
struct Last {
    block: AtomicUsize,
    given: AtomicU64,
}

static LAST: Last = Last { block: AtomicUsize::new(0), given: AtomicU64::new(0) };

type Make = unsafe extern "system" fn(usize, usize) -> usize;
type Free = unsafe extern "system" fn(usize, usize, usize) -> usize;

struct Title {
    base: usize,
    room: RecordRoom,
}

static TITLE: OnceLock<Title> = OnceLock::new();
/// The title's free as it was.
static FREED: AtomicUsize = AtomicUsize::new(0);

/// The heap's bytes with the rest of its region, from the region and the heap as the title laid them out (address,
/// bytes) and the most the pool behind it takes. What the title gave it at the least: the spare block is worth having
/// alone. None where the heap is not in the region, or has not even room for that behind it.
fn grown(region: (usize, usize), heap: (usize, usize), pool: usize) -> Option<usize> {
    let end = region.0.checked_add(region.1)?;
    let (first, bytes) = heap;
    if first < region.0 || bytes == 0 || !bytes.is_multiple_of(UNIT) || first.checked_add(bytes)? > end {
        return None;
    }
    let most = (end - first).checked_sub(pool + SPARE + PAGE)?;
    let now = most - most % PAGE;
    (now >= bytes).then_some(now)
}

/// In place of the title's making of its heap.
extern "system" fn made(first: usize, bytes: usize) -> usize {
    let title = TITLE.get().expect("set before the title's call is aimed here");
    // SAFETY: globals of the image the offsets are for, on the thread that has just written them; the bytes are read
    // next behind this call.
    let now = unsafe {
        let long = |at: usize| ((title.base + at) as *const usize).read_volatile();
        let room = &title.room;
        let asked = ((title.base + room.bytes) as *const u32).read_volatile() as usize;
        let pool = asked.max(room.most * room.record);
        let now = grown((long(room.region), long(room.region_size)), (first, bytes), pool);
        let now = now.filter(|_| long(BYTES) == bytes);
        if let Some(now) = now {
            ((title.base + BYTES) as *mut usize).write_volatile(now + SPARE);
            LAST.block.store(first + now, Ordering::Release);
        }
        now
    };
    let mib = |bytes: usize| bytes as f64 / (1 << 20) as f64;
    match now {
        Some(now) => tracing::info!("constant heap: {:.1} MiB, the title's {:.1}", mib(now), mib(bytes)),
        None => tracing::info!("constant heap: the title's {:.1} MiB", mib(bytes)),
    }
    // SAFETY: the title's own function with what its call passed, but for the size.
    unsafe { std::mem::transmute::<usize, Make>(title.base + MAKE)(first, now.unwrap_or(bytes)) }
}

/// In place of the title's free: [`Last::block`] has no bits, and stays given.
extern "system" fn freed(block: usize, bytes: usize, unit: usize) -> usize {
    let spare = LAST.block.load(Ordering::Acquire);
    if spare != 0 && block.wrapping_sub(spare) < SPARE {
        return 0;
    }
    // SAFETY: what the detour left of the title's free, stored before the first call can come here.
    unsafe { std::mem::transmute::<usize, Free>(FREED.load(Ordering::Acquire))(block, bytes, unit) }
}

/// In place of the dead end at `site`: what the title does there (`own`) while `last` has no block. Then its block goes
/// out through the allocator's last lines (`given`), which put rax where the caller wants it and take the registers
/// back that the allocator saved. rbp is one of them, and holds nothing at either place.
fn stub(last: &'static Last, own: &[u8], site: usize, given: usize) -> Vec<u8> {
    let mut stub = vec![0x48, 0xBD]; // mov rbp, last
    stub.extend((std::ptr::from_ref(last) as u64).to_le_bytes());
    stub.extend([0x48, 0x83, 0x7D, 0x00, 0x00, 0x74, 0]); // cmp qword [rbp],0; je own
    let from = stub.len();
    stub.extend([0x48, 0x8B, 0x45, 0x00]); // mov rax,[rbp]
    stub.extend([0xF0, 0x48, 0xFF, 0x45, 0x08]); // lock inc qword [rbp+8]
    stub.extend([0x48, 0x81, 0x04, 0x24]); // add qword [rsp], from behind the call at the site to the last lines
    stub.extend(((given - (site + 5)) as u32).to_le_bytes());
    stub.push(0xC3); // ret
    stub[from - 1] = (stub.len() - from) as u8;
    stub.extend(own);
    stub.push(0xC3); // ret
    stub
}

/// Puts the four changes in the image at `base`. The call that makes the heap comes last: without it there is no spare
/// block, and the other three do what the title does.
///
/// # Safety
/// An image with the title's extent is mapped at `base` and none of its code runs yet.
unsafe fn place(base: usize, room: RecordRoom) -> Result<(), DetourError> {
    for (rva, bytes) in [
        (CALL.rva, &CALL.bytes[..]),
        (NO_RUN.rva, NO_RUN.entry),
        (NO_UNIT.rva, NO_UNIT.entry),
        (GIVEN.rva, GIVEN.entry),
        (FREE.rva, FREE.entry),
    ] {
        // SAFETY: inside the image, by contract.
        if unsafe { std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) } != bytes {
            return Err(DetourError::OtherCode(base + rva));
        }
    }
    TITLE.get_or_init(|| Title { base, room });
    let given = base + GIVEN.rva;
    // SAFETY: whole instructions of the build whose bytes were just compared, entered at their first only, and the
    // free's whole first instruction; the stubs do the same or leave through the allocator's last lines, with the stack
    // as it was there; `freed` and `made` have the signatures of what they stand in for.
    unsafe {
        larp_loader::detour(base + FREE.rva, FREE.entry, FREE.rip_relative, freed as *const () as usize, &FREED)?;
        let at = base + NO_RUN.rva;
        larp_loader::call_stub(at, NO_RUN.entry, &stub(&LAST, NO_RUN.entry, at, given))?;
        let at = base + NO_UNIT.rva;
        // Its jump would not land from the stub: behind the call the title does the same with r8d's -1.
        larp_loader::call_stub(at, NO_UNIT.entry, &stub(&LAST, &NO_UNIT.entry[..6], at, given))?;
        larp_loader::call_site(base + CALL.rva, &CALL.bytes, made as *const () as usize)
    }
}

/// Free units in the heap and all it has, or None before the title has made it.
///
/// # Safety
/// The title's image is mapped at `base`.
unsafe fn units(base: usize) -> Option<(usize, usize)> {
    // SAFETY: the allocator's own words, written once before the first block goes out; the title changes the bitmap's
    // words behind this look, which is for the log alone.
    unsafe {
        let bitmap = ((base + BITMAP) as *const *const u32).read_volatile();
        let words = ((base + WORDS) as *const u32).read_volatile() as usize;
        let all = ((base + UNITS) as *const u32).read_volatile() as usize;
        if bitmap.is_null() || all == 0 || words != all.div_ceil(32) {
            return None;
        }
        Some(((0..words).map(|i| bitmap.add(i).read_volatile().count_ones() as usize).sum(), all))
    }
}

/// The least room seen, told once for each MiB it goes down by.
struct Least(usize);

impl Least {
    fn tell(&mut self, free: usize) -> bool {
        let tell = free.saturating_add(1 << 20) <= self.0;
        if tell {
            self.0 = free;
        }
        tell
    }
}

/// Once a second, for the log: how near the heap comes to its end, and whether it got there.
fn watch(base: usize) {
    let mut least = Least(usize::MAX);
    let mut told = 0;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        // SAFETY: the title's image stays mapped for as long as the process lives.
        if LAST.block.load(Ordering::Acquire) != 0
            && let Some((free, all)) = unsafe { units(base) }
            && least.tell(free * UNIT)
        {
            let mib = |units: usize| (units * UNIT) as f64 / (1 << 20) as f64;
            tracing::info!("constant heap: {:.1} of {:.1} MiB free, the least so far", mib(free), mib(all));
        }
        let given = LAST.given.load(Ordering::Relaxed);
        if given > told {
            told = given;
            tracing::warn!(blocks = given, "constant heap: full; objects can look wrong until they stream in again");
        }
    }
}

/// Whether the room is wanted: `VODKA_CONSTANT_ROOM=0` leaves the title's heap as it is, to compare a run with one.
fn wanted(value: Option<&str>) -> bool {
    value.map(str::trim) != Some("0")
}

/// Gives the constant heap of the image at `base` the rest of its region, if it is the build the offsets are for. Call
/// before the title runs.
pub fn install(hash: &str, base: usize) {
    if hash != BUILD || !wanted(std::env::var("VODKA_CONSTANT_ROOM").ok().as_deref()) {
        return;
    }
    let Some(room) = larp_game::hooks::hooks(hash).and_then(|h| h.record_room) else {
        return;
    };
    // SAFETY: the hash says this is the title's image, mapped whole; no title code runs yet.
    if let Err(e) = unsafe { place(base, room) } {
        tracing::warn!("constant heap: the title's size kept ({e})");
        return;
    }
    if let Err(e) = std::thread::Builder::new().name("constant-heap".into()).spawn(move || watch(base)) {
        tracing::warn!("constant heap: not watched ({e})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(at: *const u8, bytes: usize, how: u32, protect: u32) -> *mut u8;
    }

    fn room() -> RecordRoom {
        larp_game::hooks::hooks(BUILD).unwrap().record_room.unwrap()
    }

    // As the title lays it out on the Series X profile: 47 MiB, the heap from 18 to 36.
    const REGION: (usize, usize) = (0x4EBD_0000, 47 << 20);
    const HEAP: (usize, usize) = (REGION.0 + (18 << 20), 18 << 20);
    const POOL: usize = 40_000 * 48;

    #[test]
    fn the_heap_takes_the_rest_of_its_region_but_the_pools_place() {
        let now = grown(REGION, HEAP, POOL).unwrap();
        assert_eq!(now, 27 << 20);
        // The pool at its most still fits behind the heap and the spare block, rounded as the title does.
        let pool = (HEAP.0 + now + SPARE).next_multiple_of(48).next_multiple_of(128);
        assert!(pool + POOL <= REGION.0 + REGION.1);
        assert_eq!(grown(REGION, HEAP, POOL + PAGE).unwrap(), now - PAGE);
        // Room for the spare block alone: the heap stays as large as it was. A byte less, or none: nothing is touched.
        let tight = (36 << 20) + POOL + SPARE + PAGE;
        assert_eq!(grown((REGION.0, tight), HEAP, POOL), Some(HEAP.1));
        assert_eq!(grown((REGION.0, tight - 1), HEAP, POOL), None);
        assert_eq!(grown((REGION.0, 36 << 20), HEAP, POOL), None);
    }

    #[test]
    fn an_extent_the_title_would_not_make_is_left_alone() {
        for heap in [
            (0, 0),
            (HEAP.0, 0),
            (HEAP.0, 100),
            (REGION.0 - 16, HEAP.1),
            (REGION.0 + REGION.1, 16),
            (HEAP.0, 30 << 20),
            (usize::MAX - 15, 16),
        ] {
            assert_eq!(grown(REGION, heap, POOL), None, "{heap:x?}");
        }
        assert_eq!(grown((0, 0), HEAP, POOL), None);
        assert_eq!(grown((usize::MAX - 5, 10), HEAP, POOL), None);
    }

    /// Bytes of the call's stand-in ahead of the call.
    const AHEAD: usize = 4;
    /// Entries of ours in the image's stand-in, one for each dead end.
    const TO_NO_RUN: usize = 0xF_8000;
    const TO_NO_UNIT: usize = 0xF_8100;
    /// Where the title goes on from a dead end: from [`NO_RUN`], and from [`NO_UNIT`]'s jump.
    const AFTER_NO_RUN: usize = 0xF_A021;
    const AFTER_NO_UNIT: usize = 0xF_A005;

    /// `jmp` at `from` to `to`.
    fn jump(from: usize, to: usize) -> [u8; 5] {
        let [a, b, c, d] = (to.wrapping_sub(from + 5) as u32).to_le_bytes();
        [0xE9, a, b, c, d]
    }

    /// `mov rax, f; jmp rax`.
    fn onward(f: usize) -> Vec<u8> {
        [&[0x48, 0xB8][..], &(f as u64).to_le_bytes(), &[0xFF, 0xE0]].concat()
    }

    /// The title's places as far apart as in its image, in memory of ours that is never given back. The allocator's
    /// stand-in goes from its first lines straight to a dead end, and from there gives out what r14 holds.
    fn stand_in() -> usize {
        // SAFETY: address space of our own, and the pages written below committed in it.
        unsafe {
            let base = VirtualAlloc(std::ptr::null(), 0x780_0000, 0x2000, 0x40); // reserve, executable and writable
            assert!(!base.is_null());
            let put = |rva: usize, parts: &[&[u8]]| {
                let code = parts.concat();
                assert!(!VirtualAlloc(base.add(rva), code.len(), 0x1000, 0x40).is_null()); // commit
                std::ptr::copy_nonoverlapping(code.as_ptr(), base.add(rva), code.len());
            };
            // sub rsp,28h; the call; add rsp,28h; ret.
            put(CALL.rva - AHEAD, &[&[0x48, 0x83, 0xEC, 0x28], &CALL.bytes, &[0x48, 0x83, 0xC4, 0x28, 0xC3]]);
            put(MAKE, &[&onward(seen_made as *const () as usize)]);
            put(FREE.rva, &[FREE.entry, &onward(seen_free as *const () as usize)]);
            // The seven registers the allocator saves; mov r15d,5; mov r8d,-1.
            let first = [0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x41, 0xBF, 5, 0, 0, 0];
            let first = [&first[..], &[0x41, 0xB8, 0xFF, 0xFF, 0xFF, 0xFF]].concat();
            put(TO_NO_RUN, &[&first, &jump(TO_NO_RUN + first.len(), NO_RUN.rva)]);
            put(TO_NO_UNIT, &[&first, &jump(TO_NO_UNIT + first.len(), NO_UNIT.rva)]);
            // Behind the second: mov r14d,r8d; jmp to where its own jump goes. Both ways on: mov rax,r14.
            put(NO_UNIT.rva, &[NO_UNIT.entry, &[0x45, 0x89, 0xC6, 0xEB, 0x0F]]);
            put(AFTER_NO_UNIT, &[&[0x4C, 0x89, 0xF0], &jump(AFTER_NO_UNIT + 3, GIVEN.rva)]);
            put(NO_RUN.rva, &[NO_RUN.entry, &[0x4C, 0x89, 0xF0], &jump(AFTER_NO_RUN + 3, GIVEN.rva)]);
            let back = [0x5B, 0x5D, 0x5F, 0x5E, 0x41, 0x5C, 0x41, 0x5E, 0x41, 0x5F, 0xC3];
            put(GIVEN.rva, &[GIVEN.entry, &back]);
            for (rva, value) in [
                (room().region, REGION.0 as u64),
                (room().region_size, REGION.1 as u64),
                (room().bytes, 20_000 * 48),
                (BYTES, HEAP.1 as u64),
                (BITMAP, 0),
                (WORDS, 0),
            ] {
                put(rva, &[&value.to_le_bytes()]);
            }
            base as usize
        }
    }

    static SEEN: Mutex<Vec<[usize; 3]>> = Mutex::new(Vec::new());

    extern "system" fn seen_made(first: usize, bytes: usize) -> usize {
        SEEN.lock().unwrap().push([first, bytes, 0]);
        first ^ 0x55
    }

    extern "system" fn seen_free(block: usize, bytes: usize, unit: usize) -> usize {
        SEEN.lock().unwrap().push([block, bytes, unit]);
        0
    }

    #[test]
    fn the_title_makes_a_larger_heap_and_a_full_one_gives_the_spare_block() {
        let base = stand_in();
        // SAFETY: code of ours in the stand-in, called with the signatures it is written for.
        let (make, full, free) = unsafe {
            let alloc = |at: usize| std::mem::transmute::<usize, extern "system" fn(*mut [usize; 2], usize)>(base + at);
            let full = move |at: usize| {
                let mut block = [7, 7];
                alloc(at)(&mut block, 256);
                block
            };
            let free = std::mem::transmute::<usize, extern "system" fn(usize, usize, usize)>(base + FREE.rva);
            let make = std::mem::transmute::<usize, extern "system" fn(usize, usize) -> usize>(base + CALL.rva - AHEAD);
            (make, full, free)
        };
        let own = [(TO_NO_RUN, [5, 0]), (TO_NO_UNIT, [0xFFFF_FFFF, 0])];
        for (at, block) in own {
            assert_eq!(full(at), block, "the stand-in's own, {at:#x}");
        }
        // SAFETY: a mapping with the title's extent that no other thread runs.
        unsafe { place(base, room()) }.unwrap();

        // Before there is a heap all is as the title has it.
        for (at, block) in own {
            assert_eq!(full(at), block, "{at:#x}");
        }
        free(HEAP.0, 256, 16);
        assert_eq!(SEEN.lock().unwrap().drain(..).collect::<Vec<_>>(), [[HEAP.0, 256, 16]]);

        assert_eq!(make(HEAP.0, HEAP.1), HEAP.0 ^ 0x55, "the title's own result");
        assert_eq!(SEEN.lock().unwrap().drain(..).collect::<Vec<_>>(), [[HEAP.0, 27 << 20, 0]]);
        // SAFETY: the stand-in's global.
        let written = unsafe { ((base + BYTES) as *const usize).read_volatile() };
        assert_eq!(written, (27 << 20) + SPARE, "where the pool goes");

        let spare = HEAP.0 + (27 << 20);
        for (given, (at, _)) in own.into_iter().enumerate() {
            assert_eq!(full(at), [spare, 0], "{at:#x}");
            assert_eq!(LAST.given.load(Ordering::Relaxed), given as u64 + 1);
        }
        // Given back, whole or in part, it stays what it is; the title's own blocks beside it go to the title.
        free(spare, 256, 16);
        free(spare + SPARE - 16, 16, 16);
        assert!(SEEN.lock().unwrap().is_empty());
        free(spare - 16, 16, 16);
        free(spare + SPARE, 16, 16);
        assert_eq!(SEEN.lock().unwrap().drain(..).collect::<Vec<_>>(), [[spare - 16, 16, 16], [spare + SPARE, 16, 16]]);

        // What the watch reads: no heap yet, then the bits of a bitmap.
        let bits = [0xF0F0_F0F0u32, 0, 0x3];
        // SAFETY: the stand-in's globals.
        unsafe {
            assert_eq!(units(base), None);
            ((base + BITMAP) as *mut *const u32).write_volatile(bits.as_ptr());
            ((base + WORDS) as *mut u32).write_volatile(3);
            ((base + UNITS) as *mut u32).write_volatile(66);
            assert_eq!(units(base), Some((18, 66)));
            ((base + WORDS) as *mut u32).write_volatile(4);
            assert_eq!(units(base), None, "not the allocator's");
        }
    }

    #[test]
    fn the_wrong_bytes_are_left_alone() {
        let places = [
            (CALL.rva, CALL.bytes.len()),
            (NO_RUN.rva, NO_RUN.entry.len()),
            (NO_UNIT.rva, NO_UNIT.entry.len()),
            (GIVEN.rva, GIVEN.entry.len()),
            (FREE.rva, FREE.entry.len()),
        ];
        for (wrong, _) in places {
            let base = stand_in();
            let code = || {
                places.map(|(rva, len)| {
                    // SAFETY: the stand-in's own bytes, which no thread runs.
                    unsafe { std::slice::from_raw_parts((base + rva) as *const u8, len) }.to_vec()
                })
            };
            // SAFETY: as above.
            unsafe { *((base + wrong + 1) as *mut u8) ^= 1 };
            let before = code();
            // SAFETY: a mapping with the title's extent that no thread runs.
            let placed = unsafe { place(base, room()) };
            assert!(matches!(placed, Err(DetourError::OtherCode(at)) if at == base + wrong), "{wrong:#x}: {placed:?}");
            assert_eq!(code(), before, "{wrong:#x}");
        }
    }

    #[test]
    fn another_build_is_left_alone() {
        // Nothing is mapped at 0: a look at the image would end the test.
        install(&"0".repeat(64), 0);
    }

    #[test]
    fn the_least_is_told_once_for_each_mib() {
        let mut least = Least(usize::MAX);
        let told = [27, 27, 26, 26, 20, 25, 20, 19].map(|mib| least.tell(mib << 20));
        assert_eq!(told, [true, false, true, false, true, false, false, true]);
        assert!(!least.tell((18 << 20) + 1) && least.tell(18 << 20));
    }

    #[test]
    fn the_switch_turns_it_off() {
        for on in [None, Some(""), Some("1")] {
            assert!(wanted(on), "{on:?}");
        }
        assert!(!wanted(Some("0")) && !wanted(Some(" 0 ")));
    }
}
