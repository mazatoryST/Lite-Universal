//! What is said of the PC with a long frame.
//!
//! Long frames were seen that none of the layer's own waits explain: 1.5 s
//! each, in one game on a slow disk and short of memory. A thread stands still
//! for every page that is not in memory, and nothing in the process counts
//! that. So with `LARP_LOG_HITCH_DETAIL=1` the line after such a frame says
//!
//! - whether the title came late to its present, or in which step of it it was
//!   held ([`split`]);
//! - whether the window was in front at the present before and at this one:
//!   the system and the driver change how it is shown then;
//! - what Windows read from the disks for pages that were not in memory, and
//!   wrote to the page file to make room, in the whole PC;
//! - the memory left then.
//!
//! It costs a query of a microsecond at each present.

use std::time::Instant;

/// Windows' own figures for the whole PC, in pages of 4 KiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Pages {
    /// Read from a disk for a thread that waited, since Windows was started...
    read: u32,
    /// ...and in how many reads.
    reads: u32,
    /// Written to the page file.
    written: u32,
    /// Of RAM, free now.
    free: u32,
    /// Of RAM and page file together, not promised to anyone yet.
    left: u32,
}

impl Pages {
    /// As they are now, if the system says.
    pub(super) fn now() -> Option<Self> {
        #[link(name = "ntdll", kind = "raw-dylib")]
        unsafe extern "system" {
            fn NtQuerySystemInformation(class: u32, info: *mut std::ffi::c_void, len: u32, filled: *mut u32) -> i32;
        }
        // SYSTEM_PERFORMANCE_INFORMATION, to which newer systems only add.
        const PERFORMANCE: u32 = 2;
        let (mut info, mut filled) = ([0u64; 128], 0);
        // SAFETY: fills our buffer, whose size it is told.
        let status = unsafe {
            NtQuerySystemInformation(PERFORMANCE, info.as_mut_ptr().cast(), size_of_val(&info) as u32, &mut filled)
        };
        let at = |offset: usize| (info[offset / 8] >> (offset % 8 * 8)) as u32;
        (status >= 0 && filled >= 100).then(|| Self {
            free: at(44),
            left: at(52).saturating_sub(at(48)),
            read: at(80),
            reads: at(84),
            written: at(96),
        })
    }
}

/// Whether the window in front is one of this process.
pub(super) fn in_front() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut owner = 0;
    // SAFETY: plain queries; without a window in front the second is an error.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut owner)) };
    owner == std::process::id()
}

/// From one present to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Meanwhile {
    pub was_front: bool,
    pub front: bool,
    pub read_mb: f64,
    pub reads: u32,
    pub written_mb: f64,
    pub free_mb: u32,
    pub left_mb: u32,
}

pub(super) type Steps = [Option<Instant>; 5];

/// What there was at the last present.
#[derive(Default)]
pub(super) struct Around {
    /// When each step of the present that goes on began, in their order: the
    /// title called it, frame generation, our own list, the window's state and
    /// queue, the system's call. `None` for those it has not come to.
    pub steps: Steps,
    last: Option<(Pages, bool)>,
}

impl Around {
    /// A present returned: what came about since the one before.
    pub(super) fn next(&mut self, pages: Option<Pages>, front: bool) -> Option<Meanwhile> {
        let pages = pages?;
        let (was, was_front) = self.last.replace((pages, front))?;
        let mb = |now: u32, was: u32| f64::from(now.wrapping_sub(was)) / 256.0;
        Some(Meanwhile {
            was_front,
            front,
            read_mb: mb(pages.read, was.read),
            reads: pages.reads.wrapping_sub(was.reads),
            written_mb: mb(pages.written, was.written),
            free_mb: pages.free / 256,
            left_mb: pages.left / 256,
        })
    }
}

/// Of the time between two presents that returned at `before` and `now`, in
/// ms: what the title took to call the second, and what each of the `steps` of
/// that one took. (It may call it with the first still going on.)
pub(super) fn split(before: Instant, steps: Steps, now: Instant) -> (f64, [f64; 5]) {
    let ms = |from: Instant, to: Instant| to.saturating_duration_since(from).as_secs_f64() * 1e3;
    let (mut until, mut held) = (now, [0.0; 5]);
    for (step, held) in steps.iter().zip(&mut held).rev() {
        if let Some(at) = *step {
            *held = ms(at.max(before), until);
            until = at;
        }
    }
    (ms(before, until), held)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_memory_left_is_what_windows_says_elsewhere() {
        use windows_sys::Win32::System::ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION};
        // SAFETY: plain data, filled by the query.
        let mut info: PERFORMANCE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: fills our structure, whose size it is told.
        assert_ne!(unsafe { K32GetPerformanceInfo(&mut info, size_of_val(&info) as u32) }, 0);
        let pages = Pages::now().expect("the system says");
        // Other programs go on meanwhile: half a gigabyte.
        let near = |a: u32, b: usize| (a as usize).abs_diff(b) < 512 << 8;
        assert!(near(pages.free, info.PhysicalAvailable), "{pages:?} {}", info.PhysicalAvailable);
        let left = info.CommitLimit - info.CommitTotal;
        assert!(near(pages.left, left), "{pages:?} {left}");
    }

    #[test]
    fn a_page_waited_for_from_the_disk_is_counted() {
        use std::io::Write;
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_NO_BUFFERING;
        use windows_sys::Win32::System::Memory::{
            CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY, UnmapViewOfFile,
        };
        const PAGE: usize = 4096;
        const LEN: usize = 4 << 20;
        let path = std::env::temp_dir().join(format!("larp-around-{}", std::process::id()));
        std::fs::File::create(&path).unwrap().write_all(&vec![7u8; LEN]).unwrap();
        // Somebody else may bring it into memory in between, so a few times.
        let counted = (0..20).any(|_| {
            // Opened past the system's cache, what that has of it is let go.
            drop(std::fs::OpenOptions::new().read(true).custom_flags(FILE_FLAG_NO_BUFFERING).open(&path).unwrap());
            let file = std::fs::File::open(&path).unwrap();
            // SAFETY: a file of ours, mapped whole to be read, let go below.
            unsafe {
                let name = std::ptr::null();
                let mapping = CreateFileMappingW(file.as_raw_handle(), std::ptr::null(), PAGE_READONLY, 0, 0, name);
                let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
                assert!(!view.Value.is_null());
                let before = Pages::now().expect("the system says");
                for at in (0..LEN).step_by(PAGE) {
                    assert_eq!(view.Value.cast::<u8>().add(at).read_volatile(), 7);
                }
                let after = Pages::now().expect("the system says");
                UnmapViewOfFile(view);
                windows_sys::Win32::Foundation::CloseHandle(mapping);
                let (read, reads) = (after.read.wrapping_sub(before.read), after.reads.wrapping_sub(before.reads));
                read as usize >= LEN / PAGE && reads > 0 && reads < read
            }
        });
        std::fs::remove_file(&path).unwrap();
        assert!(counted);
    }

    #[test]
    fn a_long_frame_has_what_came_about_since_the_present_before() {
        let mut around = Around::default();
        let pages = |read, reads, written| Pages { read, reads, written, free: 512, left: 1024 };
        assert_eq!(around.next(Some(pages(u32::MAX - 255, 7, 100)), true), None);
        let expected = Meanwhile {
            was_front: true,
            front: false,
            read_mb: 2.0,
            reads: 3,
            written_mb: 0.5,
            free_mb: 2,
            left_mb: 4,
        };
        // The system's count of pages has gone round in between.
        assert_eq!(around.next(Some(pages(256, 10, 228)), false), Some(expected));
        let quiet = Meanwhile { was_front: false, read_mb: 0.0, reads: 0, written_mb: 0.0, ..expected };
        assert_eq!(around.next(Some(pages(256, 10, 228)), false), Some(quiet));
        assert_eq!(around.next(None, false), None);
    }

    #[test]
    fn the_time_is_the_titles_until_it_presents_and_each_steps_from_there() {
        let (at, ms) = (Instant::now(), Duration::from_millis);
        let steps = [1000, 1010, 1030, 1060, 1100].map(|after| Some(at + ms(after)));
        assert_eq!(split(at, steps, at + ms(1500)), (1000.0, [10.0, 20.0, 30.0, 40.0, 400.0]));
        // Frame generation showed the frame: nothing came after it.
        let [came, generation, ..] = steps;
        let shown = split(at, [came, generation, None, None, None], at + ms(1500));
        assert_eq!(shown, (1000.0, [10.0, 490.0, 0.0, 0.0, 0.0]));
        // It came while the present before was still going on.
        let early = split(at + ms(5), [Some(at), None, None, None, None], at + ms(25));
        assert_eq!(early, (0.0, [20.0, 0.0, 0.0, 0.0, 0.0]));
    }

    #[test]
    fn a_program_without_a_window_is_not_in_front() {
        assert!(!in_front());
    }
}
