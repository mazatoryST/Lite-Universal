//! Lite-Universal's two editions: the same engine under the name and the
//! colours of the cards each is set up for. The launcher says which one a run
//! is in `LITE_EDITION`; the card itself is told apart by the engine, never here.

use std::sync::OnceLock;

use crate::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edition {
    Amd,
    Nvidia,
}

impl Edition {
    pub const ALL: [Self; 2] = [Self::Amd, Self::Nvidia];

    fn read(value: Option<&str>) -> Self {
        match value {
            Some(v) if v.trim().eq_ignore_ascii_case("nvidia") => Self::Nvidia,
            _ => Self::Amd,
        }
    }

    /// The name the panels, the window and the messages show.
    pub fn name(self) -> &'static str {
        match self {
            Self::Amd => "Lite-AMD",
            Self::Nvidia => "Lite-NVIDIA",
        }
    }

    pub fn theme(self) -> Theme {
        match self {
            Self::Amd => Theme::LITE_AMD,
            Self::Nvidia => Theme::LITE_NVIDIA,
        }
    }
}

/// The edition of this run.
pub fn edition() -> Edition {
    static EDITION: OnceLock<Edition> = OnceLock::new();
    *EDITION.get_or_init(|| Edition::read(std::env::var("LITE_EDITION").ok().as_deref()))
}

/// The name the panels show, beside the version.
pub fn brand() -> &'static str {
    edition().name()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_launcher_picks_the_edition_and_amd_is_the_one_without_it() {
        for said in ["nvidia", "NVIDIA", " Nvidia "] {
            assert_eq!(Edition::read(Some(said)), Edition::Nvidia, "{said}");
        }
        for said in [None, Some(""), Some("amd"), Some("AMD"), Some("intel")] {
            assert_eq!(Edition::read(said), Edition::Amd, "{said:?}");
        }
    }

    /// Red and green, as the cards' makers: the accent's strongest channel says which.
    #[test]
    fn each_edition_has_its_name_and_colour() {
        let strongest = |e: Edition| (0..3).max_by_key(|&i| e.theme().accent.0[i]).unwrap();
        assert_eq!((Edition::Amd.name(), strongest(Edition::Amd)), ("Lite-AMD", 0));
        assert_eq!((Edition::Nvidia.name(), strongest(Edition::Nvidia)), ("Lite-NVIDIA", 1));
    }
}
