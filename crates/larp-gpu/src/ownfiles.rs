//! The layer's own files, held in memory while the title runs.
//!
//! Windows reads a program from its file as its code is first run, some
//! 32 KiB at a time, and each read holds the thread that got there. From a
//! disk that is slow to answer those are the longest waits a frame meets. In
//! one game with the layer on a hard disk behind OpenWinCache, which serves
//! one read at a time, seven of them in a row were 0.58 s of a frame, and
//! FSR's frame generation, with 2 % of its library in memory, took 6.0 s to be
//! made where it takes 0.15 s with its pages there.
//!
//! So a thread of ours reads whole, in large pieces, each library the process
//! has loaded from the layer's folder and the title's image, and locks their
//! pages: Windows does not give those to others when memory is short.
//! Libraries are loaded as the start goes on, so it looks a few times
//! ([`LOOKS`]).

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// When the loaded libraries are looked at, in seconds from the start.
const LOOKS: [u64; 7] = [0, 5, 15, 30, 60, 120, 300];

/// What Windows keeps of the working set's least size for itself: so much
/// more than what is locked is asked for.
const SPARE: usize = 1 << 20;

/// A library, or the program itself, as the process has it mapped.
struct Module {
    base: usize,
    len: usize,
    path: PathBuf,
}

/// What [`hold_new`] brought into memory.
#[derive(Debug, Default, PartialEq, Eq)]
struct Held {
    files: usize,
    bytes: usize,
    /// Those of the bytes Windows locked.
    locked: usize,
}

/// Holds in memory what the process loads from `folders`, on a thread of its
/// own (`VODKA_HOLD_FILES=0`: as Windows does). Call it as early as can be.
pub fn start(folders: Vec<PathBuf>) {
    if std::env::var("VODKA_HOLD_FILES").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    let spawned = std::thread::Builder::new().name("larp-own-files".into()).spawn(move || {
        let (began, mut seen) = (Instant::now(), HashSet::new());
        for at in LOOKS.map(Duration::from_secs) {
            std::thread::sleep(at.saturating_sub(began.elapsed()));
            let started = Instant::now();
            let held = hold_new(&folders, &mut seen);
            if held.files != 0 {
                tracing::info!(
                    files = held.files,
                    mb = held.bytes >> 20,
                    locked_mb = held.locked >> 20,
                    ms = started.elapsed().as_millis() as u64,
                    "own files: held in memory (VODKA_HOLD_FILES=0 leaves them to Windows)"
                );
            }
        }
    });
    if let Err(error) = spawned {
        tracing::warn!(%error, "own files: left to Windows");
    }
}

/// Brings into memory and locks what is loaded from `folders` and not in
/// `seen` yet (by its place), which it adds there.
fn hold_new(folders: &[PathBuf], seen: &mut HashSet<usize>) -> Held {
    let mut held = Held::default();
    for module in modules() {
        if !within(&module.path, folders) || !seen.insert(module.base) {
            continue;
        }
        let parts = readable(module.base, module.len);
        let bytes: usize = parts.iter().map(|part| part.len()).sum();
        bring(&parts);
        let room = make_room(bytes);
        let locked: usize = parts.iter().filter(|part| room && lock(part)).map(|part| part.len()).sum();
        if locked < bytes {
            touch(&parts);
        }
        held.files += 1;
        held.bytes += bytes;
        held.locked += locked;
    }
    held
}

/// Whether `path` is in one of `folders` or below, as Windows compares names.
fn within(path: &Path, folders: &[PathBuf]) -> bool {
    let plain = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
    let path = plain(path);
    folders.iter().any(|folder| !folder.as_os_str().is_empty() && path.starts_with(plain(folder)))
}

/// What the process has loaded now.
fn modules() -> Vec<Module> {
    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
    use windows_sys::Win32::System::ProcessStatus::{
        K32EnumProcessModulesEx, K32GetModuleInformation, LIST_MODULES_ALL, MODULEINFO,
    };
    let mut handles: Vec<HMODULE> = vec![std::ptr::null_mut(); 2048];
    let mut bytes = 0;
    // SAFETY: our own process, and room for as many handles as it says.
    let listed = unsafe {
        let room = size_of_val(&handles[..]) as u32;
        K32EnumProcessModulesEx(GetCurrentProcess(), handles.as_mut_ptr(), room, &mut bytes, LIST_MODULES_ALL)
    };
    handles.truncate(if listed == 0 { 0 } else { bytes as usize / size_of::<HMODULE>() });
    let mut name = vec![0u16; 4096];
    handles
        .into_iter()
        .filter_map(|module| {
            // SAFETY: plain data, filled by the query.
            let mut info: MODULEINFO = unsafe { std::mem::zeroed() };
            // SAFETY: a module just listed; one unloaded since is an error of
            // the call. The name has room for as many characters as it says.
            let (known, len) = unsafe {
                (
                    K32GetModuleInformation(GetCurrentProcess(), module, &mut info, size_of::<MODULEINFO>() as u32),
                    GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) as usize,
                )
            };
            (known != 0 && len != 0).then(|| Module {
                base: info.lpBaseOfDll as usize,
                len: info.SizeOfImage as usize,
                path: PathBuf::from(String::from_utf16_lossy(&name[..len])),
            })
        })
        .collect()
}

/// The parts of `[base, base + len)` that are there and may be read.
fn readable(base: usize, len: usize) -> Vec<Range<usize>> {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery,
    };
    let (mut at, end) = (base, base + len);
    let mut parts: Vec<Range<usize>> = Vec::new();
    while at < end {
        // SAFETY: plain data, filled by the query.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a query of our own addresses into our structure.
        if unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) } == 0 || info.RegionSize == 0 {
            break;
        }
        let next = (info.BaseAddress as usize + info.RegionSize).min(end);
        if info.State == MEM_COMMIT && info.Protect & (PAGE_NOACCESS | PAGE_GUARD) == 0 {
            match parts.last_mut() {
                Some(last) if last.end == at => last.end = next,
                _ => parts.push(at..next),
            }
        }
        at = next;
    }
    parts
}

/// Has Windows read those of the pages that are not in memory, in large
/// pieces and many at once. A hint: what it leaves is read as it is locked.
fn bring(parts: &[Range<usize>]) {
    use windows_sys::Win32::System::Memory::{PrefetchVirtualMemory, WIN32_MEMORY_RANGE_ENTRY};
    let ranges: Vec<_> = parts
        .iter()
        .map(|part| WIN32_MEMORY_RANGE_ENTRY { VirtualAddress: part.start as *mut _, NumberOfBytes: part.len() })
        .collect();
    if !ranges.is_empty() {
        // SAFETY: our own process and as many ranges as it says; one that is
        // gone is an error of the call.
        unsafe { PrefetchVirtualMemory(GetCurrentProcess(), ranges.len(), ranges.as_ptr(), 0) };
    }
}

/// Raises the working set's least size by `bytes`: Windows locks no more than
/// that. Its most goes up to the machine's memory: it is a wish, but Windows
/// puts out at once what the process has above the one it is given, and the
/// one it starts with is under 2 MiB.
fn make_room(bytes: usize) -> bool {
    use windows_sys::Win32::System::Memory::{GetProcessWorkingSetSizeEx, SetProcessWorkingSetSizeEx};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let (mut least, mut most, mut flags) = (0, 0, 0);
    // SAFETY: plain data, filled by the query.
    let mut memory: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    memory.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: our own process; the first two calls write our own structures.
    unsafe {
        if GlobalMemoryStatusEx(&mut memory) == 0
            || GetProcessWorkingSetSizeEx(GetCurrentProcess(), &mut least, &mut most, &mut flags) == 0
        {
            return false;
        }
        let least = least + bytes + SPARE;
        let most = most.max(memory.ullTotalPhys as usize).max(least + SPARE);
        SetProcessWorkingSetSizeEx(GetCurrentProcess(), least, most, flags) != 0
    }
}

fn lock(part: &Range<usize>) -> bool {
    // SAFETY: no memory is changed; a range that is gone is an error of the call.
    unsafe { windows_sys::Win32::System::Memory::VirtualLock(part.start as *const _, part.len()) != 0 }
}

/// Reads every page once, for those Windows did not lock. Through the system,
/// which answers with an error where a library was unloaded meanwhile.
fn touch(parts: &[Range<usize>]) {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    let mut bytes = vec![0u8; 256 << 10];
    for part in parts {
        for at in part.clone().step_by(bytes.len()) {
            let n = bytes.len().min(part.end - at);
            // SAFETY: reads our own process into our buffer, which has room for `n`.
            unsafe {
                let to = bytes.as_mut_ptr().cast();
                ReadProcessMemory(GetCurrentProcess(), at as *const _, to, n, std::ptr::null_mut());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: usize = 4096;

    /// The pages of `part` in the working set, and those locked there.
    fn there(part: &Range<usize>) -> (usize, usize) {
        use windows_sys::Win32::System::ProcessStatus::K32QueryWorkingSetEx;
        let mut asked: Vec<[usize; 2]> = part.clone().step_by(PAGE).map(|at| [at, 0]).collect();
        // SAFETY: our own process; entries of two words, as the call has them.
        let ok = unsafe {
            K32QueryWorkingSetEx(GetCurrentProcess(), asked.as_mut_ptr().cast(), size_of_val(&asked[..]) as u32)
        };
        assert_ne!(ok, 0);
        let count = |bit: usize| asked.iter().filter(|page| page[1] & 1 != 0 && page[1] >> bit & 1 != 0).count();
        (count(0), count(22))
    }

    #[test]
    fn only_what_is_in_the_folders_is_ours() {
        let folders = [PathBuf::from(r"D:\Engine\motor"), PathBuf::from(r"C:\cache\images\")];
        for ours in [r"D:\Engine\motor\vodka.exe", r"d:\engine\MOTOR\fsr\a.dll", r"C:\cache\images\larp-image-1.dll"] {
            assert!(within(Path::new(ours), &folders), "{ours}");
        }
        for other in [r"D:\Engine\motor-2\a.dll", r"D:\Engine\a.dll", r"C:\Windows\System32\ntdll.dll", "a.dll", ""] {
            assert!(!within(Path::new(other), &folders), "{other}");
        }
        assert!(!within(Path::new(r"D:\Engine\motor\vodka.exe"), &[PathBuf::new()]));
    }

    #[test]
    fn a_library_of_ours_is_held_whole_and_once() {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::FreeLibrary;
        use windows_sys::Win32::System::LibraryLoader::{DONT_RESOLVE_DLL_REFERENCES, LoadLibraryExW};
        let dir = std::env::temp_dir().join(format!("larp-own-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("held.dll");
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\d3dcompiler_47.dll");
        std::fs::copy(system, &path).unwrap();
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a terminated path; none of the library's code is run.
        let library = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), DONT_RESOLVE_DLL_REFERENCES) };
        assert!(!library.is_null());
        let folders = [dir.clone()];
        let ours: Vec<Module> = modules().into_iter().filter(|m| within(&m.path, &folders)).collect();
        assert_eq!(ours.len(), 1);
        let parts = readable(ours[0].base, ours[0].len);
        let pages = parts.iter().map(|part| part.len()).sum::<usize>() / PAGE;
        assert!(pages > 256, "{pages} pages");
        assert!(parts.iter().map(|part| there(part).0).sum::<usize>() < pages, "in memory before it was asked for");

        // A block of ours: making room must not put out what is there.
        let mine = vec![1u8; 32 << 20];
        let mine = mine.as_ptr() as usize + PAGE..mine.as_ptr() as usize + (32 << 20) - PAGE;
        let mut seen = HashSet::new();
        let held = hold_new(&folders, &mut seen);
        assert_eq!(held, Held { files: 1, bytes: pages * PAGE, locked: pages * PAGE });
        let (in_memory, locked) = parts.iter().map(there).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        assert_eq!((in_memory, locked), (pages, pages));
        assert_eq!(there(&mine).0, mine.len().div_ceil(PAGE));
        assert_eq!(hold_new(&folders, &mut seen), Held::default());
        // SAFETY: loaded above, and nothing uses it any more.
        unsafe { FreeLibrary(library) };
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_windows_does_not_lock_is_read_all_the_same() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
        };
        const LEN: usize = 600 << 10;
        // SAFETY: a block of our own, freed below.
        let base = unsafe { VirtualAlloc(std::ptr::null(), LEN, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        assert_eq!(there(&(base..base + LEN)).0, 0);
        touch(&[base..base + LEN]);
        assert_eq!(there(&(base..base + LEN)).0, LEN / PAGE);
        // SAFETY: as above.
        assert_ne!(unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) }, 0);
        // Gone: an error of the call, no crash.
        touch(&[base..base + LEN]);
    }
}
