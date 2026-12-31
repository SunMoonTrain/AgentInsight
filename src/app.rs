//! 把各部分接起来：启动、托盘、菜单、单实例、卸载。
use crate::engine::{Engine, Msg, View};
use crate::env::{data_dir, session_link, Config};
use crate::ui::Board;
use crate::{hooks, server, sound, win};
use gpui_kit::{point, px, size, App, AppContext, Bounds, WindowBounds, WindowKind, WindowOptions};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use tray_icon::menu::{CheckMenuItem, ContextMenu, Menu, MenuEvent, MenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND};
use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject, INFINITE};

static CFG: OnceLock<Mutex<Config>> = OnceLock::new();
static ENGINE: OnceLock<Mutex<Sender<Msg>>> = OnceLock::new();
static WINDOW: OnceLock<usize> = OnceLock::new();

pub fn cfg() -> MutexGuard<'static, Config> { CFG.get_or_init(|| Mutex::new(Config::default())).lock().unwrap() }
fn send(m: Msg) { if let Some(tx) = ENGINE.get() { let _ = tx.lock().unwrap().send(m); } }

/// 发给界面线程的事
enum Ui { View(View), Toggle, Show, Menu(String), Click(f32) }

/// (菜单项, 悬停展开后的说明)。系统菜单没有悬停提示，用子菜单代替
fn quota_text(known: bool) -> (&'static str, &'static str) {
    if known { ("额度：已获取", "显示在窗口顶部") } else { ("额度：无法获取", "没有找到 Claude 桌面应用的用量记录，或它超过 1 小时没更新") }
}

/// 只开一个。已经开着就让它露出来，返回 false。名字和旧版一样，新旧两版也不会同时跑。
fn only_one(ui: async_channel::Sender<Ui>) -> bool {
    let id = std::env::var("AGENTINSIGHT_DATA").map(|d| d.replace(['\\', '/', ':'], "-")).unwrap_or_else(|_| "app.agentinsight.widget".into());
    let wide = |s: String| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        let ev = CreateEventW(std::ptr::null(), 0, 0, wide(format!("{id}-show")).as_ptr());
        // 句柄留着不关，程序在它就在
        CreateMutexW(std::ptr::null(), 1, wide(format!("{id}-sim")).as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS { SetEvent(ev); return false; }
        let ev = ev as usize;
        std::thread::spawn(move || while WaitForSingleObject(ev as _, INFINITE) == 0 { let _ = ui.send_blocking(Ui::Show); });
    }
    true
}

fn autostart() -> Option<auto_launch::AutoLaunch> {
    auto_launch::AutoLaunchBuilder::new().set_app_name("AgentInsight").set_app_path(std::env::current_exe().ok()?.to_str()?).build().ok()
}

fn row_menu(id: &str) {
    let a = MenuItem::with_id(format!("handled|{id}"), "标记为已处理", true, None);
    let b = MenuItem::with_id(format!("force|{id}"), "标记为已完成", true, None);
    let (Ok(m), Some(h)) = (Menu::with_items(&[&a, &b]), WINDOW.get()) else { return };
    unsafe { m.show_context_menu_for_hwnd(*h as isize, None); }
}

/// 卸载：先移除 hooks，再删文件。
fn uninstall() -> i32 {
    if let Err(e) = hooks::uninstall() { eprintln!("{e}"); return 1; }
    let exe = std::env::current_exe().unwrap_or_default();
    let un = exe.with_file_name("uninstall.exe");
    if un.exists() {
        // 安装版：剩下的交给系统卸载程序（它会关掉正在运行的窗口、删程序和数据）
        return if std::process::Command::new(un).spawn().is_ok() { 0 } else { 1 };
    }
    let _ = std::fs::remove_dir_all(data_dir());
    0
}

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--remove-hooks") => std::process::exit(hooks::uninstall().map_or(1, |_| 0)),
        Some("--uninstall") => std::process::exit(uninstall()),
        #[cfg(debug_assertions)]
        Some("--demo") => {
            let v = crate::demo::view(args.get(1).map_or("all", String::as_str));
            let (tx, rx) = async_channel::unbounded();
            // --demo finish：1 秒后全部变「已完成」，看打勾动画
            if args.get(1).is_some_and(|a| a == "finish") {
                let mut w = v.clone();
                for r in &mut w.rows { r.status = crate::model::Status::Done; r.clock_from = None; }
                std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(1)); let _ = tx.send_blocking(Ui::View(w)); std::thread::park(); });
            }
            return window(v, rx, None);
        }
        _ => {}
    }
    let (ui, rx) = async_channel::unbounded();
    if !only_one(ui.clone()) { return; }

    let mut c = Config::load();
    let (tx, erx) = channel();
    // 端口被占就换一个空闲的，hooks 跟着改
    let port = server::start(c.port, c.token.clone(), tx.clone(), Msg::Hook).or_else(|_| server::start(0, c.token.clone(), tx.clone(), Msg::Hook));
    let error = match port {
        Ok(p) => { c.port = p; c.save(); hooks::install(p, &c.token).err() }
        Err(e) => Some(format!("无法接收事件，本机端口打开失败：{e}")),
    };
    let engine = Engine::new(&c, error);
    let _ = CFG.set(Mutex::new(c));
    let _ = ENGINE.set(Mutex::new(tx));
    let out = ui.clone();
    std::thread::spawn(move || engine.run(erx, |v| { let _ = out.send_blocking(Ui::View(v)); }, |c| if cfg().sound { sound::play(c); }));
    window(View::default(), rx, Some(ui));
}

struct Tray { _icon: Option<tray_icon::TrayIcon>, quota: Submenu, why: MenuItem, sound: CheckMenuItem, auto: CheckMenuItem }

fn tray(ui: async_channel::Sender<Ui>) -> Tray {
    let (t, w) = quota_text(false);
    let why = MenuItem::with_id("why", w, false, None);
    let quota = Submenu::with_id("quota", t, true);
    let _ = quota.append(&why);
    let sound = CheckMenuItem::with_id("sound", "提示音", true, cfg().sound, None);
    let auto = CheckMenuItem::with_id("autostart", "开机启动", true, autostart().is_some_and(|a| a.is_enabled().unwrap_or(false)), None);
    let menu = Menu::with_items(&[&MenuItem::with_id("toggle", "显示/隐藏", true, None), &quota, &sound, &auto, &MenuItem::with_id("quit", "退出", true, None)]).unwrap_or_default();
    let tx = ui.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| { let _ = tx.send_blocking(Ui::Menu(e.id().0.clone())); })));
    TrayIconEvent::set_event_handler(Some(move |e| if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e { let _ = ui.send_blocking(Ui::Toggle); }));
    let mut b = TrayIconBuilder::new().with_tooltip("AgentInsight").with_menu(Box::new(menu)).with_menu_on_left_click(false);
    if let Ok(i) = Icon::from_resource(1, None) { b = b.with_icon(i); }
    Tray { _icon: b.build().ok(), quota, why, sound, auto }
}

fn quit(cx: &mut App) {
    let (tx, rx) = channel();
    send(Msg::Quit(tx));
    let _ = rx.recv_timeout(Duration::from_secs(2));
    cx.quit();
}

fn window(first: View, rx: async_channel::Receiver<Ui>, ui: Option<async_channel::Sender<Ui>>) {
    gpui_kit::application().run(move |cx: &mut App| {
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size: size(px(win::width() as f32), px(90.)) })),
            window_min_size: Some(size(px(win::MIN_WIDTH as f32), px(40.))),
            titlebar: None, focus: false, show: false, kind: WindowKind::PopUp, is_resizable: false, is_minimizable: false, inactive_frame_interval: None, ..Default::default()
        };
        cx.spawn(async move |cx| {
            let made = cx.open_window(opts, |window, cx| {
                let h = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) { Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(), _ => 0 };
                let _ = WINDOW.set(h as usize);
                win::attach(h as HWND);
                window.on_window_should_close(cx, move |_, _| { win::show(h as HWND, false); false });
                cx.new(|cx| Board::new(first, h as HWND, row_menu, window, cx))
            }).await;
            let Ok(board) = made else { return };
            let h = *WINDOW.get().unwrap() as HWND;
            #[cfg(debug_assertions)]
            if std::env::args().any(|a| a == "tip") {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = board.update(cx, |b, _, _| b.demo_tip());
            }
            if let Some(ui) = ui.clone() { win::on_click(move |y| { let _ = ui.send_blocking(Ui::Click(y)); }); }
            let tray = ui.map(tray);
            let mut known = false;
            let toggle = |on: bool, cx: &mut gpui_kit::AsyncApp| { let _ = board.update(cx, |b, _, cx| { b.hide_tip(); win::show(h, on); cx.notify(); }); };
            while let Ok(m) = rx.recv().await {
                match m {
                    Ui::View(v) => {
                        if let Some(t) = tray.as_ref().filter(|_| known != v.quota.is_some()) {
                            known = v.quota.is_some();
                            let (a, b) = quota_text(known);
                            t.quota.set_text(a);
                            t.why.set_text(b);
                        }
                        let _ = board.update(cx, |b, _, cx| b.update(v, cx));
                    }
                    // 点一行，在桌面应用里打开那个会话
                    Ui::Click(y) => if let Ok(Some(l)) = board.update(cx, |b, _, _| b.hit(y).and_then(|h| session_link(&h))) { win::open(&l); },
                    Ui::Show => toggle(true, cx),
                    Ui::Toggle => toggle(!win::visible(h), cx),
                    Ui::Menu(id) => match id.split_once('|') {
                        Some(("handled", s)) => send(Msg::Handled(s.into())),
                        Some(("force", s)) => send(Msg::ForceDone(s.into())),
                        _ => match id.as_str() {
                            "toggle" => toggle(!win::visible(h), cx),
                            "sound" => {
                                let on = { let mut c = cfg(); c.sound = !c.sound; c.save(); c.sound };
                                if let Some(t) = &tray { t.sound.set_checked(on); }
                                // 打开时响一声，让人知道是什么声音
                                if on { sound::play(sound::Chime::Done); }
                            }
                            "autostart" => if let Some(a) = autostart() {
                                let _ = if a.is_enabled().unwrap_or(false) { a.disable() } else { a.enable() };
                                if let Some(t) = &tray { t.auto.set_checked(a.is_enabled().unwrap_or(false)); }
                            },
                            "quit" => cx.update(quit),
                            _ => {}
                        },
                    },
                }
            }
        }).detach();
    });
}
