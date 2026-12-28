//! Appearance themes. The original application keeps a single light theme
//! ("Swiss" white with orange accents); the theme type and palette slot stay
//! in place so another theme can be added without touching call sites, while
//! unknown or unavailable themes always fall back to the light palette.
use dashao_huo::tr;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Light,
    Dark,
}

impl Theme {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }

    /// Only the original light theme is exposed today. Dark is parsed so old
    /// or hand-edited settings stay readable, but it is never applied.
    pub fn available(self) -> bool {
        matches!(self, Self::Light)
    }

    pub fn effective(self) -> Self {
        if self.available() { self } else { Self::Light }
    }

    pub fn label(self) -> &'static str {
        match self.effective() {
            Self::Light => tr!("白色"),
            Self::Dark => tr!("极夜深色"),
        }
    }
}

/// Colour roles used by the interface. Values mirror the original Swiss light
/// palette; a future theme fills the same roles with a different palette.
pub struct Palette {
    pub ink: u32,
    pub muted: u32,
    pub orange: u32,
    pub rust: u32,
    pub tint: u32,
    pub side: u32,
    pub line: u32,
    pub white: u32,
    pub body: u32,
    pub border_soft: u32,
    pub control_hover: u32,
    pub control_active: u32,
    pub subtle_hover: u32,
    pub row_hover: u32,
    pub surface: u32,
    pub ready: u32,
    pub action_muted: u32,
    pub orange_hover: u32,
}

pub const LIGHT: Palette = Palette {
    ink: 0x1d2028,
    muted: 0x697281,
    orange: 0xff5000,
    rust: 0xc43b08,
    tint: 0xffede2,
    side: 0xf8f8f7,
    line: 0xe6e8ec,
    white: 0xffffff,
    body: 0x575651,
    border_soft: 0xf2f1ef,
    control_hover: 0xecebe8,
    control_active: 0xe5e4e1,
    subtle_hover: 0xf9f8f6,
    row_hover: 0xf6f7f9,
    surface: 0xfafaf9,
    ready: 0x29936f,
    action_muted: 0xb8b6b2,
    orange_hover: 0xe74500,
};

static ACTIVE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Records the resolved theme chosen at startup. Unavailable themes are stored
/// as Light, so every later palette lookup uses a supported theme.
pub fn set_active(theme: Theme) {
    let value = match theme.effective() {
        Theme::Light => 0,
        Theme::Dark => 1,
    };
    ACTIVE.store(value, std::sync::atomic::Ordering::Relaxed);
}

pub fn active() -> Theme {
    if ACTIVE.load(std::sync::atomic::Ordering::Relaxed) == 1 {
        Theme::Dark
    } else {
        Theme::Light
    }
}

pub fn palette() -> &'static Palette {
    match active() {
        Theme::Light => &LIGHT,
        Theme::Dark => &LIGHT,
    }
}

#[cfg(test)]
mod tests {
    use super::{LIGHT, Theme, active, palette, set_active};

    #[core::prelude::v1::test]
    fn only_the_light_theme_is_available_and_dark_falls_back() {
        assert!(Theme::Light.available());
        assert!(!Theme::Dark.available());
        assert_eq!(Theme::Dark.effective(), Theme::Light);
        assert_eq!(Theme::parse("Light"), Some(Theme::Light));
        assert_eq!(Theme::parse("dark"), Some(Theme::Dark));
        assert_eq!(Theme::parse("blue"), None);
        set_active(Theme::Dark);
        assert_eq!(active(), Theme::Light);
        assert_eq!(palette().ink, LIGHT.ink);
        assert_eq!(Theme::Light.label(), "白色");
    }
}
