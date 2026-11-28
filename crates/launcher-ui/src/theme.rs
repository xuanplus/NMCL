//! 三套界面主题 Token：浅色、Win11 深色、高对比度。

use std::sync::atomic::{AtomicU8, Ordering};

use launcher_core::ThemeMode;

static MODE: AtomicU8 = AtomicU8::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeKind {
    Light,
    Dark,
    HighContrast,
}

impl ThemeKind {
    fn code(self) -> u8 {
        match self {
            Self::Light => 0,
            Self::Dark => 1,
            Self::HighContrast => 2,
        }
    }

    fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Dark,
            2 => Self::HighContrast,
            _ => Self::Light,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg: u32,
    pub sidebar: u32,
    pub surface: u32,
    pub surface_alt: u32,
    pub control: u32,
    pub control_hover: u32,
    pub selected: u32,
    pub selected_text: u32,
    pub text: u32,
    pub text_secondary: u32,
    pub muted: u32,
    pub disabled: u32,
    pub line: u32,
    pub line_soft: u32,
    pub accent: u32,
    pub accent_dark: u32,
    pub on_accent: u32,
    pub danger: u32,
    pub danger_dark: u32,
    pub warning_bg: u32,
    pub warning_border: u32,
    pub warning_text: u32,
    pub track: u32,
    pub overlay: u32,
}

pub const LIGHT: Palette = Palette {
    bg: 0xf4f6fb,
    sidebar: 0xeef3fb,
    surface: 0xffffff,
    surface_alt: 0xf8fafc,
    control: 0xf1f4fa,
    control_hover: 0xe3ebf7,
    selected: 0xe8f7f3,
    selected_text: 0x0b7c72,
    text: 0x1f2937,
    text_secondary: 0x3f4a5f,
    muted: 0x64748b,
    disabled: 0xa0aec4,
    line: 0xdde4f0,
    line_soft: 0xeef2f8,
    accent: 0x0f9d8f,
    accent_dark: 0x0b7c72,
    on_accent: 0xffffff,
    danger: 0xdc2626,
    danger_dark: 0xb91c1c,
    warning_bg: 0xfff7ed,
    warning_border: 0xfde8c8,
    warning_text: 0x9a5b12,
    track: 0xe6ecf6,
    overlay: 0x0f172a80,
};

pub const DARK: Palette = Palette {
    bg: 0x1c1c1c,
    sidebar: 0x202020,
    surface: 0x272727,
    surface_alt: 0x2e2e2e,
    control: 0x323232,
    control_hover: 0x3a3a3a,
    selected: 0x2c4a45,
    selected_text: 0x7fe3d4,
    text: 0xf5f5f5,
    text_secondary: 0xd4d4d4,
    muted: 0xaaaaaa,
    disabled: 0x777777,
    line: 0x3d3d3d,
    line_soft: 0x343434,
    accent: 0x2dd4bf,
    accent_dark: 0x14b8a6,
    on_accent: 0x08201d,
    danger: 0xf87171,
    danger_dark: 0xef4444,
    warning_bg: 0x3a2c13,
    warning_border: 0x6b5124,
    warning_text: 0xf3c77a,
    track: 0x3a3a3a,
    overlay: 0x000000b0,
};

pub const HIGH_CONTRAST: Palette = Palette {
    bg: 0xffffff,
    sidebar: 0xf2f2f2,
    surface: 0xffffff,
    surface_alt: 0xf7f7f7,
    control: 0xededed,
    control_hover: 0xdcdcdc,
    selected: 0xdbeafe,
    selected_text: 0x0000cc,
    text: 0x000000,
    text_secondary: 0x111111,
    muted: 0x1f2937,
    disabled: 0x4b5563,
    line: 0x000000,
    line_soft: 0x555555,
    accent: 0x006b5f,
    accent_dark: 0x004c43,
    on_accent: 0xffffff,
    danger: 0xb91c1c,
    danger_dark: 0x7f1d1d,
    warning_bg: 0xfff4d6,
    warning_border: 0x8a6100,
    warning_text: 0x4a3300,
    track: 0xd4d4d4,
    overlay: 0x000000a0,
};

pub fn set_mode(mode: ThemeMode) {
    let kind = match mode {
        ThemeMode::Light => ThemeKind::Light,
        ThemeMode::Dark => ThemeKind::Dark,
        ThemeMode::HighContrast => ThemeKind::HighContrast,
    };
    MODE.store(kind.code(), Ordering::Relaxed);
}

pub fn kind() -> ThemeKind {
    ThemeKind::from_code(MODE.load(Ordering::Relaxed))
}

pub fn palette() -> Palette {
    match kind() {
        ThemeKind::Light => LIGHT,
        ThemeKind::Dark => DARK,
        ThemeKind::HighContrast => HIGH_CONTRAST,
    }
}

pub fn theme_bg() -> u32 {
    palette().bg
}
pub fn theme_sidebar() -> u32 {
    palette().sidebar
}
pub fn theme_surface() -> u32 {
    palette().surface
}
pub fn theme_surface_alt() -> u32 {
    palette().surface_alt
}
pub fn theme_control() -> u32 {
    palette().control
}
pub fn theme_control_hover() -> u32 {
    palette().control_hover
}
pub fn theme_selected() -> u32 {
    palette().selected
}
pub fn theme_selected_text() -> u32 {
    palette().selected_text
}
pub fn theme_ink() -> u32 {
    palette().text
}
pub fn theme_text_secondary() -> u32 {
    palette().text_secondary
}
pub fn theme_muted() -> u32 {
    palette().muted
}
pub fn theme_disabled() -> u32 {
    palette().disabled
}
pub fn theme_line() -> u32 {
    palette().line
}
pub fn theme_line_soft() -> u32 {
    palette().line_soft
}
pub fn theme_accent() -> u32 {
    palette().accent
}
pub fn theme_accent_dark() -> u32 {
    palette().accent_dark
}
pub fn theme_on_accent() -> u32 {
    palette().on_accent
}
pub fn theme_danger() -> u32 {
    palette().danger
}
pub fn theme_danger_dark() -> u32 {
    palette().danger_dark
}
pub fn theme_warning_bg() -> u32 {
    palette().warning_bg
}
pub fn theme_warning_border() -> u32 {
    palette().warning_border
}
pub fn theme_warning_text() -> u32 {
    palette().warning_text
}
pub fn theme_track() -> u32 {
    palette().track
}
pub fn overlay() -> u32 {
    palette().overlay
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_switch_with_mode() {
        set_mode(ThemeMode::Dark);
        assert_eq!(theme_bg(), 0x1c1c1c);
        assert_eq!(theme_surface(), 0x272727);
        assert_eq!(theme_control_hover(), 0x3a3a3a);
        assert_eq!(theme_accent(), 0x2dd4bf);

        set_mode(ThemeMode::HighContrast);
        assert_eq!(theme_bg(), 0xffffff);
        assert_eq!(theme_line(), 0x000000);
        assert_eq!(theme_ink(), 0x000000);

        set_mode(ThemeMode::Light);
        assert_eq!(theme_bg(), 0xf4f6fb);
        assert_eq!(theme_surface(), 0xffffff);
    }
}
