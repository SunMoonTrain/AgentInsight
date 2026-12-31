//! 悬停提示。用系统自带的提示窗，能伸到悬浮窗外面；画在窗口里会被裁掉。
use crate::win::cursor_pos;
use std::cell::RefCell;
use windows_sys::core::w;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub struct Tip { hwnd: HWND, owner: HWND, text: RefCell<Vec<u16>> }

impl Tip {
    pub fn new(owner: HWND) -> Self {
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_BAR_CLASSES });
            let hwnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, TOOLTIPS_CLASSW, std::ptr::null(), WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP,
                0, 0, 0, 0, owner, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            let t = Self { hwnd, owner, text: RefCell::new(vec![0]) };
            SendMessageW(hwnd, TTM_ADDTOOLW, 0, &t.info() as *const _ as isize);
            // 设了最大宽度才认换行
            SendMessageW(hwnd, TTM_SETMAXTIPWIDTH, 0, 600);
            t
        }
    }

    fn info(&self) -> TTTOOLINFOW {
        TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32, uFlags: TTF_TRACK | TTF_ABSOLUTE | TTF_IDISHWND, hwnd: self.owner, uId: self.owner as usize,
            lpszText: self.text.borrow_mut().as_mut_ptr(), ..unsafe { std::mem::zeroed() }
        }
    }

    pub fn show(&self, text: &str, dark: bool) {
        *self.text.borrow_mut() = text.encode_utf16().chain([0]).collect();
        let (x, y) = cursor_pos();
        unsafe {
            SetWindowTheme(self.hwnd, if dark { w!("DarkMode_Explorer") } else { w!("Explorer") }, std::ptr::null());
            let i = self.info();
            SendMessageW(self.hwnd, TTM_UPDATETIPTEXTW, 0, &i as *const _ as isize);
            SendMessageW(self.hwnd, TTM_TRACKPOSITION, 0, ((((y + 20) as u16 as u32) << 16) | (x + 4) as u16 as u32) as isize);
            SendMessageW(self.hwnd, TTM_TRACKACTIVATE, 1, &i as *const _ as isize);
        }
    }

    pub fn hide(&self) { unsafe { SendMessageW(self.hwnd, TTM_TRACKACTIVATE, 0, &self.info() as *const _ as isize); } }
}
