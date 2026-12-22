//! One lock over the whole update of a vehicle's record (Series 1.0.2.1).
//!
//! The title's vehicles take their blocks from one buffer pool, whose nodes two lists run through. The update of a
//! vehicle's record (title+0xBC0380) reads the size of its block without a lock, gives the block back
//! (title+0xBC04D0) and takes a larger one (title+0xBC0530); then the same for its second block. Each step holds the
//! pool's lock, the steps together do not: two jobs that update one record can both give back and then both take. Its
//! node is then linked twice, the free list comes to point into itself, and the next search of it never ends, with the
//! lock held. The picture stops until the title's watchdog ends the run some 30 s later.
//!
//! The lock (title+0x76B8E70) is the title's recursive one, and the only one the update takes on its way, so the update
//! runs whole inside it here and its own steps nest: the title's order of locks stays as it was. One call in the title
//! reaches the update, and that call is aimed here.
//!
//! PengVIn found the cause and made this fix (its `vehicle_pool.rs`, GPL-3.0-or-later). larp-more-better met the same
//! endless search in its own runs (its `vehfree.rs`).

use std::sync::OnceLock;

use larp_game::hooks::{CallSite, Function};
use larp_loader::DetourError;

/// The build the offsets are for.
const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
/// `(object, size, object + 0x50) -> rax`, and the call that reaches it.
const UPDATE: usize = 0xBC_0380;
const CALL: CallSite = CallSite { rva: 0x82_CD41, bytes: [0xE8, 0x3A, 0x36, 0x39, 0x00] };
/// The title's critical section, taken and given back with the lock in rcx.
const ACQUIRE: Function = Function { rva: 0x4B40, entry: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57], rip_relative: &[] };
const RELEASE: Function = Function { rva: 0x4D9_DAB0, entry: &[0x48, 0x8B, 0x01, 0xFF, 0x49, 0x10], rip_relative: &[] };
const LOCK: usize = 0x76B_8E70;

const _: () = {
    let [_, a, b, c, d] = CALL.bytes;
    assert!(CALL.rva + 5 + u32::from_le_bytes([a, b, c, d]) as usize == UPDATE);
};

type Token = unsafe extern "system" fn(usize);
type Update = unsafe extern "system" fn(usize, usize, usize, usize) -> usize;

struct Title {
    lock: usize,
    acquire: Token,
    release: Token,
    update: Update,
}

static TITLE: OnceLock<Title> = OnceLock::new();

/// In place of the update at its one call.
extern "system" fn update(object: usize, size: usize, part: usize, fourth: usize) -> usize {
    let title = TITLE.get().expect("set before the title's call is aimed here");
    // SAFETY: the title's own functions with what its call passed; this thread takes the lock and gives it back.
    unsafe {
        (title.acquire)(title.lock);
        let result = (title.update)(object, size, part, fourth);
        (title.release)(title.lock);
        result
    }
}

/// Aims the update's call at [`update`]. On an error the title's code is as it was.
///
/// # Safety
/// An image with the title's extent is mapped at `base` and none of its code runs yet.
unsafe fn place(base: usize) -> Result<(), DetourError> {
    for (rva, bytes) in [(ACQUIRE.rva, ACQUIRE.entry), (RELEASE.rva, RELEASE.entry), (CALL.rva, &CALL.bytes[..])] {
        // SAFETY: inside the image, by contract.
        if unsafe { std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) } != bytes {
            return Err(DetourError::OtherCode(base + rva));
        }
    }
    // SAFETY: the functions of the build whose bytes were just compared, with their signatures.
    TITLE.get_or_init(|| unsafe {
        Title {
            lock: base + LOCK,
            acquire: std::mem::transmute::<usize, Token>(base + ACQUIRE.rva),
            release: std::mem::transmute::<usize, Token>(base + RELEASE.rva),
            update: std::mem::transmute::<usize, Update>(base + UPDATE),
        }
    });
    // SAFETY: the update's one call, compared above; `update` has its signature and lives as long as the process.
    unsafe { larp_loader::call_site(base + CALL.rva, &CALL.bytes, update as *const () as usize) }
}

/// Whether the fix is wanted: `VODKA_VEHICLE_LOCK=0` leaves the title's code as it is, to compare a run with one.
fn wanted(value: Option<&str>) -> bool {
    value.map(str::trim) != Some("0")
}

/// Puts the update of the image at `base` under the pool's lock, if it is the build the fix is for. Call before the
/// title runs.
pub fn install(hash: &str, base: usize) {
    if hash != BUILD || !wanted(std::env::var("VODKA_VEHICLE_LOCK").ok().as_deref()) {
        return;
    }
    // SAFETY: the hash says this is the title's image, mapped whole; no title code runs yet.
    match unsafe { place(base) } {
        Ok(()) => tracing::info!("vehicle pool: a record's whole update runs under the pool's lock"),
        Err(e) => tracing::warn!("vehicle pool: the update left as the title has it ({e})"),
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

    /// Bytes of the call's stand-in ahead of the call.
    const AHEAD: usize = 4;

    /// The title's five places as far apart as in its image, in memory of ours that is never given back. The lock
    /// counts how deep it is held at its `+0x10`, as the title's does.
    fn stand_in() -> usize {
        // SAFETY: address space of our own, and the pages written below committed in it.
        unsafe {
            let base = VirtualAlloc(std::ptr::null(), LOCK + 0x2000, 0x2000, 0x40); // reserve, executable and writable
            assert!(!base.is_null());
            let put = |rva: usize, parts: &[&[u8]]| {
                let code = parts.concat();
                assert!(!VirtualAlloc(base.add(rva), code.len(), 0x1000, 0x40).is_null()); // commit
                std::ptr::copy_nonoverlapping(code.as_ptr(), base.add(rva), code.len());
            };
            // inc dword [rcx+10h]; then the four registers back; ret.
            put(ACQUIRE.rva, &[ACQUIRE.entry, &[0xFF, 0x41, 0x10, 0x5F, 0x5E, 0x41, 0x5E, 0x41, 0x5F, 0xC3]]);
            put(RELEASE.rva, &[RELEASE.entry, &[0xC3]]);
            // mov rax, seen; jmp rax.
            put(UPDATE, &[&[0x48, 0xB8], &(seen as *const () as u64).to_le_bytes(), &[0xFF, 0xE0]]);
            // sub rsp,28h; the call; add rsp,28h; ret.
            put(CALL.rva - AHEAD, &[&[0x48, 0x83, 0xEC, 0x28], &CALL.bytes, &[0x48, 0x83, 0xC4, 0x28, 0xC3]]);
            put(LOCK, &[&[0; 0x20]]);
            base as usize
        }
    }

    fn held(base: usize) -> u32 {
        // SAFETY: the stand-in's lock.
        unsafe { ((base + LOCK + 0x10) as *const u32).read_volatile() }
    }

    static BASE: OnceLock<usize> = OnceLock::new();
    static SEEN: Mutex<Vec<([usize; 4], u32)>> = Mutex::new(Vec::new());

    /// The update's stand-in: what it was called with, and how deep the lock was held.
    extern "system" fn seen(object: usize, size: usize, part: usize, fourth: usize) -> usize {
        SEEN.lock().unwrap().push(([object, size, part, fourth], held(*BASE.get().unwrap())));
        object ^ 0x55
    }

    #[test]
    fn the_update_runs_inside_the_lock() {
        let base = *BASE.get_or_init(stand_in);
        // SAFETY: code of ours, called with the signature it is written for.
        let run = unsafe { std::mem::transmute::<usize, Update>(base + CALL.rva - AHEAD) };
        // As the title has it: not held.
        assert_eq!(unsafe { run(0x1000, 0x8B, 0x1050, 7) }, 0x1055);
        // SAFETY: a mapping with the title's extent that no other thread runs.
        unsafe { place(base) }.unwrap();
        assert_eq!(unsafe { run(0x2000, 0x8C, 0x2050, 8) }, 0x2055, "the update's result comes back");
        assert_eq!(*SEEN.lock().unwrap(), [([0x1000, 0x8B, 0x1050, 7], 0), ([0x2000, 0x8C, 0x2050, 8], 1)]);
        assert_eq!(held(base), 0, "given back after it");
    }

    #[test]
    fn the_wrong_bytes_are_left_alone() {
        for wrong in [CALL.rva, ACQUIRE.rva, RELEASE.rva] {
            let base = stand_in();
            // SAFETY: the stand-in's own bytes, which no thread runs.
            let call = unsafe {
                *((base + wrong + 1) as *mut u8) ^= 1;
                std::slice::from_raw_parts((base + CALL.rva) as *const u8, 5)
            };
            let before = call.to_vec();
            // SAFETY: a mapping with the title's extent that no thread runs.
            let placed = unsafe { place(base) };
            assert!(matches!(placed, Err(DetourError::OtherCode(at)) if at == base + wrong), "{wrong:#x}: {placed:?}");
            assert_eq!(call, before, "{wrong:#x}");
        }
    }

    #[test]
    fn another_build_is_left_alone() {
        // Nothing is mapped at 0: a look at the image would end the test.
        install(&"0".repeat(64), 0);
    }

    #[test]
    fn the_switch_turns_it_off() {
        for on in [None, Some(""), Some("1")] {
            assert!(wanted(on), "{on:?}");
        }
        assert!(!wanted(Some("0")) && !wanted(Some(" 0 ")));
    }
}
