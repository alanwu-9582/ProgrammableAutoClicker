//! Everything that talks to Windows: screen capture (GDI), displays,
//! top-level windows, mouse / keyboard injection (SendInput) and a global
//! low-level keyboard hook that tells real key presses from injected ones.
//!
//! Coordinates are physical virtual-desktop pixels; the process is made
//! per-monitor DPI aware first so they match what the user sees.

use image::RgbImage;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PWSTR};

pub type Rect = (i32, i32, i32, i32);

pub fn enable_dpi_awareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// The bounding box of every display.
pub fn virtual_rect() -> Rect {
    unsafe {
        let rect = (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        );
        if rect.2 > 0 && rect.3 > 0 { rect } else { (0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
    }
}

/// A rectangle clipped to the desktop; `None` when nothing of it is left.
pub fn clip(rect: Rect) -> Option<Rect> {
    let (vx, vy, vw, vh) = virtual_rect();
    let (x0, y0) = (rect.0.max(vx), rect.1.max(vy));
    let (x1, y1) = ((rect.0 + rect.2).min(vx + vw), (rect.1 + rect.3).min(vy + vh));
    (x1 - x0 >= 1 && y1 - y0 >= 1).then_some((x0, y0, x1 - x0, y1 - y0))
}

/// Copy a part of the desktop (layered windows included).
pub fn grab(rect: Rect) -> Option<RgbImage> {
    let (x, y, w, h) = clip(rect)?;
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(memory, bitmap.into());
        let copied = BitBlt(memory, 0, 0, w, h, Some(screen), x, y, ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0)).is_ok();
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let lines =
            if copied { GetDIBits(memory, bitmap, 0, h as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS) } else { 0 };
        SelectObject(memory, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        if lines == 0 {
            return None;
        }
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for bgra in pixels.chunks_exact(4) {
            rgb.extend_from_slice(&[bgra[2], bgra[1], bgra[0]]);
        }
        RgbImage::from_raw(w as u32, h as u32, rgb)
    }
}

// ---------------------------------------------------------------------------
// displays
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Monitor {
    /// 1-based, primary first
    pub index: usize,
    pub rect: Rect,
    pub primary: bool,
    pub device: String,
    /// position in the system's own enumeration (winit's monitor order)
    pub os_index: usize,
}

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn visit(handle: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let found = unsafe { &mut *(data.0 as *mut Vec<Monitor>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(handle, &mut info.monitorInfo) }.as_bool() {
            let r = info.monitorInfo.rcMonitor;
            found.push(Monitor {
                index: 0,
                rect: (r.left, r.top, r.right - r.left, r.bottom - r.top),
                primary: info.monitorInfo.dwFlags & 1 != 0,
                device: wide(&info.szDevice),
                os_index: found.len(),
            });
        }
        BOOL(1)
    }
    let mut found: Vec<Monitor> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(visit), LPARAM(&mut found as *mut _ as isize));
    }
    if found.is_empty() {
        found.push(Monitor { index: 0, rect: virtual_rect(), primary: true, device: String::new(), os_index: 0 });
    }
    found.sort_by_key(|m| (!m.primary, m.rect.0, m.rect.1));
    for (i, m) in found.iter_mut().enumerate() {
        m.index = i + 1;
    }
    found
}

fn wide(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

// ---------------------------------------------------------------------------
// windows
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub title: String,
    pub pid: u32,
    pub process: String,
    pub minimized: bool,
}

fn hwnd(handle: isize) -> HWND {
    HWND(handle as *mut _)
}

fn process_name(pid: u32) -> String {
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buffer = [0u16; 520];
        let mut size = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut size).is_ok();
        let _ = CloseHandle(handle);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buffer[..size as usize]);
        path.rsplit('\\').next().unwrap_or("").to_string()
    }
}

fn window_info(handle: isize) -> Option<WindowInfo> {
    let h = hwnd(handle);
    unsafe {
        if !IsWindow(Some(h)).as_bool() || !IsWindowVisible(h).as_bool() {
            return None;
        }
        let length = GetWindowTextLengthW(h);
        if length <= 0 {
            return None;
        }
        let mut title = vec![0u16; length as usize + 1];
        GetWindowTextW(h, &mut title);
        let mut class = [0u16; 256];
        GetClassNameW(h, &mut class);
        if ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"].contains(&wide(&class).as_str()) {
            return None;
        }
        if GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
            return None;
        }
        let mut cloaked = 0i32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut cloaked as *mut i32).cast(), 4);
        if cloaked != 0 {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        Some(WindowInfo {
            hwnd: handle,
            title: wide(&title),
            pid,
            process: process_name(pid),
            minimized: IsIconic(h).as_bool(),
        })
    }
}

/// Top-level windows in z-order (front first), minus our own.
pub fn windows() -> Vec<WindowInfo> {
    unsafe extern "system" fn visit(handle: HWND, data: LPARAM) -> BOOL {
        unsafe { &mut *(data.0 as *mut Vec<isize>) }.push(handle.0 as isize);
        BOOL(1)
    }
    let mut handles: Vec<isize> = vec![];
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut handles as *mut _ as isize));
    }
    let own = unsafe { GetCurrentProcessId() };
    handles
        .into_iter()
        .filter_map(window_info)
        .filter(|info| info.pid != own)
        .filter(|info| {
            let r = window_rect(info.hwnd, false);
            info.minimized || (r.2 >= 8 && r.3 >= 8)
        })
        .collect()
}

/// Frame (without the drop shadow) or client area of a window.
pub fn window_rect(handle: isize, client: bool) -> Rect {
    let h = hwnd(handle);
    unsafe {
        let mut r = RECT::default();
        if client {
            let _ = GetClientRect(h, &mut r);
            let mut origin = POINT::default();
            let _ = ClientToScreen(h, &mut origin);
            return (origin.x, origin.y, r.right - r.left, r.bottom - r.top);
        }
        // the visible frame, without the invisible resize borders of Windows 10/11
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, (&mut r as *mut RECT).cast(), size_of::<RECT>() as u32)
            .is_err()
        {
            let _ = GetWindowRect(h, &mut r);
        }
        (r.left, r.top, r.right - r.left, r.bottom - r.top)
    }
}

/// The window a target names: same title, else a similar one, else the program.
pub fn find_window(title: &str, process: &str) -> Option<WindowInfo> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static CACHE: Mutex<Option<HashMap<(String, String), isize>>> = Mutex::new(None);
    let process = process.to_lowercase();
    let key = (title.to_string(), process.clone());
    if let Some(&cached) = CACHE.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        if let Some(info) = window_info(cached) {
            if info.title == title && (process.is_empty() || info.process.to_lowercase() == process) {
                return Some(info);
            }
        }
    }
    let candidates: Vec<WindowInfo> =
        windows().into_iter().filter(|w| process.is_empty() || w.process.to_lowercase() == process).collect();
    let lower = title.to_lowercase();
    let found = candidates
        .iter()
        .find(|w| w.title == title)
        .or_else(|| {
            (!title.is_empty()).then(|| {
                candidates.iter().find(|w| {
                    let other = w.title.to_lowercase();
                    other.contains(&lower) || lower.contains(&other)
                })
            })?
        })
        .or_else(|| {
            // titles often carry the open document; the program is the anchor
            (!process.is_empty()).then(|| candidates.iter().find(|w| !w.minimized).or(candidates.first()))?
        })
        .cloned();
    if let Some(info) = &found {
        CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(key, info.hwnd);
    }
    found
}

// ---------------------------------------------------------------------------
// mouse
// ---------------------------------------------------------------------------

pub fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

/// Marks our own input so the keyboard hook can ignore it.
const INJECTED_TAG: usize = 0x4143_4C4B; // "ACLK"

/// Game input (on by default): absolute moves plus a nudge, held clicks and
/// scan codes, which games read. Some apps only take plain input; Preferences switch it.
static GAME_INPUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// When this app last sent input, in ms since `epoch()`.
static LAST_SENT: AtomicU64 = AtomicU64::new(0);
/// Keys a script holds down right now (key_down without key_up yet).
static INJECTED_HELD: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

pub fn set_game_input(on: bool) {
    GAME_INPUT.store(on, Ordering::Relaxed);
}

fn game_input() -> bool {
    GAME_INPUT.load(Ordering::Relaxed)
}

fn epoch_ms() -> u64 {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    EPOCH.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

fn send(inputs: &[INPUT]) {
    LAST_SENT.store(epoch_ms(), Ordering::Relaxed);
    unsafe {
        SendInput(inputs, size_of::<INPUT>() as i32);
    }
}

fn mouse_input(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data as _, dwFlags: flags, time: 0, dwExtraInfo: INJECTED_TAG },
        },
    }
}

/// Move with real mouse-move input (like AutoIt), not SetCursorPos: games that
/// read raw input (Roblox) never see a cursor that was only placed.
pub fn move_to(x: i32, y: i32) {
    if !game_input() {
        unsafe {
            let _ = SetCursorPos(x, y);
        }
        return;
    }
    let (left, top, width, height) = virtual_rect();
    let norm = |v: i32, origin: i32, size: i32| (((v - origin) as i64 * 65535) / (size - 1).max(1) as i64) as i32;
    let mut absolute = mouse_input(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, 0);
    absolute.Anonymous.mi.dx = norm(x, left, width);
    absolute.Anonymous.mi.dy = norm(y, top, height);
    // a one-pixel nudge there and back: some games only react to relative motion
    let nudge = |dx: i32| {
        let mut input = mouse_input(MOUSEEVENTF_MOVE, 0);
        input.Anonymous.mi.dx = dx;
        input
    };
    send(&[absolute, nudge(1), nudge(-1)]);
    // land exactly, whatever the pointer acceleration did to the nudge
    unsafe {
        let _ = SetCursorPos(x, y);
    }
}

/// Glide to a point over `duration_ms` (instant when 0).
pub fn glide(x: i32, y: i32, duration_ms: u64, stop: &dyn Fn() -> bool) {
    if duration_ms == 0 {
        move_to(x, y);
        return;
    }
    let (sx, sy) = cursor();
    let steps = (duration_ms / 10).max(1);
    for step in 1..=steps {
        if stop() {
            return;
        }
        let t = step as f64 / steps as f64;
        let t = t * t * (3.0 - 2.0 * t); // ease in-out
        move_to(sx + ((x - sx) as f64 * t).round() as i32, sy + ((y - sy) as f64 * t).round() as i32);
        std::thread::sleep(Duration::from_millis(duration_ms / steps));
    }
}

fn button_flags(button: &str) -> (MOUSE_EVENT_FLAGS, MOUSE_EVENT_FLAGS) {
    match button {
        "right" => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        "middle" => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
    }
}

pub fn mouse_down(button: &str) {
    send(&[mouse_input(button_flags(button).0, 0)]);
}

pub fn mouse_up(button: &str) {
    send(&[mouse_input(button_flags(button).1, 0)]);
}

pub fn click(button: &str, clicks: u32, interval_ms: u64) {
    for i in 0..clicks.max(1) {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(interval_ms));
        }
        let (down, up) = button_flags(button);
        // a short hold, as AutoIt does: games miss a down and up in the same instant
        if game_input() {
            send(&[mouse_input(down, 0)]);
            std::thread::sleep(Duration::from_millis(15));
            send(&[mouse_input(up, 0)]);
        } else {
            send(&[mouse_input(down, 0), mouse_input(up, 0)]);
        }
    }
}

/// Positive scrolls up, in notches (like pyautogui).
pub fn scroll(amount: i32) {
    send(&[mouse_input(MOUSEEVENTF_WHEEL, amount * 120)]);
}

// ---------------------------------------------------------------------------
// keyboard
// ---------------------------------------------------------------------------

/// Lower-case, canonical key name ("Enter" -> "enter", "A" -> "a").
pub fn normalize_key(key: &str) -> String {
    let key = key.trim();
    if key.chars().count() <= 1 {
        return key.to_lowercase();
    }
    key.to_lowercase().replace(' ', "")
}

/// "ctrl+shift+s" / "ctrl-s" -> ["ctrl", "shift", "s"].
pub fn split_hotkey(combo: &str) -> Vec<String> {
    let combo = combo.trim();
    if combo == "+" || combo == "-" {
        return vec![combo.to_string()];
    }
    combo.replace('-', "+").split('+').map(normalize_key).filter(|k| !k.is_empty()).collect()
}

/// Virtual-key code for a pyautogui-style name.
pub fn vk(name: &str) -> Option<u16> {
    let name = normalize_key(name);
    let named = match name.as_str() {
        "enter" | "return" => 0x0D,
        "tab" => 0x09,
        "space" | " " => 0x20,
        "backspace" => 0x08,
        "esc" | "escape" => 0x1B,
        "delete" | "del" => 0x2E,
        "insert" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" => 0x21,
        "pagedown" | "pgdn" => 0x22,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "shift" => 0x10,
        "shiftleft" | "lshift" => 0xA0,
        "shiftright" | "rshift" => 0xA1,
        "ctrl" | "control" => 0x11,
        "ctrlleft" | "lctrl" => 0xA2,
        "ctrlright" | "rctrl" => 0xA3,
        "alt" => 0x12,
        "altleft" | "lalt" => 0xA4,
        "altright" | "ralt" => 0xA5,
        "win" | "winleft" | "cmd" | "super" => 0x5B,
        "winright" => 0x5C,
        "apps" | "menu" => 0x5D,
        "capslock" => 0x14,
        "numlock" => 0x90,
        "scrolllock" => 0x91,
        "printscreen" | "prtsc" | "print" => 0x2C,
        "pause" => 0x13,
        "volumemute" => 0xAD,
        "volumedown" => 0xAE,
        "volumeup" => 0xAF,
        "playpause" => 0xB3,
        "nexttrack" => 0xB0,
        "prevtrack" => 0xB1,
        "multiply" => 0x6A,
        "add" => 0x6B,
        "subtract" => 0x6D,
        "decimal" => 0x6E,
        "divide" => 0x6F,
        _ => 0,
    };
    if named != 0 {
        return Some(named);
    }
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=24).contains(&n).then_some(0x70 + n - 1);
    }
    if let Some(n) = name.strip_prefix("num").and_then(|n| n.parse::<u16>().ok()) {
        return (n <= 9).then_some(0x60 + n);
    }
    let mut chars = name.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return None };
    if c.is_ascii_alphanumeric() {
        return Some(c.to_ascii_uppercase() as u16);
    }
    // punctuation: ask the active keyboard layout (no shift state needed)
    let scan = unsafe { VkKeyScanW(c as u16) };
    (scan != -1 && scan & 0x0600 == 0).then_some((scan & 0xFF) as u16)
}

fn key_input(vk: u16, up: bool) -> INPUT {
    let extended = matches!(vk, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x5C | 0x5D | 0x6F | 0x90 | 0xA3 | 0xA5);
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
    if scan != 0 && game_input() {
        // games read the scan code (DirectInput / raw input), not the virtual key
        flags |= KEYEVENTF_SCANCODE;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: INJECTED_TAG },
        },
    }
}

pub fn key_down(name: &str) -> Result<(), String> {
    let code = vk(name).ok_or_else(|| crate::i18n::fmt("Unknown key: %s", &[&name]))?;
    send(&[key_input(code, false)]);
    INJECTED_HELD[(code as usize / 64) & 3].fetch_or(1 << (code % 64), Ordering::Relaxed);
    Ok(())
}

pub fn key_up(name: &str) -> Result<(), String> {
    let code = vk(name).ok_or_else(|| crate::i18n::fmt("Unknown key: %s", &[&name]))?;
    send(&[key_input(code, true)]);
    INJECTED_HELD[(code as usize / 64) & 3].fetch_and(!(1 << (code % 64)), Ordering::Relaxed);
    Ok(())
}

/// Type text as Unicode characters (any language, no layout needed).
pub fn type_text(text: &str, stop: &dyn Fn() -> bool) {
    for unit in text.encode_utf16() {
        if stop() {
            return;
        }
        let make = |up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: if up { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP } else { KEYEVENTF_UNICODE },
                    time: 0,
                    dwExtraInfo: INJECTED_TAG,
                },
            },
        };
        if unit == '\n' as u16 {
            send(&[key_input(0x0D, false), key_input(0x0D, true)]);
        } else {
            send(&[make(false), make(true)]);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

// ---------------------------------------------------------------------------
// global keyboard state (real presses only)
// ---------------------------------------------------------------------------

static HELD: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn set_held(vk: u32, down: bool) {
    let (word, bit) = ((vk as usize / 64) & 3, vk % 64);
    if down {
        HELD[word].fetch_or(1 << bit, Ordering::Relaxed);
    } else {
        HELD[word].fetch_and(!(1 << bit), Ordering::Relaxed);
    }
}

/// Whether this process owns the foreground window.
fn own_foreground() -> bool {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}

/// Whether the user (not this app) holds a key down right now.
pub fn is_held(vk: u16) -> bool {
    // the low-level hook is not called while our own window has focus, so read the key state then;
    // shortcut: this also counts keys a script injects into this window; fine while scripts target other windows
    if own_foreground() {
        return unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0;
    }
    let held = |code: u16| HELD[(code as usize / 64) & 3].load(Ordering::Relaxed) & (1 << (code % 64)) != 0;
    // Fallback when the hook misses keys (Windows drops a hook that a busy full-screen
    // game makes slow; another hook may swallow them): the key state itself, unless
    // this app may have pressed the key — a script holds it or input went out just now.
    let scripted = INJECTED_HELD[(vk as usize / 64) & 3].load(Ordering::Relaxed) & (1 << (vk % 64)) != 0;
    let quiet = epoch_ms().saturating_sub(LAST_SENT.load(Ordering::Relaxed)) > 150;
    if quiet && !scripted && unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0 {
        return true;
    }
    match vk {
        // generic modifiers: either side counts
        0x10 => held(0x10) || held(0xA0) || held(0xA1),
        0x11 => held(0x11) || held(0xA2) || held(0xA3),
        0x12 => held(0x12) || held(0xA4) || held(0xA5),
        0x5B => held(0x5B) || held(0x5C),
        other => held(other),
    }
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let event = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let injected = event.flags.0 & LLKHF_INJECTED.0 != 0 || event.dwExtraInfo == INJECTED_TAG;
        if !injected {
            let message = wparam.0 as u32;
            let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
            let up = message == WM_KEYUP || message == WM_SYSKEYUP;
            if down || up {
                set_held(event.vkCode, down);
                record(Raw::Key { vk: event.vkCode, down });
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

// -- recording --------------------------------------------------------------

/// One real (not injected) input event, for the macro recorder.
#[derive(Clone, Debug, PartialEq)]
pub enum Raw {
    Key { vk: u32, down: bool },
    Button { button: &'static str, down: bool, x: i32, y: i32 },
    Wheel { notches: i32 },
}

static RECORDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RECORDED: std::sync::Mutex<Vec<(std::time::Instant, Raw)>> = std::sync::Mutex::new(Vec::new());
static MOUSE_THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn record(raw: Raw) {
    if RECORDING.load(Ordering::Relaxed) {
        RECORDED.lock().unwrap().push((std::time::Instant::now(), raw));
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let event = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let injected = event.flags & LLMHF_INJECTED != 0 || event.dwExtraInfo == INJECTED_TAG;
        if !injected {
            let (x, y) = (event.pt.x, event.pt.y);
            let button = |button, down| Some(Raw::Button { button, down, x, y });
            let raw = match wparam.0 as u32 {
                WM_LBUTTONDOWN => button("left", true),
                WM_LBUTTONUP => button("left", false),
                WM_RBUTTONDOWN => button("right", true),
                WM_RBUTTONUP => button("right", false),
                WM_MBUTTONDOWN => button("middle", true),
                WM_MBUTTONUP => button("middle", false),
                WM_MOUSEWHEEL => {
                    let delta = (event.mouseData >> 16) as i16 as i32;
                    Some(Raw::Wheel { notches: if delta.abs() >= 120 { delta / 120 } else { delta.signum() } })
                }
                _ => None,
            };
            if let Some(raw) = raw {
                record(raw);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Start collecting real input (keys need the keyboard hook to be running).
pub fn record_start() {
    start_keyboard_hook();
    RECORDED.lock().unwrap().clear();
    RECORDING.store(true, Ordering::Relaxed);
    // the mouse hook lives only while recording: a low-level hook sits in every mouse move
    std::thread::spawn(|| unsafe {
        MOUSE_THREAD.store(windows::Win32::System::Threading::GetCurrentThreadId(), Ordering::Relaxed);
        let module = GetModuleHandleW(None).ok();
        let Ok(hook) = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), module.map(Into::into), 0) else { return };
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        let _ = UnhookWindowsHookEx(hook);
    });
}

/// Events so far (the recording goes on).
pub fn record_peek() -> Vec<(std::time::Instant, Raw)> {
    RECORDED.lock().unwrap().clone()
}

pub fn record_stop() -> Vec<(std::time::Instant, Raw)> {
    RECORDING.store(false, Ordering::Relaxed);
    let thread = MOUSE_THREAD.swap(0, Ordering::Relaxed);
    if thread != 0 {
        unsafe {
            let _ = PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
    std::mem::take(&mut *RECORDED.lock().unwrap())
}

/// The key name `vk()` understands for a virtual-key code.
pub fn key_name(code: u32) -> Option<String> {
    let named = match code {
        0x0D => "enter",
        0x09 => "tab",
        0x20 => "space",
        0x08 => "backspace",
        0x1B => "esc",
        0x2E => "delete",
        0x2D => "insert",
        0x24 => "home",
        0x23 => "end",
        0x21 => "pageup",
        0x22 => "pagedown",
        0x26 => "up",
        0x28 => "down",
        0x25 => "left",
        0x27 => "right",
        0x10 | 0xA0 | 0xA1 => "shift",
        0x11 | 0xA2 | 0xA3 => "ctrl",
        0x12 | 0xA4 | 0xA5 => "alt",
        0x5B | 0x5C => "win",
        0x5D => "apps",
        0x14 => "capslock",
        0x90 => "numlock",
        0x91 => "scrolllock",
        0x2C => "printscreen",
        0x13 => "pause",
        0x6A => "multiply",
        0x6B => "add",
        0x6D => "subtract",
        0x6E => "decimal",
        0x6F => "divide",
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.into());
    }
    match code {
        0x70..=0x87 => Some(format!("f{}", code - 0x70 + 1)),
        0x60..=0x69 => Some(format!("num{}", code - 0x60)),
        0x30..=0x39 | 0x41..=0x5A => Some(((code as u8) as char).to_ascii_lowercase().to_string()),
        _ => {
            let c = unsafe { MapVirtualKeyW(code, MAPVK_VK_TO_CHAR) } & 0xFFFF;
            char::from_u32(c).filter(|c| !c.is_control()).map(|c| c.to_lowercase().to_string())
        }
    }
}

/// Install the keyboard hook on its own thread (once).
pub fn start_keyboard_hook() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| unsafe {
            let module = GetModuleHandleW(None).ok();
            let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), module.map(Into::into), 0) else {
                return;
            };
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let _ = UnhookWindowsHookEx(hook);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        assert_eq!(split_hotkey("Ctrl+Shift+S"), vec!["ctrl", "shift", "s"]);
        assert_eq!(split_hotkey("ctrl-e"), vec!["ctrl", "e"]);
        assert_eq!(vk("f10"), Some(0x79));
        assert_eq!(vk("Enter"), Some(0x0D));
        assert_eq!(vk("a"), Some(0x41));
        assert_eq!(vk("nonsense"), None);
    }

    #[test]
    fn captures_screen() {
        let image = grab((0, 0, 50, 40)).expect("grab");
        assert_eq!((image.width(), image.height()), (50, 40));
        assert!(!monitors().is_empty());
    }
}

/// Whether this process runs as administrator.
pub fn elevated() -> bool {
    use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = windows::Win32::Foundation::HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

/// Start this program again as administrator (Windows asks the user first).
/// Returns false when it did not start, e.g. the user said no.
pub fn relaunch_elevated() -> bool {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::core::HSTRING;
    let Ok(exe) = std::env::current_exe() else { return false };
    let dir = std::env::current_dir().unwrap_or_default();
    let args: Vec<String> = std::env::args().skip(1).map(|a| format!("\"{a}\"")).collect();
    let (exe, dir, args) = (HSTRING::from(exe.as_os_str()), HSTRING::from(dir.as_os_str()), HSTRING::from(args.join(" ")));
    let result = unsafe { ShellExecuteW(None, &HSTRING::from("runas"), &exe, &args, &dir, SW_SHOWNORMAL) };
    result.0 as isize > 32
}

/// The scale (DPI / 96) of the display under a desktop point.
pub fn scale_at(x: i32, y: i32) -> f32 {
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() { dx as f32 / 96.0 } else { 1.0 }
    }
}

/// Put our own window titled `title` with its top-left at (x, y) desktop
/// pixels. egui places a new window in points converted with the wrong
/// display's scale when the displays differ, so overlays fix it here.
pub fn place_window(title: &str, x: i32, y: i32) {
    let wide: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let Ok(h) = FindWindowW(None, windows::core::PCWSTR(wide.as_ptr())) else { return };
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid != windows::Win32::System::Threading::GetCurrentProcessId() {
            return;
        }
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_ok() && (r.left, r.top) != (x, y) {
            let _ = SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

/// Move a window off the desktop (and back) so it stays out of a screen
/// grab. Hiding an OpenGL window, or making it layered, leaves it showing a
/// stale frame afterwards; moving it changes nothing about how it paints.
pub fn set_ghost(hwnd: isize, ghost: bool) {
    static SAVED: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);
    if hwnd == 0 {
        return;
    }
    let h = HWND(hwnd as *mut _);
    let mut saved = SAVED.lock().unwrap();
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    unsafe {
        if ghost {
            let mut rect = RECT::default();
            if saved.is_none() && GetWindowRect(h, &mut rect).is_ok() {
                *saved = Some((rect.left, rect.top));
                let desk = virtual_rect();
                let _ = SetWindowPos(h, None, desk.0 + desk.2 + 100, desk.1, 0, 0, flags);
            }
        } else if let Some((x, y)) = saved.take() {
            let _ = SetWindowPos(h, None, x, y, 0, 0, flags);
            let _ = SetForegroundWindow(h);
        }
    }
}
