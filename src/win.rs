//! 窗口的系统层：位置、大小、边缘、光标。坐标都是物理像素，`position` 是窗口外框的左上角。
use crate::app::cfg;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// 默认宽度和最小宽度（逻辑像素）
pub const WIDTH: f64 = 490.0;
pub const MIN_WIDTH: f64 = 360.0;

/// 用户正按着窗口移动或拉边缘。只有这样改出来的位置和宽度才记下来，程序自己挪的、换屏幕引起的都不算。
static HELD: AtomicBool = AtomicBool::new(false);
static SIZED: AtomicBool = AtomicBool::new(false);
/// 滚动条宽度（逻辑像素），和它现在有没有显示
pub const BAR: f64 = 10.0;
static HAS_BAR: AtomicBool = AtomicBool::new(false);
pub fn set_bar(on: bool) { HAS_BAR.store(on, Relaxed); }

/// 在窗口上点了一下（没有拖动），参数是窗口内的纵向位置（逻辑像素）
static CLICK: OnceLock<Box<dyn Fn(f32) + Send + Sync>> = OnceLock::new();
pub fn on_click(f: impl Fn(f32) + Send + Sync + 'static) { let _ = CLICK.set(Box::new(f)); }

/// 用系统登记的程序打开链接
pub fn open(link: &str) {
    let l: Vec<u16> = link.encode_utf16().chain([0]).collect();
    unsafe { ShellExecuteW(std::ptr::null_mut(), std::ptr::null(), l.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL); }
}

pub fn width() -> f64 { cfg().width.unwrap_or(WIDTH).max(MIN_WIDTH) }
pub fn scale(h: HWND) -> f64 { unsafe { GetDpiForWindow(h) }.max(96) as f64 / 96.0 }
pub fn visible(h: HWND) -> bool { unsafe { IsWindowVisible(h) != 0 } }
pub fn show(h: HWND, on: bool) { unsafe { ShowWindow(h, if on { SW_SHOWNOACTIVATE } else { SW_HIDE }); } }

fn rects(h: HWND) -> (RECT, i32, i32) {
    let (mut o, mut c): (RECT, RECT) = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(h, &mut o); GetClientRect(h, &mut c); }
    (o, c.right, c.bottom)
}

pub fn attach(h: HWND) {
    unsafe {
        // 有这个样式系统才允许拉边缘，顺带有阴影
        SetWindowLongPtrW(h, GWL_STYLE, GetWindowLongPtrW(h, GWL_STYLE) | WS_THICKFRAME as isize);
        SetWindowPos(h, std::ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        SetWindowSubclass(h, Some(proc), 1, 0);
    }
}

/// 把窗口调成内容那么高，再放到该在的位置。正被拖着时只改高度。
pub fn fit(h: HWND, height: f64) {
    let (o, cw, ch) = rects(h);
    let (dx, dy) = (o.right - o.left - cw, o.bottom - o.top - ch);
    let k = scale(h);
    let held = HELD.load(Relaxed);
    let (w, t) = (if held { cw } else { (width() * k).round() as i32 }, (height * k).ceil() as i32);
    let (x, y) = if held { (o.left, o.top) } else { place(cfg().position, &screens(), (w, t), dx / 2).unwrap_or((o.left, o.top)) };
    if (x, y, w, t) == (o.left, o.top, cw, ch) { return; }
    unsafe { SetWindowPos(h, std::ptr::null_mut(), x, y, w + dx, t + dy, SWP_NOZORDER | SWP_NOACTIVATE); }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32, pub scale: f64, pub main: bool }

fn screens() -> Vec<Screen> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> i32 {
        unsafe {
            let mut i: MONITORINFO = std::mem::zeroed();
            i.cbSize = size_of::<MONITORINFO>() as u32;
            let (mut x, mut y) = (96, 96);
            GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
            if GetMonitorInfoW(m, &mut i) != 0 {
                let w = i.rcWork;
                (*(l as *mut Vec<Screen>)).push(Screen { left: w.left, top: w.top, right: w.right, bottom: w.bottom, scale: x as f64 / 96.0, main: i.dwFlags & MONITORINFOF_PRIMARY != 0 });
            }
        }
        1
    }
    let mut v = Vec::new();
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut v as *mut _ as LPARAM); }
    v
}

/// 记住的位置；屏幕没了就回到主屏右上角，右边、底部放不下就往回挪。`edge` 是左右两侧看不见的边框宽度。
fn place(want: Option<(i32, i32)>, all: &[Screen], (w, h): (i32, i32), edge: i32) -> Option<(i32, i32)> {
    let on = |p: (i32, i32)| all.iter().find(|a| p.0 + 100 > a.left && p.0 + 40 < a.right && p.1 + 10 >= a.top && p.1 + 20 < a.bottom);
    let (p, a) = match want.and_then(|p| Some((p, on(p)?))) {
        Some(x) => x,
        None => {
            let a = all.iter().find(|a| a.main).or(all.first())?;
            ((a.right - w - edge - (16.0 * a.scale) as i32, a.top + 16), a)
        }
    };
    Some((p.0.min(a.right - w - edge), p.1.min(a.bottom - h).max(a.top)))
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: usize, l: isize, _: usize, _: usize) -> isize {
    unsafe {
        match msg {
            WM_SETCURSOR if (l & 0xffff) as u32 == HTCAPTION => { SetCursor(grab(scale(h))); return 1; }
            // 双击不放大
            WM_NCLBUTTONDBLCLK if w as u32 == HTCAPTION => return 0,
            // 整个窗口都算标题区，系统在这里面一直等到松手才返回。窗口和指针都没动过，就是点了一下
            WM_NCLBUTTONDOWN if w as u32 == HTCAPTION => {
                let ((a, _, _), p) = (rects(h), cursor_pos());
                let r = DefSubclassProc(h, msg, w, l);
                let ((b, _, _), q) = (rects(h), cursor_pos());
                if (a.left, a.top) == (b.left, b.top) && (p.0 - q.0).abs() < 4 && (p.1 - q.1).abs() < 4 && let Some(f) = CLICK.get() {
                    let mut at = POINT { x: p.0, y: p.1 };
                    ScreenToClient(h, &mut at);
                    f((at.y as f64 / scale(h)) as f32);
                }
                return r;
            }
            WM_ENTERSIZEMOVE => { HELD.store(true, Relaxed); SIZED.store(false, Relaxed); }
            WM_SIZING => SIZED.store(true, Relaxed),
            _ => {}
        }
        let r = DefSubclassProc(h, msg, w, l);
        match msg {
            WM_EXITSIZEMOVE => {
                HELD.store(false, Relaxed);
                let (o, cw, _) = rects(h);
                let mut c = cfg();
                c.position = Some((o.left, o.top));
                if SIZED.swap(false, Relaxed) { c.width = Some((cw as f64 / scale(h)).round()); }
                c.save();
                r
            }
            // 高度跟着内容走，上下边缘不给拖
            WM_NCHITTEST => (match r as u32 {
                HTTOPLEFT | HTBOTTOMLEFT => HTLEFT,
                HTTOPRIGHT | HTBOTTOMRIGHT => HTRIGHT,
                HTTOP | HTBOTTOM => HTBORDER,
                // 整个窗口都能按住拖动，滚动条除外
                HTCLIENT => {
                    let mut p = POINT { x: l as i16 as i32, y: (l >> 16) as i16 as i32 };
                    ScreenToClient(h, &mut p);
                    if HAS_BAR.load(Relaxed) && p.x as f64 >= rects(h).1 as f64 - BAR * scale(h) { HTCLIENT } else { HTCAPTION }
                }
                _ => return r,
            }) as isize,
            _ => r,
        }
    }
}

pub fn cursor_pos() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p); }
    (p.x, p.y)
}

/// 系统关了动画效果就不动
pub fn animations() -> bool {
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut on as *mut _ as _, 0); }
    on != 0
}

/// Windows 没有自带的张开手掌光标，自己画一个。X 是黑边，点是白底。
const HAND: [&str; 16] = [
    "       XX       ",
    "   XX X..XXX    ",
    "  X..XX..X..X   ",
    "  X..XX..X..X X ",
    "   X..X..X..XX.X",
    "   X..X..X..X..X",
    " XX X.......X..X",
    "X..XX..........X",
    "X...X.........X ",
    " X............X ",
    "  X...........X ",
    "  X..........X  ",
    "   X.........X  ",
    "    X.......X   ",
    "     X......X   ",
    "     X......X   ",
];

fn grab(scale: f64) -> HCURSOR {
    static ALL: [OnceLock<usize>; 3] = [const { OnceLock::new() }; 3];
    let k = (scale.round() as usize).clamp(1, 3);
    *ALL[k - 1].get_or_init(|| {
        let n = 32 * k;
        // 单色光标：先是「与」掩码，再是「异或」掩码。透明 1/0，黑 0/0，白 0/1
        let (mut and, mut xor) = (vec![0xffu8; n * n / 8], vec![0u8; n * n / 8]);
        for y in 0..16 * k {
            for (x, c) in HAND[y / k].bytes().flat_map(|c| std::iter::repeat_n(c, k)).enumerate() {
                let (i, bit) = ((y * n + x) / 8, 0x80 >> (x % 8));
                if c != b' ' { and[i] &= !bit; }
                if c == b'.' { xor[i] |= bit; }
            }
        }
        unsafe { CreateCursor(std::ptr::null_mut(), 8 * k as i32, 8 * k as i32, n as i32, n as i32, and.as_ptr() as _, xor.as_ptr() as _) as usize }
    }) as HCURSOR
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn placing() {
        let a = Screen { left: 0, top: 0, right: 1920, bottom: 1040, scale: 1.0, main: true };
        let b = Screen { left: 1920, top: 0, right: 4480, bottom: 1400, scale: 1.5, main: false };
        let p = |want, all: &[Screen]| place(want, all, (490, 300), 8).unwrap();
        assert_eq!(p(None, &[a, b]), (1920 - 490 - 8 - 16, 16));
        assert_eq!(p(Some((2106, 355)), &[a, b]), (2106, 355));
        // 右边和底部放不下就往回挪
        assert_eq!(p(Some((1800, 900)), &[a]), (1422, 740));
        // 那块屏幕拔掉了
        assert_eq!(p(Some((2106, 355)), &[a]), p(None, &[a]));
        assert_eq!(place(None, &[], (1, 1), 0), None);
    }
    #[test]
    fn hand_is_square() { assert!(HAND.iter().all(|r| r.len() == 16)); }
}
