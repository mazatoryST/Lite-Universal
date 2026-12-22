//! A queue of the window's own, for the pictures of frame generation.
//!
//! With FSR frame generation the layer shows each of the title's frames in two
//! pictures ([`crate::dlssfg`]), and the second is due half a frame after the
//! first. On the title's graphics queue it comes when the queue gets to it:
//! what puts it into the window stands behind all the title has sent of its
//! next frame by then, and where the card is what holds the title back that is
//! a good part of a frame. (A Radeon RX 6950 XT at 37 of the title's frames a
//! second: the second picture 2 to 11 ms after the first and the next first one
//! 16 to 24 ms after that, medians of five seconds each, where 13.6 and 13.6
//! were due.)
//!
//! So the window's swap chain is made for a queue of its own, as that of AMD's
//! own frame generation is: a graphics queue of high priority that is sent
//! nothing but the copies into the window's buffers and the presents. Those
//! wait for nothing of the title's, and their times are
//! [`crate::showpace`]'s to say.
//!
//! No other queue may write the window's buffers then: the system lets only the
//! one their swap chain was made for, and takes the device away at the first
//! write of another (`DXGI_ERROR_ACCESS_DENIED`). The title's frames that are
//! presented as they are (without inputs, read back at once, or after frame
//! generation went off) are put together by the title's graphics queue in a
//! texture of ours ([`Apart::stand_in`]), and our queue copies that into the
//! window's buffer behind it ([`Apart::put`]). What the two queues share is
//! the layer's panels ([`crate::overlay`]): the texture of one is written by
//! the first list that draws it, whichever queue that goes to, so each queue
//! goes behind the other's last list that drew one ([`Apart::shares`]).
//!
//! A swap chain keeps the queue it was made for, so whether there is one is
//! decided where the window's is made: with frames asked of FSR by then, unless
//! `LARP_SHOW_QUEUE` is 0. (1: in any run that FSR can generate in; `normal`:
//! with the title's queue's priority.)

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_COMMAND_QUEUE_PRIORITY_HIGH,
    D3D12_COMMAND_QUEUE_PRIORITY_NORMAL, D3D12_FENCE_FLAG_NONE,
    D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_DEST,
    D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT, ID3D12CommandQueue,
    ID3D12Device, ID3D12Fence, ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::core::Interface;

/// The buffers of a swap chain that has a queue of its own: one on the screen,
/// one that waits for it and one to write.
pub(crate) const BUFFERS: u32 = 3;

pub(crate) struct Apart {
    queue: ID3D12CommandQueue,
    /// Signalled by `queue` behind each list and each present.
    fence: ID3D12Fence,
    sent: AtomicU64,
    /// Signalled by the title's graphics queue behind the list that puts a
    /// frame together that is presented as it is.
    plain: ID3D12Fence,
    plain_sent: AtomicU64,
    /// The value of `fence` behind our last list that drew one of the layer's
    /// panels.
    shared: AtomicU64,
    stand_ins: Mutex<StandIns>,
}

/// What the frames that are presented as they are go through.
#[derive(Default)]
struct StandIns {
    /// For each of the window's buffers, the texture that stands in for it and
    /// the value of our fence behind our last copy out of it.
    textures: Vec<Option<(ID3D12Resource, u64)>>,
    lists: Vec<crate::dlssfg::OwnList>,
}

// SAFETY: D3D12 queues and fences are free-threaded.
unsafe impl Send for Apart {}
// SAFETY: as above.
unsafe impl Sync for Apart {}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

static APART: OnceLock<Option<Apart>> = OnceLock::new();

/// Whether the window's swap chain was made for our queue.
static USED: AtomicBool = AtomicBool::new(false);

/// What `LARP_SHOW_QUEUE` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asked {
    /// Without frames asked of FSR, too.
    always: bool,
    high: bool,
}

fn read(value: Option<&str>) -> Option<Asked> {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "false") => None,
        Some("1" | "on" | "true") => Some(Asked {
            always: true,
            high: true,
        }),
        Some("normal") => Some(Asked {
            always: false,
            high: false,
        }),
        _ => Some(Asked {
            always: false,
            high: true,
        }),
    }
}

/// The queue to make the window's swap chain for, if it gets one of its own:
/// `generates` says whether FSR can generate in this run and whether frames are
/// asked of it.
pub(crate) fn for_window(
    device: &ID3D12Device,
    generates: (bool, bool),
) -> Option<&'static ID3D12CommandQueue> {
    let asked = read(std::env::var("LARP_SHOW_QUEUE").ok().as_deref());
    let wanted = asked.filter(|asked| generates.1 || asked.always && generates.0);
    let apart = wanted.and_then(|asked| {
        APART
            .get_or_init(|| match Apart::new(device, asked.high) {
                Ok(apart) => Some(apart),
                Err(error) => {
                    tracing::warn!(%error, "frame generation: no queue of the window's own; the pictures go the title's way");
                    None
                }
            })
            .as_ref()
    });
    USED.store(apart.is_some(), Ordering::Release);
    if let (Some(_), Some(asked)) = (apart, asked) {
        tracing::info!(
            high_priority = asked.high,
            "frame generation: the window has a queue of its own"
        );
    }
    apart.map(|apart| &apart.queue)
}

/// The value of our fence the title's queue goes behind before it writes a
/// stand-in last copied from behind `shown`, with our last panel drawn behind
/// `shared` and the fence at `finished`: none if both have run.
fn to_wait_for(shown: u64, shared: u64, finished: u64) -> Option<u64> {
    Some(shown.max(shared)).filter(|value| *value > finished)
}

/// The window's own queue, if its swap chain was made for one.
pub(crate) fn used() -> Option<&'static Apart> {
    if !USED.load(Ordering::Acquire) {
        return None;
    }
    APART.get()?.as_ref()
}

impl Apart {
    fn new(device: &ID3D12Device, high: bool) -> windows::core::Result<Apart> {
        let priority = if high {
            D3D12_COMMAND_QUEUE_PRIORITY_HIGH
        } else {
            D3D12_COMMAND_QUEUE_PRIORITY_NORMAL
        };
        // SAFETY: plain object creation.
        unsafe {
            Ok(Apart {
                queue: device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    Priority: priority.0,
                    ..Default::default()
                })?,
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                sent: AtomicU64::new(0),
                plain: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                plain_sent: AtomicU64::new(0),
                shared: AtomicU64::new(0),
                stand_ins: Mutex::default(),
            })
        }
    }

    pub(crate) fn fence(&self) -> &ID3D12Fence {
        &self.fence
    }

    /// Signals our fence behind what our queue was sent: the value.
    fn signal(&self) -> windows::core::Result<u64> {
        let value = self.sent.fetch_add(1, Ordering::AcqRel) + 1;
        // SAFETY: our queue and fence.
        unsafe { self.queue.Signal(&self.fence, value) }?;
        Ok(value)
    }

    /// Sends `list`, a closed list of ours, to our queue: the value of
    /// [`Apart::fence`] behind it.
    pub(crate) fn run(&self, list: &ID3D12GraphicsCommandList) -> windows::core::Result<u64> {
        // (Not behind what is still being paged in, as the title's lists go
        // ([`crate::residency::execute`]): ours name pictures of ours and the
        // window's buffers, which never leave the card's memory.)
        // SAFETY: a closed list and our queue.
        unsafe { self.queue.ExecuteCommandLists(&[Some(list.cast()?)]) };
        self.signal()
    }

    /// The list of ours behind which our fence reaches `value` draws a panel of
    /// the layer's.
    pub(crate) fn shares(&self, value: u64) {
        self.shared.fetch_max(value, Ordering::AcqRel);
    }

    /// What our queue is sent next goes behind `value` of `fence`.
    pub(crate) fn behind(&self, fence: &ID3D12Fence, value: u64) {
        // SAFETY: a plain query, our queue and a fence of the layer's.
        let told = unsafe {
            if fence.GetCompletedValue() >= value {
                return;
            }
            self.queue.Wait(fence, value)
        };
        if let Err(error) = told {
            crate::host::fail(format_args!(
                "frame generation: the window's queue could not be told to wait ({error})"
            ));
        }
    }

    /// The window's swap chain was presented: what comes behind this value has
    /// the next buffer to itself.
    pub(crate) fn presented(&self) {
        let _ = self.signal();
    }

    /// The texture that stands in for the window's buffer `back`, number
    /// `index`, in a frame that is presented as it is: the title's queue
    /// `graphics`, which writes it next, goes behind our last copy out of it
    /// and our last panel. At rest it is in the state a window's buffer is
    /// presented in.
    pub(crate) fn stand_in(
        &self,
        graphics: &ID3D12CommandQueue,
        index: u32,
        back: &ID3D12Resource,
    ) -> Option<ID3D12Resource> {
        let mut own = held(&self.stand_ins);
        let index = index as usize;
        if own.textures.len() <= index {
            own.textures.resize_with(index + 1, || None);
        }
        // SAFETY: a plain query of the swap chain's buffer.
        let mut desc = unsafe { back.GetDesc() };
        let place = &mut own.textures[index];
        let fits = place.as_ref().is_some_and(|(texture, _)| {
            // SAFETY: a plain query of a texture of ours.
            let had = unsafe { texture.GetDesc() };
            (had.Width, had.Height, had.Format) == (desc.Width, desc.Height, desc.Format)
        });
        if !fits {
            desc.Alignment = 0;
            desc.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
            let made = crate::dlssfg::texture(&desc, D3D12_RESOURCE_STATE_PRESENT)?;
            if let Some((old, shown)) = place.replace((made, 0)) {
                // (The title's queue ran its last list into it before ours did.)
                self.wait_for(shown);
                drop(old);
            }
        }
        let (texture, shown) = place.as_ref()?;
        // SAFETY: a plain query, the title's queue and our fence.
        let told = unsafe {
            match to_wait_for(*shown, self.shared.load(Ordering::Acquire), self.fence.GetCompletedValue()) {
                Some(value) => graphics.Wait(&self.fence, value),
                None => Ok(()),
            }
        };
        if let Err(error) = told {
            crate::host::fail(format_args!(
                "present: the title's queue could not be told to wait ({error})"
            ));
        }
        Some(texture.clone())
    }

    /// `graphics` was sent the list that writes the stand-in of the window's
    /// buffer `back`, number `index`: our queue copies it there, and the
    /// buffer can be presented. Whether it does.
    pub(crate) fn put(
        &self,
        host: &crate::host::Host,
        graphics: &ID3D12CommandQueue,
        index: u32,
        back: &ID3D12Resource,
    ) -> bool {
        use crate::host::transition;
        let value = self.plain_sent.fetch_add(1, Ordering::AcqRel) + 1;
        // SAFETY: the title's queue, ours and a fence of ours.
        let told = unsafe {
            graphics
                .Signal(&self.plain, value)
                .and_then(|()| self.queue.Wait(&self.plain, value))
        };
        if let Err(error) = told {
            crate::host::fail(format_args!(
                "present: the window's queue could not be told to wait ({error})"
            ));
        }
        let mut own = held(&self.stand_ins);
        let StandIns { textures, lists } = &mut *own;
        let Some(Some((texture, shown))) = textures.get_mut(index as usize) else {
            return false;
        };
        // SAFETY: a plain query of our fence.
        let finished = unsafe { self.fence.GetCompletedValue() };
        let from = texture.clone();
        let record = |list: &ID3D12GraphicsCommandList| {
            let (rest, read, write) = (
                D3D12_RESOURCE_STATE_PRESENT,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                D3D12_RESOURCE_STATE_COPY_DEST,
            );
            // SAFETY: an open list of ours, a texture of ours and the window's
            // current buffer, both at rest.
            unsafe {
                list.ResourceBarrier(&[
                    transition(&from, rest, read),
                    transition(back, rest, write),
                ]);
                list.CopyResource(back, &from);
                list.ResourceBarrier(&[
                    transition(&from, read, rest),
                    transition(back, write, rest),
                ]);
            }
        };
        match crate::dlssfg::run_one(host, lists, finished, record, |list| Some(self.run(list))) {
            Some(sent) => {
                *shown = sent;
                true
            }
            None => false,
        }
    }

    /// Lets the stand-ins go, the window's buffers being about to: their size
    /// or format changes. What they were copied into was waited for.
    pub(crate) fn forget(&self) {
        self.settle();
        held(&self.stand_ins).textures.clear();
    }

    /// Waits until our queue has run all it was sent.
    pub(crate) fn settle(&self) {
        self.wait_for(self.sent.load(Ordering::Acquire));
    }

    /// Waits until our fence has reached `value`. What our queue still reads or
    /// writes cannot be let go, so the run ends if that takes two seconds. (The
    /// fence of a device that was taken away reads as if it had.)
    fn wait_for(&self, value: u64) {
        let until = Instant::now() + Duration::from_secs(2);
        // SAFETY: our fence.
        while unsafe { self.fence.GetCompletedValue() } < value {
            if Instant::now() >= until {
                crate::host::fail(format_args!("the window's queue did not run what it was sent in 2 s"));
            }
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

/// What the thread that shows the pictures rests on until it has something to
/// do.
pub(crate) struct Rest {
    /// Set when a fence asked for reaches its value.
    made: HANDLE,
    /// The last value asked for.
    asked: u64,
    timer: Option<HANDLE>,
}

// SAFETY: event and timer handles are usable from any thread.
unsafe impl Send for Rest {}

/// Set when the line of pictures changed: an event's handle, made once.
fn changed_event() -> HANDLE {
    static CHANGED: OnceLock<usize> = OnceLock::new();
    HANDLE(*CHANGED.get_or_init(|| event().0 as usize) as *mut std::ffi::c_void)
}

fn event() -> HANDLE {
    // SAFETY: plain creation of an event that resets itself.
    unsafe { windows::Win32::System::Threading::CreateEventW(None, false, false, None) }
        .unwrap_or_default()
}

/// The line of pictures changed: the thread that shows them looks at it again.
pub(crate) fn changed() {
    // SAFETY: our event, which lasts as long as the process.
    let _ = unsafe { windows::Win32::System::Threading::SetEvent(changed_event()) };
}

/// The last of a wait is spent looking at the clock: the timers the system has
/// are up to this late.
const LATE: Duration = Duration::from_micros(500);

impl Rest {
    pub(crate) fn new() -> Rest {
        use windows::Win32::System::Threading::{
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, TIMER_ALL_ACCESS,
        };
        // SAFETY: plain creation of a timer without a name.
        let timer = unsafe {
            CreateWaitableTimerExW(
                None,
                windows::core::PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        };
        Rest {
            made: event(),
            asked: 0,
            timer: timer.ok(),
        }
    }

    /// Rests until `until`, until `fence` reaches its value or until the line
    /// changed, whichever comes first; never for longer than a tenth of a
    /// second.
    pub(crate) fn rest(&mut self, until: Option<Instant>, fence: Option<(&ID3D12Fence, u64)>) {
        use windows::Win32::System::Threading::{SetWaitableTimer, WaitForMultipleObjects};
        let mut most = 100;
        let mut on = vec![changed_event()];
        if let Some((fence, value)) = fence {
            if self.asked != value {
                // SAFETY: a fence of the layer's and our event.
                if unsafe { fence.SetEventOnCompletion(value, self.made) }.is_ok() {
                    self.asked = value;
                } else {
                    most = 1;
                }
            }
            on.push(self.made);
        }
        if let Some(until) = until {
            let left = until.saturating_duration_since(Instant::now());
            if left <= LATE {
                while Instant::now() < until {
                    std::hint::spin_loop();
                }
                return;
            }
            let due = -i64::try_from((left - LATE).as_nanos() / 100)
                .unwrap_or(i64::MAX)
                .max(1);
            // SAFETY: our timer.
            match self.timer.filter(|timer| {
                unsafe { SetWaitableTimer(*timer, &due, 0, None, None, false) }.is_ok()
            }) {
                Some(timer) => on.push(timer),
                None => most = (left - LATE).as_millis().min(100) as u32,
            }
        }
        // SAFETY: handles of ours, which last as long as the process.
        unsafe { WaitForMultipleObjects(&on, false, most) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_gets_a_queue_unless_it_is_told_not_to() {
        assert_eq!(
            read(None),
            Some(Asked {
                always: false,
                high: true
            })
        );
        assert_eq!(
            read(Some("")),
            Some(Asked {
                always: false,
                high: true
            })
        );
        assert_eq!(read(Some(" 0 ")), None);
        assert_eq!(read(Some("off")), None);
        assert_eq!(
            read(Some("1")),
            Some(Asked {
                always: true,
                high: true
            })
        );
        assert_eq!(
            read(Some("Normal")),
            Some(Asked {
                always: false,
                high: false
            })
        );
    }

    #[test]
    fn the_title_goes_behind_our_last_copy_and_our_last_panel() {
        // Both have run, or there was none.
        assert_eq!(to_wait_for(0, 0, 0), None);
        assert_eq!(to_wait_for(7, 5, 7), None);
        // The copy out of the stand-in, a panel drawn since, or the later one.
        assert_eq!(to_wait_for(7, 5, 6), Some(7));
        assert_eq!(to_wait_for(3, 9, 6), Some(9));
        assert_eq!(to_wait_for(8, 9, 2), Some(9));
        // A device that was taken away: nothing is waited for.
        assert_eq!(to_wait_for(8, 9, u64::MAX), None);
    }

    #[test]
    fn a_rest_ends_at_its_time() {
        let mut rest = Rest::new();
        // The event is every test's and the line's: what it was set by before
        // is none of this one's.
        rest.rest(Some(Instant::now()), None);
        for ms in [3, 8, 13] {
            let until = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < until {
                rest.rest(Some(until), None);
            }
            assert!(
                until.elapsed() < Duration::from_millis(3),
                "{:?} late",
                until.elapsed()
            );
        }
    }

    #[test]
    fn a_change_ends_a_rest() {
        let mut rest = Rest::new();
        let started = Instant::now();
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(5));
            changed();
        });
        rest.rest(Some(started + Duration::from_millis(90)), None);
        assert!(
            started.elapsed() < Duration::from_millis(60),
            "{:?}",
            started.elapsed()
        );
    }
}
