//! Process-wide state the implementations need.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

static MAIN_IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);

/// Records where the title's main image is mapped. The title expects
/// `GetModuleHandle(NULL)` and friends to return this, not our own exe.
pub fn set_main_image(base: usize) {
    MAIN_IMAGE_BASE.store(base, Ordering::Release);
}

/// The `SizeOfImage` of the image mapped at `base` (from larpcity/larp#1525).
pub(crate) fn image_size(base: usize) -> usize {
    // SAFETY: a mapped image keeps its headers: `e_lfanew` at 0x3c, and the
    // 64-bit optional header's `SizeOfImage` at NT headers + 0x50.
    unsafe {
        let nt = base + ((base + 0x3c) as *const u32).read_unaligned() as usize;
        ((nt + 0x50) as *const u32).read_unaligned() as usize
    }
}

pub fn main_image() -> Option<usize> {
    match MAIN_IMAGE_BASE.load(Ordering::Acquire) {
        0 => None,
        base => Some(base),
    }
}

/// Original file of each title image we mapped, by base address.
static IMAGE_PATHS: Mutex<Vec<(usize, PathBuf)>> = Mutex::new(Vec::new());

/// Records the file a title image was mapped from: the title asks for its
/// own path (`GetModuleFileName`) to find its data, and must not get our
/// cache copy.
pub fn set_image_path(base: usize, path: &Path) {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut paths = IMAGE_PATHS.lock().unwrap_or_else(|e| e.into_inner());
    paths.retain(|(b, _)| *b != base);
    paths.push((base, path));
}

/// Forgets a title image that was unmapped again.
pub fn forget_image(base: usize) {
    let mut paths = IMAGE_PATHS.lock().unwrap_or_else(|e| e.into_inner());
    paths.retain(|(b, _)| *b != base);
}

pub fn image_path(base: usize) -> Option<PathBuf> {
    let paths = IMAGE_PATHS.lock().unwrap_or_else(|e| e.into_inner());
    paths
        .iter()
        .find(|(b, _)| *b == base)
        .map(|(_, p)| p.clone())
}

/// The title image whose original file is called `file` (any case).
pub fn image_named(file: &str) -> Option<usize> {
    let paths = IMAGE_PATHS.lock().unwrap_or_else(|e| e.into_inner());
    paths
        .iter()
        .find(|(_, p)| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(file)))
        .map(|(b, _)| *b)
}

/// Maps a title DLL the title loads itself (`LoadLibrary`) and returns its
/// base; `Ok(None)` if `file` is not one of the title's DLLs.
pub type TitleDllLoader = Box<dyn Fn(&str) -> Result<Option<usize>, String> + Send + Sync>;

static TITLE_DLL_LOADER: std::sync::OnceLock<TitleDllLoader> = std::sync::OnceLock::new();

/// Set once, by whoever mapped the title (it knows the folders and the
/// resolver); later calls are ignored.
pub fn set_title_dll_loader(loader: TitleDllLoader) {
    let _ = TITLE_DLL_LOADER.set(loader);
}

pub fn load_title_dll(file: &str) -> Result<Option<usize>, String> {
    TITLE_DLL_LOADER.get().map_or(Ok(None), |load| load(file))
}

/// What the title's manifest (`MicrosoftGame.config` beside its executable)
/// says about it, and where its persistent local storage lives.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Title {
    pub id: u32,
    /// The store's product id (empty if the manifest has none).
    pub store_id: String,
    /// Persistent local storage: our folder for it and the title's quota.
    /// Game saves live beside it ([`Title::saves`]).
    pub storage: PathBuf,
    pub storage_bytes: u64,
}

impl Title {
    /// Id, store id and storage quota from the manifest (zero or empty
    /// where it has none); the storage folder is left for the caller.
    pub fn from_manifest(text: &str) -> Title {
        let elements = elements(text);
        let get = |path: &str| {
            elements
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, text)| text.as_str())
        };
        let id = get("Game/TitleId")
            .filter(|v| v.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|v| u32::from_str_radix(v, 16).ok());
        let storage_mb = get("Game/PersistentLocalStorage/SizeMB").and_then(|v| v.parse().ok());
        Title {
            id: id.unwrap_or(0),
            store_id: get("Game/StoreId").unwrap_or_default().to_owned(),
            storage: PathBuf::new(),
            // Saturating: `SizeMB * 1 MiB` wraps in u64 once SizeMB >= 2^44
            // (for example 2^44 wraps to 0). Clamp overflowing manifests to
            // the largest MiB-aligned value below u64::MAX.
            storage_bytes: storage_mb
                .unwrap_or(0_u64)
                .checked_mul(1_u64 << 20)
                .unwrap_or(u64::MAX & !((1_u64 << 20) - 1)),
        }
    }

    /// Where game saves live: next to persistent local storage, under the
    /// data directory, never the cache.
    pub fn saves(&self) -> PathBuf {
        self.storage.with_file_name("saves")
    }

    /// The layer's settings file for the title (`crate::settings`): beside
    /// the saves. `VODKA_SETTINGS_FILE` gives it another name there.
    pub fn settings_file(&self) -> PathBuf {
        let asked = std::env::var("VODKA_SETTINGS_FILE").ok();
        self.storage.with_file_name(settings_name(asked.as_deref()))
    }
}

/// The settings file's name: the one asked for if it is a plain `.ini` file name, else `settings.ini`. Two engines
/// over the same saves then keep their own settings: what one chooses (frame generation on, a window) does not start
/// the other.
fn settings_name(asked: Option<&str>) -> &str {
    let plain = |name: &&str| {
        let ini = name.len() > 4 && name.to_ascii_lowercase().ends_with(".ini");
        ini && !name.starts_with('.') && !name.contains(['/', '\\', ':'])
    };
    asked.map(str::trim).filter(plain).unwrap_or("settings.ini")
}

/// Each element of an XML text as its path from the root (`Game/TitleId`)
/// and its trimmed text up to the first child, the predefined entities
/// decoded; comments, CDATA sections, declarations and attributes are
/// skipped.
fn elements(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut path: Vec<&str> = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        rest = &rest[open..];
        let end = if rest.starts_with("<!--") {
            rest.find("-->").map(|e| e + 3)
        } else if rest.starts_with("<![CDATA[") {
            rest.find("]]>").map(|e| e + 3)
        } else {
            rest.find('>').map(|e| e + 1)
        };
        let Some(end) = end else { break };
        let tag = &rest[1..end - 1];
        rest = &rest[end..];
        if tag.starts_with(['!', '?']) {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            if let Some(at) = path.iter().rposition(|n| *n == name.trim()) {
                path.truncate(at);
            }
            continue;
        }
        let closed = tag.ends_with('/');
        let name = tag
            .trim_end_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("");
        path.push(name);
        let body = rest[..rest.find('<').unwrap_or(rest.len())].trim();
        let body = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&amp;", "&")]
            .iter()
            .fold(body.to_owned(), |b, (entity, c)| b.replace(entity, c));
        out.push((path.join("/"), body));
        if closed {
            path.pop();
        }
    }
    out
}

static TITLE: Mutex<Option<Title>> = Mutex::new(None);

pub fn set_title(title: Title) {
    *TITLE.lock().unwrap_or_else(|e| e.into_inner()) = Some(title);
}

/// The running title; the default (id 0, no storage) until set.
pub fn title() -> Title {
    TITLE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

/// Titles pace themselves with short waits (about 4 ms per 5.3 ms mixer
/// block). Keep millisecond timers even when the window is occluded.
pub fn use_console_timers() {
    use windows_sys::Win32::Media::timeBeginPeriod;

    disable_ecoqos();
    // SAFETY: process-wide timer resolution request.
    unsafe {
        timeBeginPeriod(1);
    }
}

/// LARP_DISABLE_ECOQOS=0 leaves execution speed to Windows while retaining
/// the timer request. Supply the entire control mask in one process update.
fn disable_ecoqos() {
    let setting = std::env::var("LARP_DISABLE_ECOQOS").ok();
    configure_throttling(setting.as_deref(), set_power_throttling);
}

fn configure_throttling(setting: Option<&str>, mut apply: impl FnMut(u32) -> bool) {
    use windows_sys::Win32::System::Threading::{
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED as SPEED,
        PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION as TIMER,
    };
    if setting.map(str::trim) == Some("0") {
        apply(TIMER);
    } else if !apply(SPEED | TIMER) {
        // If the combined update is rejected, apply each opt-out independently
        // so the 1 ms mixer timer opt-out is never dropped silently.
        apply(SPEED);
        apply(TIMER);
    }
}

fn set_power_throttling(mask: u32) -> bool {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation,
    };
    let keep = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: mask,
        StateMask: 0,
    };
    // SAFETY: the current process pseudo-handle and state are valid for this call.
    let ok = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const keep).cast(),
            size_of_val(&keep) as u32,
        )
    };
    if ok == 0 {
        let error = std::io::Error::last_os_error();
        tracing::debug!(mask, %error, "could not set process power throttling");
    }
    ok != 0
}

#[cfg(test)]
#[test]
fn ecoqos_opt_out_preserves_timers_and_handles_older_windows() {
    use windows_sys::Win32::System::Threading::{
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED as SPEED,
        PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION as TIMER,
    };
    let masks = |setting, success| {
        let mut calls = Vec::new();
        configure_throttling(setting, |mask| {
            calls.push(mask);
            success
        });
        calls
    };
    assert_eq!(masks(None, true), [SPEED | TIMER]);
    assert_eq!(masks(Some("1"), false), [SPEED | TIMER, SPEED, TIMER]);
    assert_eq!(masks(Some(" 0 "), true), [TIMER]);
    assert_eq!(masks(Some("0"), false), [TIMER]);
}

#[cfg(test)]
mod title_id_tests {
    use super::{Title, settings_name};

    fn id(text: &str) -> u32 {
        Title::from_manifest(&format!("<Game><TitleId>{text}</TitleId></Game>")).id
    }

    #[test]
    fn title_id_is_plain_hex() {
        assert_eq!(id("4D5307E6"), 0x4D5307E6);
        assert_eq!(id("1f"), 0x1F);
        // from_str_radix accepts a leading sign; a title id has none.
        assert_eq!(id("+1F"), 0);
        assert_eq!(id("+"), 0);
    }

    #[test]
    fn the_settings_file_can_have_its_own_name() {
        assert_eq!(settings_name(Some("ajustes-lite-amd.ini")), "ajustes-lite-amd.ini");
        assert_eq!(settings_name(Some(" Otro.INI ")), "Otro.INI");
        // Never a path, nor a file that is not settings: the folder holds the saves.
        assert_eq!(settings_name(None), "settings.ini");
        for asked in ["", "..\\x.ini", "a\\b.ini", "a/b.ini", "C:x.ini", ".ini", "..ini", "saves"] {
            assert_eq!(settings_name(Some(asked)), "settings.ini", "{asked}");
        }
        let title = Title { storage: "data/00AB4321/storage".into(), ..Default::default() };
        assert_eq!(title.settings_file(), std::path::Path::new("data/00AB4321/settings.ini"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_manifest_storage_mb_sane_values_unchanged() {
        let manifest = "<Game><PersistentLocalStorage><SizeMB>2048</SizeMB></PersistentLocalStorage></Game>";
        let title = Title::from_manifest(manifest);
        assert_eq!(title.storage_bytes, 2048 * (1_u64 << 20));

        let empty = "<Game></Game>";
        assert_eq!(Title::from_manifest(empty).storage_bytes, 0);
    }

    #[test]
    fn from_manifest_storage_mb_overflow_saturates() {
        const MAX_ALIGNED: u64 = 18_446_744_073_708_503_040; // 0xfffffffffff00000

        // Highest non-overflowing value: (1 << 44) - 1.
        let at_limit =
            "<Game><PersistentLocalStorage><SizeMB>17592186044415</SizeMB></PersistentLocalStorage></Game>";
        assert_eq!(Title::from_manifest(at_limit).storage_bytes, MAX_ALIGNED);

        // First overflowing value: 1 << 44 (wrapping `<< 20` produced 0).
        let first_overflow =
            "<Game><PersistentLocalStorage><SizeMB>17592186044416</SizeMB></PersistentLocalStorage></Game>";
        assert_eq!(
            Title::from_manifest(first_overflow).storage_bytes,
            MAX_ALIGNED
        );

        // Value above the boundary: (1 << 44) + 1 (wrapping `<< 20` produced 1 MiB).
        let above_overflow =
            "<Game><PersistentLocalStorage><SizeMB>17592186044417</SizeMB></PersistentLocalStorage></Game>";
        assert_eq!(
            Title::from_manifest(above_overflow).storage_bytes,
            MAX_ALIGNED
        );

        // u64::MAX also saturates to the largest MiB-aligned value.
        let max_u64 =
            "<Game><PersistentLocalStorage><SizeMB>18446744073709551615</SizeMB></PersistentLocalStorage></Game>";
        assert_eq!(Title::from_manifest(max_u64).storage_bytes, MAX_ALIGNED);
    }
}
