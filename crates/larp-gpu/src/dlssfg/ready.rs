//! How evenly the pictures come (diagnostics and compare builds,
//! `LARP_FG_TIMES=1`): when the card had run the list that puts each into the
//! swap chain's buffer, which is when it can be shown at the earliest. Every
//! five seconds, the time from a generated picture to the title's own, from
//! that to the next generated one, and from each one's submission to then.

use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Fence;

use super::Shown;

struct Sent {
    fence: ID3D12Fence,
    value: u64,
    shown: Shown,
    at: Instant,
}

// SAFETY: a fence is free-threaded.
unsafe impl Send for Sent {}

/// The list that puts `shown` into the window's buffer was sent, with `value`
/// of `fence` behind it.
pub(super) fn sent(fence: &ID3D12Fence, value: u64, shown: Shown) {
    static TO: OnceLock<Option<std::sync::Mutex<Sender<Sent>>>> = OnceLock::new();
    let to = TO.get_or_init(|| {
        if std::env::var_os("LARP_FG_TIMES").is_none_or(|v| v != "1") {
            return None;
        }
        let (to, from) = channel();
        std::thread::Builder::new().name("larp-frame-ready".into()).spawn(move || watch(from)).ok()?;
        Some(std::sync::Mutex::new(to))
    });
    if let Some(to) = to {
        let _ = super::held(to).send(Sent { fence: fence.clone(), value, shown, at: Instant::now() });
    }
}

fn watch(from: Receiver<Sent>) {
    crate::host::frame_thread();
    let mut last: Option<(Instant, bool)> = None;
    // To the title's own, to a generated one; behind their submissions
    // by as much: generated, own.
    let mut times: [Vec<f64>; 4] = Default::default();
    let mut said = Instant::now();
    for Sent { fence, value, shown, at } in from {
        // SAFETY: our fence; without an event the call returns once the
        // value is reached.
        if unsafe { fence.SetEventOnCompletion(value, windows::Win32::Foundation::HANDLE::default()) }.is_err() {
            return;
        }
        let now = Instant::now();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let own = shown == Shown::Kept;
        if let Some((before, was_own)) = last.replace((now, own))
            && was_own != own
        {
            times[usize::from(!own)].push(ms(now - before));
        }
        times[2 + usize::from(own)].push(ms(now - at));
        if said.elapsed() >= Duration::from_secs(5) {
            said = now;
            let line = |v: &mut Vec<f64>| {
                v.sort_unstable_by(f64::total_cmp);
                let at = |part: f64| v.get(((v.len() as f64 - 1.0) * part) as usize).copied().unwrap_or(0.0);
                let line = format!("{:.1} ms ({:.1} to {:.1})", at(0.5), at(0.05), at(0.95));
                v.clear();
                line
            };
            let [own, generated, behind_generated, behind_own] = times.each_mut().map(line);
            tracing::info!(
                own,
                generated,
                behind_generated,
                behind_own,
                "frame generation: pictures ready, from the generated one to the title's own and from that to \
                 the next generated one, and behind their submissions (median, 5th to 95th percentile)"
            );
        }
    }
}
