//! What Windows can still add to the memory it hands out. Its limit is the RAM plus the page files as they are now,
//! and a page file grows by itself up to its maximum while its disk has room: with 0.8 GB left and a file of 4 GB that
//! may grow to 16, the title is not about to run out (a session of 2026-12-20 was told so for a minute).

use std::path::Path;
use std::sync::OnceLock;

use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

const GB: u64 = 1 << 30;
/// Bytes of its disk a page file is taken to leave free.
const LEFT_FREE: u64 = GB;

/// A page file as it is set: its disk's root and its maximum in bytes (`None`: Windows chooses its size).
#[derive(Debug, Clone, PartialEq, Eq)]
struct File {
    root: String,
    most: Option<u64>,
}

/// The `PagingFiles` lines: a path, then its first and its greatest size in MiB, both 0 or missing when Windows
/// chooses. `?:` for the disk is Windows choosing that too: the system's.
fn parse(lines: &str, system: &str) -> Vec<File> {
    let file = |line: &str| {
        let mut words = line.split_whitespace();
        let root = match words.next()?.get(..2)? {
            "?:" => system.to_owned(),
            disk => disk.to_owned(),
        };
        let most = words.nth(1).and_then(|mb| mb.parse::<u64>().ok()).filter(|&mb| mb > 0);
        Some(File { root: root + "\\", most: most.map(|mb| mb << 20) })
    };
    lines.split('\0').filter_map(file).collect()
}

/// The greatest size Windows lets a file it sizes itself reach: three times the RAM, an eighth of its disk at most.
fn chosen(ram: u64, disk: u64) -> u64 {
    (3 * ram).max(4 * GB).min(disk / 8)
}

/// Bytes the page files, `now` bytes together, can still grow; `files` are each one's maximum and its disk's free
/// bytes.
fn room(now: u64, files: &[(u64, u64)]) -> u64 {
    let most: u64 = files.iter().map(|&(most, _)| most).sum();
    let free: u64 = files.iter().map(|&(_, free)| free.saturating_sub(LEFT_FREE)).sum();
    most.saturating_sub(now).min(free)
}

/// The bytes Windows can still add to its limit by itself; 0 when that is not known.
pub(crate) fn can_grow() -> u64 {
    static FILES: OnceLock<Vec<File>> = OnceLock::new();
    let files = FILES.get_or_init(|| {
        let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        parse(&paging_files().unwrap_or_default(), &system)
    });
    let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: a writable structure of the size it declares.
    if files.is_empty() || unsafe { GlobalMemoryStatusEx(&mut memory) } == 0 {
        return 0;
    }
    let sized: Vec<(u64, u64)> = files
        .iter()
        .filter_map(|file| {
            let (free, total) = disk(Path::new(&file.root))?;
            Some((file.most.unwrap_or_else(|| chosen(memory.ullTotalPhys, total)), free))
        })
        .collect();
    room(memory.ullTotalPageFile.saturating_sub(memory.ullTotalPhys), &sized)
}

/// A disk's free bytes and its size.
fn disk(root: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let root: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
    let (mut total, mut free) = (0, 0);
    // SAFETY: a terminated path and two live outputs.
    let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), std::ptr::null_mut(), &mut total, &mut free) } != 0;
    ok.then_some((free, total))
}

/// The page files Windows is set to use, as the registry has them (each line ends in a NUL).
fn paging_files() -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_MULTI_SZ, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management");
    let value = wide("PagingFiles");
    let mut text = vec![0u16; 2048];
    let mut bytes = (text.len() * 2) as u32;
    // SAFETY: terminated strings and a buffer of `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_MULTI_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    (status == 0).then(|| String::from_utf16_lossy(&text[..(bytes as usize / 2).min(text.len())]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_windows_can_still_add_counts() {
        // 4 GB now, 16 at most, 30 free on its disk.
        assert_eq!(room(4 * GB, &[(16 * GB, 30 * GB)]), 12 * GB);
        // A disk with less room stops it, one full gives nothing.
        assert_eq!(room(4 * GB, &[(16 * GB, 6 * GB)]), 5 * GB);
        assert_eq!(room(4 * GB, &[(16 * GB, GB / 2)]), 0);
        // At its maximum, or past what is set, it does not grow.
        assert_eq!(room(16 * GB, &[(16 * GB, 30 * GB)]), 0);
        assert_eq!(room(20 * GB, &[(16 * GB, 30 * GB)]), 0);
        assert_eq!(room(8 * GB, &[(16 * GB, 30 * GB), (8 * GB, 100 * GB)]), 16 * GB);
        assert_eq!(room(0, &[]), 0);
    }

    #[test]
    fn the_registry_says_each_files_maximum() {
        let file = |root: &str, most: Option<u64>| File { root: root.into(), most };
        assert_eq!(parse("C:\\pagefile.sys 4096 16384\0\0", "C:"), [file("C:\\", Some(16 * GB))]);
        let two = parse("D:\\pagefile.sys 0 0\0E:\\pagefile.sys 1024 2048\0\0", "C:");
        assert_eq!(two, [file("D:\\", None), file("E:\\", Some(2 * GB))]);
        assert_eq!(parse("?:\\pagefile.sys\0\0", "C:"), [file("C:\\", None)]);
        assert_eq!(parse("\0", "C:"), []);
    }

    #[test]
    fn a_file_windows_sizes_is_an_eighth_of_its_disk_at_most() {
        assert_eq!(chosen(32 * GB, 224 * GB), 28 * GB);
        assert_eq!(chosen(16 * GB, 2048 * GB), 48 * GB);
        assert_eq!(chosen(GB, 2048 * GB), 4 * GB);
    }

    #[test]
    fn this_pc_answers() {
        let files = parse(&paging_files().expect("the registry names the page files"), "C:");
        // No page file at all is a choice too; one that is there has a disk that answers.
        for file in &files {
            let (free, total) = disk(Path::new(&file.root)).expect("a page file's disk");
            assert!(free <= total && total > 0);
        }
        assert!(can_grow() < 1 << 44);
    }
}
