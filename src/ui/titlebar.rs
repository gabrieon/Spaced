//! Windows title bar tint.
//!
//! The window keeps its native frame. `apply` tints the caption, text and
//! border colours to the theme, so the native minimize / maximize / close
//! buttons sit on the theme colour. Colours are set only when they change:
//! setting them every frame makes Windows repaint its frame every frame.

use super::theme::Theme;
use eframe::egui::Color32;

fn colorref(c: Color32) -> u32 {
    c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16
}

#[cfg(windows)]
pub fn apply(hwnd: isize, theme: &Theme) {
    use std::sync::{Mutex, OnceLock};
    use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
    let caption = colorref(theme.bg_top);
    let text = colorref(theme.text);
    let border = colorref(theme.m3_outline_variant);
    let dark: i32 = if theme.dark { 1 } else { 0 };
    static LAST: OnceLock<Mutex<Option<(isize, u32, u32, u32, i32)>>> = OnceLock::new();
    let last = LAST.get_or_init(|| Mutex::new(None));
    let mut slot = last.lock().unwrap();
    if *slot == Some((hwnd, caption, text, border, dark)) {
        return;
    }
    *slot = Some((hwnd, caption, text, border, dark));
    drop(slot);
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd as _, DWMWA_CAPTION_COLOR as u32, &caption as *const u32 as _, std::mem::size_of::<u32>() as u32);
        let _ = DwmSetWindowAttribute(hwnd as _, DWMWA_TEXT_COLOR as u32, &text as *const u32 as _, std::mem::size_of::<u32>() as u32);
        let _ = DwmSetWindowAttribute(hwnd as _, DWMWA_BORDER_COLOR as u32, &border as *const u32 as _, std::mem::size_of::<u32>() as u32);
        let _ = DwmSetWindowAttribute(hwnd as _, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, &dark as *const i32 as _, std::mem::size_of::<i32>() as u32);
    }
}

#[cfg(not(windows))]
pub fn apply(_hwnd: isize, _theme: &Theme) {}
