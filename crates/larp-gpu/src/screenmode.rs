//! The screen in the picture's own size while the title runs.
//!
//! The title draws a picture of a fixed size (`LARP_RESOLUTION`, 1920x1080)
//! and the window is fitted to the screen as Windows has it. On a desktop
//! kept smaller than that (a 4:3 mode for another game, say) the window
//! system shrinks every finished picture into the smaller screen and the
//! monitor stretches the result back: a 1920x1080 picture on a 1280x960
//! desktop is shown with 1280x720 of its pixels. It also holds every present
//! to the fixed refresh, since a picture larger than its screen is presented
//! without tearing (`crate::host`, where the swap chain is made), so a
//! screen of variable refresh follows nothing.
//!
//! [`match_picture`] changes the mode for this process alone
//! (`CDS_FULLSCREEN`): nothing is written to the registry, and Windows goes
//! back to the desktop's own mode when the process ends, however it ends.
//! It runs before the title does, so no window of the title's is there to be
//! told of the change by a thread that waits for ours.
//!
//! `LARP_SCREEN_MATCH=0` (or `off`, `false`) leaves the screen as it is.

use windows::Win32::Graphics::Gdi::{
    CDS_FULLSCREEN, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL, DM_BITSPERPEL, DM_DISPLAYFREQUENCY,
    DM_INTERLACED, DM_PELSHEIGHT, DM_PELSWIDTH, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE, EnumDisplaySettingsW,
};
use windows::core::PCWSTR;

/// A mode of a screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mode {
    width: u32,
    height: u32,
    hz: u32,
    bits: u32,
    interlaced: bool,
}

/// The mode to show a `picture` in on a screen that is in mode `now` and
/// lists `modes`: the picture's own size, where the screen is smaller than
/// it, at the refresh rate it has now or else the highest one. `None` to
/// leave the screen as it is: it shows the whole picture already, or it has
/// no such mode.
fn pick(now: Mode, picture: (u32, u32), modes: &[Mode]) -> Option<Mode> {
    if now.width >= picture.0 && now.height >= picture.1 {
        return None;
    }
    modes
        .iter()
        .copied()
        .filter(|m| (m.width, m.height) == picture && m.bits == 32 && !m.interlaced)
        .max_by_key(|m| (m.hz == now.hz, m.hz))
}

/// Whether `LARP_SCREEN_MATCH` leaves the screen's mode to us: yes unless it
/// says no.
fn wanted(value: Option<&str>) -> bool {
    !value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// Mode `which` of the main screen, if it has one.
fn mode(which: ENUM_DISPLAY_SETTINGS_MODE) -> Option<Mode> {
    let mut read = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    // SAFETY: fills our structure, whose size it says; no name is the main screen's.
    if !unsafe { EnumDisplaySettingsW(PCWSTR::null(), which, &mut read) }.as_bool() {
        return None;
    }
    // SAFETY: for a screen's mode the union holds its flags.
    let flags = unsafe { read.Anonymous2.dmDisplayFlags };
    Some(Mode {
        width: read.dmPelsWidth,
        height: read.dmPelsHeight,
        hz: read.dmDisplayFrequency,
        bits: read.dmBitsPerPel,
        interlaced: flags & DM_INTERLACED.0 != 0,
    })
}

/// Puts the main screen in the size of the title's `picture` until this
/// process ends, where its desktop is kept smaller (the module's text).
/// Called before the title runs.
pub fn match_picture(picture: (u32, u32)) {
    let Some(now) = mode(ENUM_CURRENT_SETTINGS) else { return };
    if !wanted(std::env::var("LARP_SCREEN_MATCH").ok().as_deref()) {
        tracing::info!(?now, "screen: left in the desktop's mode (LARP_SCREEN_MATCH)");
        return;
    }
    let modes: Vec<Mode> = (0..).map_while(|i| mode(ENUM_DISPLAY_SETTINGS_MODE(i))).collect();
    let Some(to) = pick(now, picture, &modes) else {
        if now.width < picture.0 || now.height < picture.1 {
            tracing::warn!(?now, ?picture, "screen: smaller than the picture, and it lists no mode of its size");
        }
        return;
    };
    let asked = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        dmFields: DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL | DM_DISPLAYFREQUENCY,
        dmPelsWidth: to.width,
        dmPelsHeight: to.height,
        dmBitsPerPel: to.bits,
        dmDisplayFrequency: to.hz,
        ..Default::default()
    };
    // SAFETY: a mode the screen listed, for as long as this process runs.
    let done = unsafe { ChangeDisplaySettingsExW(PCWSTR::null(), Some(&asked), None, CDS_FULLSCREEN, None) };
    if done == DISP_CHANGE_SUCCESSFUL {
        tracing::info!(from = ?now, ?to, "screen: in the picture's size while the title runs (LARP_SCREEN_MATCH=0 leaves it)");
    } else {
        tracing::warn!(?now, ?to, answer = done.0, "screen: the mode was not changed");
    }
}

#[cfg(test)]
mod tests {
    use super::{Mode, pick, wanted};

    const fn mode(width: u32, height: u32, hz: u32) -> Mode {
        Mode { width, height, hz, bits: 32, interlaced: false }
    }

    const FULL_HD: (u32, u32) = (1920, 1080);

    #[test]
    fn a_smaller_screen_gets_the_pictures_size_at_the_rate_it_has() {
        let modes = [mode(1280, 960, 165), mode(1920, 1080, 60), mode(1920, 1080, 165), mode(1920, 1080, 144)];
        assert_eq!(pick(mode(1280, 960, 165), FULL_HD, &modes), Some(mode(1920, 1080, 165)));
        assert_eq!(pick(mode(1280, 960, 144), FULL_HD, &modes), Some(mode(1920, 1080, 144)));
    }

    #[test]
    fn without_that_rate_the_highest_one_is_taken() {
        let modes = [mode(1920, 1080, 60), mode(1920, 1080, 144), mode(1920, 1080, 120)];
        assert_eq!(pick(mode(1280, 960, 165), FULL_HD, &modes), Some(mode(1920, 1080, 144)));
    }

    #[test]
    fn a_screen_that_shows_the_whole_picture_is_left_alone() {
        let modes = [mode(1920, 1080, 165), mode(2560, 1440, 165)];
        for now in [mode(1920, 1080, 60), mode(1920, 1200, 60), mode(2560, 1440, 165)] {
            assert_eq!(pick(now, FULL_HD, &modes), None, "{now:?}");
        }
    }

    #[test]
    fn a_screen_short_on_one_side_alone_is_changed_too() {
        let modes = [mode(1600, 1200, 60), mode(1920, 1080, 60)];
        assert_eq!(pick(mode(1600, 1200, 60), FULL_HD, &modes), Some(mode(1920, 1080, 60)));
    }

    #[test]
    fn a_screen_without_the_pictures_size_is_left_alone() {
        let modes = [mode(1280, 720, 60), mode(1366, 768, 60), mode(2560, 1440, 60)];
        assert_eq!(pick(mode(1366, 768, 60), FULL_HD, &modes), None);
        assert_eq!(pick(mode(1366, 768, 60), FULL_HD, &[]), None);
    }

    #[test]
    fn interlaced_modes_and_fewer_colours_are_not_taken() {
        let half = Mode { interlaced: true, ..mode(1920, 1080, 165) };
        let few = Mode { bits: 16, ..mode(1920, 1080, 165) };
        assert_eq!(pick(mode(1280, 960, 165), FULL_HD, &[half, few]), None);
        let modes = [half, few, mode(1920, 1080, 60)];
        assert_eq!(pick(mode(1280, 960, 165), FULL_HD, &modes), Some(mode(1920, 1080, 60)));
    }

    #[test]
    fn it_is_on_unless_told_otherwise() {
        for on in [None, Some("1"), Some("on"), Some(""), Some(" yes ")] {
            assert!(wanted(on), "{on:?}");
        }
        for off in ["0", "off", " OFF ", "false", "no"] {
            assert!(!wanted(Some(off)), "{off}");
        }
    }
}
