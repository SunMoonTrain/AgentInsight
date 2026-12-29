//! 无边框窗口只允许拖左右边缘：高度跟着内容走，上下边缘不给拖。
use std::sync::atomic::{AtomicBool, Ordering};

/// 正在被用户拖边缘。只有这时的宽度变化才记下来，换屏幕、改缩放引起的不算。
static SIZING: AtomicBool = AtomicBool::new(false);

pub fn sizing() -> bool { SIZING.load(Ordering::Relaxed) }

#[cfg(windows)]
pub fn attach(hwnd: *mut core::ffi::c_void) {
    use windows_sys::core::w;
    use windows_sys::Win32::UI::{Shell::SetWindowSubclass, WindowsAndMessaging::{FindWindowExW, ShowWindow, SW_HIDE}};
    unsafe {
        // Tauri 在窗口顶上盖了一条拉高度用的透明条，会挡住从顶部拖动窗口
        let strip = FindWindowExW(hwnd, std::ptr::null_mut(), w!("TAURI_DRAG_RESIZE_BORDERS"), std::ptr::null());
        if !strip.is_null() { ShowWindow(strip, SW_HIDE); }
        SetWindowSubclass(hwnd, Some(proc), 1, 0);
    }
}

#[cfg(windows)]
unsafe extern "system" fn proc(h: windows_sys::Win32::Foundation::HWND, msg: u32, w: usize, l: isize, _id: usize, _data: usize) -> isize {
    use windows_sys::Win32::UI::{Shell::DefSubclassProc, WindowsAndMessaging::*};
    match msg {
        WM_SIZING => SIZING.store(true, Ordering::Relaxed),
        WM_EXITSIZEMOVE => SIZING.store(false, Ordering::Relaxed),
        _ => {}
    }
    let r = DefSubclassProc(h, msg, w, l);
    if msg != WM_NCHITTEST { return r; }
    (match r as u32 {
        HTTOPLEFT | HTBOTTOMLEFT => HTLEFT,
        HTTOPRIGHT | HTBOTTOMRIGHT => HTRIGHT,
        HTTOP | HTBOTTOM => HTBORDER,
        _ => return r,
    }) as isize
}

#[cfg(not(windows))]
pub fn attach(_: *mut core::ffi::c_void) {}
