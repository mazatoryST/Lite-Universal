//! `LARP_READ_TRACE=<file>`: a line for every file the title opens and for
//! every read of one, to see what the disk is asked for and what it costs.
//! Off without it: the calls below are one load of a flag.
//!
//! `o,<us>,<file>,<flags>,<path>` a file opened (`<file>` is its handle for
//! the title's own reads, `d<n>` for a DirectStorage one);
//! `r,<us>,<kind>,<thread>,<file>,<offset>,<bytes>,<us taken>` a read: `s`
//! the title's own `ReadFile`, `d` a DirectStorage worker's. Times count
//! from the first line.

use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type Out = Mutex<std::io::BufWriter<std::fs::File>>;

fn out() -> Option<&'static (Out, Instant)> {
    static OUT: OnceLock<Option<(Out, Instant)>> = OnceLock::new();
    OUT.get_or_init(|| {
        let path = std::env::var_os("LARP_READ_TRACE")?;
        let file = std::fs::File::create(path).ok()?;
        Some((Mutex::new(std::io::BufWriter::with_capacity(1 << 20, file)), Instant::now()))
    })
    .as_ref()
}

pub(crate) fn on() -> bool {
    out().is_some()
}

fn line(write: impl FnOnce(&mut std::io::BufWriter<std::fs::File>, u128)) {
    let Some((out, start)) = out() else { return };
    let at = start.elapsed().as_micros();
    write(&mut out.lock().unwrap_or_else(|e| e.into_inner()), at);
}

pub(crate) fn opened(file: impl std::fmt::Display, flags: u32, path: &str) {
    line(|out, at| {
        let _ = writeln!(out, "o,{at},{file},{flags:#x},{path}");
        let _ = out.flush();
    });
}

pub(crate) fn read(kind: char, file: impl std::fmt::Display, offset: u64, bytes: usize, took: Duration) {
    // SAFETY: plain call.
    let thread = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    line(|out, at| {
        let _ = writeln!(out, "r,{at},{kind},{thread},{file},{offset},{bytes},{}", took.as_micros());
    });
}
