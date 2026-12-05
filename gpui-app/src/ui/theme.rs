//! Colors and measures of src/styles.css (flat 2.0, dark).
use gpui::{px, rgb, Pixels, Rgba};

pub const BG: u32 = 0x0e0e10;
pub const HOVER: u32 = 0x141417;
pub const LIFT: u32 = 0x18181b;
pub const LIFT_2: u32 = 0x1f1f24;
pub const FLOAT: u32 = 0x1b1b20;
pub const FG: u32 = 0xececef;
pub const FG_2: u32 = 0xb6b6be;
pub const FG_DIM: u32 = 0x86868f;
pub const FG_FAINT: u32 = 0x56565f;
pub const OK: u32 = 0x3dd68c;
pub const WARN: u32 = 0xf5a524;
pub const DANGER: u32 = 0xf31260;
/// The empty part of a thin bar (`#1e1e22`).
pub const TRACK: u32 = 0x1e1e22;

/// The webview draws `system-ui` with the GNOME interface font (Ubuntu Sans), a variable font whose weights gpui
/// 0.2.2 does not apply on Linux (600 comes out regular). Noto Sans has static Regular and Bold files, so the
/// semibold figures and sizes look as heavy as in the Tauri app.
pub const FONT: &str = "Noto Sans";

pub fn c(hex: u32) -> Rgba {
    rgb(hex)
}

/// Side padding of the content (`--pad`).
pub fn pad() -> Pixels {
    px(28.)
}
