//! 窗口、托盘、右键菜单，以及把各部分接起来。
use crate::engine::{Engine, Msg};
use crate::env::{data_dir, Config};
use crate::{edges, hooks, server};
use std::sync::mpsc::{channel, Sender};
use std::sync::{atomic::{AtomicBool, Ordering}, Mutex};
use std::time::Duration;
use tauri::menu::{CheckMenuItem, ContextMenu, Menu, MenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt;

/// 默认宽度和最小宽度
const WIDTH: f64 = 490.0;
const MIN_WIDTH: f64 = 360.0;

struct App {
    tx: Mutex<Sender<Msg>>,
    view: Mutex<String>,
    cfg: Mutex<Config>,
    /// 程序自己挪窗口时的目标位置，和它一样的移动不算我拖的
    placed: Mutex<Option<(i32, i32)>>,
    moved: AtomicBool,
}

impl App {
    fn width(&self) -> f64 { self.cfg.lock().unwrap().width.unwrap_or(WIDTH).max(MIN_WIDTH) }
}

/// (菜单项, 悬停展开后的说明)。系统菜单没有悬停提示，用子菜单代替
fn quota_text(known: bool) -> (&'static str, &'static str) {
    if known { ("额度：已获取", "显示在窗口顶部") } else { ("额度：无法获取", "Claude 桌面应用没有公开途径可以读取 5 小时和 7 天的额度") }
}

#[tauri::command]
fn view(app: State<App>) -> String { app.view.lock().unwrap().clone() }

#[tauri::command]
fn fit(win: WebviewWindow, height: f64) {
    let _ = win.set_size(LogicalSize::new(win.state::<App>().width(), height.clamp(40.0, 2000.0)));
    place(&win, height);
}

#[tauri::command]
fn row_menu(app: AppHandle, win: WebviewWindow, id: String) -> tauri::Result<()> {
    let a = MenuItem::with_id(&app, format!("handled|{id}"), "标记为已处理", true, None::<&str>)?;
    let b = MenuItem::with_id(&app, format!("force|{id}"), "标记为已完成", true, None::<&str>)?;
    Menu::with_items(&app, &[&a, &b])?.popup(win.as_ref().window())
}

/// 放到记住的位置；屏幕没了就回到主屏右上角，底部放不下就往上挪。
fn place(win: &WebviewWindow, height: f64) {
    let app = win.state::<App>();
    let want = app.cfg.lock().unwrap().position;
    let width = app.width();
    let mons = win.available_monitors().unwrap_or_default();
    let inside = |p: (i32, i32)| mons.iter().find(|m| {
        let a = m.work_area();
        p.0 + 100 > a.position.x && p.0 + 40 < a.position.x + a.size.width as i32 && p.1 + 10 >= a.position.y && p.1 + 20 < a.position.y + a.size.height as i32
    }).cloned();
    let (pos, mon) = match want.and_then(|p| inside(p).map(|m| (p, m))) {
        Some(x) => x,
        None => {
            let Some(m) = win.primary_monitor().ok().flatten().or_else(|| mons.first().cloned()) else { return };
            let a = m.work_area();
            ((a.position.x + a.size.width as i32 - ((width + 16.0) * m.scale_factor()) as i32, a.position.y + 16), m)
        }
    };
    let a = mon.work_area();
    let bottom = a.position.y + a.size.height as i32 - (height * mon.scale_factor()) as i32;
    let right = a.position.x + a.size.width as i32 - (width * mon.scale_factor()) as i32;
    let p = (pos.0.min(right), pos.1.min(bottom).max(a.position.y));
    if win.outer_position().is_ok_and(|q| (q.x, q.y) == p) { return; }
    *app.placed.lock().unwrap() = Some(p);
    let _ = win.set_position(PhysicalPosition::new(p.0, p.1));
}

fn toggle(app: &AppHandle) {
    let Some(w) = app.get_webview_window("main") else { return };
    if w.is_visible().unwrap_or(false) { let _ = w.hide(); } else { let _ = w.show(); }
}

fn quit(app: &AppHandle) {
    let st = app.state::<App>();
    let (tx, rx) = channel();
    let _ = st.tx.lock().unwrap().send(Msg::Quit(tx));
    let _ = rx.recv_timeout(Duration::from_secs(2));
    st.cfg.lock().unwrap().save();
    app.exit(0);
}

fn on_menu(app: &AppHandle, id: &str, auto: &CheckMenuItem<tauri::Wry>) {
    let send = |m| { let _ = app.state::<App>().tx.lock().unwrap().send(m); };
    match id.split_once('|') {
        Some(("handled", s)) => send(Msg::Handled(s.into())),
        Some(("force", s)) => send(Msg::ForceDone(s.into())),
        _ => match id {
            "toggle" => toggle(app),
            "autostart" => {
                let al = app.autolaunch();
                let on = al.is_enabled().unwrap_or(false);
                let _ = if on { al.disable() } else { al.enable() };
                let _ = auto.set_checked(al.is_enabled().unwrap_or(false));
            }
            "quit" => quit(app),
            _ => {}
        },
    }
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
    match std::env::args().nth(1).as_deref() {
        Some("--remove-hooks") => std::process::exit(hooks::uninstall().map_or(1, |_| 0)),
        Some("--uninstall") => std::process::exit(uninstall()),
        _ => {}
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") { let _ = w.show(); }
        }))
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))
        .invoke_handler(tauri::generate_handler![view, fit, row_menu])
        .setup(|app| {
            let mut cfg = Config::load();
            let (tx, rx) = channel();
            // 端口被占就换一个空闲的，hooks 跟着改
            let port = server::start(cfg.port, cfg.token.clone(), tx.clone(), Msg::Hook)
                .or_else(|_| server::start(0, cfg.token.clone(), tx.clone(), Msg::Hook));
            let error = match port {
                Ok(p) => { cfg.port = p; cfg.save(); hooks::install(p, &cfg.token).err() }
                Err(e) => Some(format!("无法接收事件，本机端口打开失败：{e}")),
            };
            let engine = Engine::new(&cfg, error);
            let width = cfg.width.unwrap_or(WIDTH).max(MIN_WIDTH);
            app.manage(App { tx: Mutex::new(tx), view: Mutex::new(r#"{"rows":[],"error":null,"quota":null}"#.into()), cfg: Mutex::new(cfg), placed: Mutex::new(None), moved: AtomicBool::new(false) });

            let win = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("AgentInsight").inner_size(width, 90.0).min_inner_size(MIN_WIDTH, 40.0).decorations(false).resizable(true).maximizable(false).minimizable(false)
                .always_on_top(true).skip_taskbar(true).focused(false).shadow(true).visible(true).build()?;
            #[cfg(windows)]
            edges::attach(win.hwnd()?.0);
            place(&win, 90.0);
            let h = app.handle().clone();
            win.on_window_event(move |e| match e {
                WindowEvent::Moved(p) => {
                    let st = h.state::<App>();
                    if *st.placed.lock().unwrap() != Some((p.x, p.y)) && p.x > -30_000 {
                        st.cfg.lock().unwrap().position = Some((p.x, p.y));
                        st.moved.store(true, Ordering::Relaxed);
                    }
                }
                WindowEvent::Resized(s) if edges::sizing() => {
                    let st = h.state::<App>();
                    let k = h.get_webview_window("main").and_then(|w| w.scale_factor().ok()).unwrap_or(1.0);
                    st.cfg.lock().unwrap().width = Some((s.width as f64 / k).round());
                    st.moved.store(true, Ordering::Relaxed);
                }
                WindowEvent::CloseRequested { api, .. } => { api.prevent_close(); toggle(&h); }
                _ => {}
            });

            let toggle_i = MenuItem::with_id(app, "toggle", "显示/隐藏", true, None::<&str>)?;
            let auto = CheckMenuItem::with_id(app, "autostart", "开机启动", true, app.autolaunch().is_enabled().unwrap_or(false), None::<&str>)?;
            let why = MenuItem::with_id(app, "why", quota_text(false).1, false, None::<&str>)?;
            let quota = Submenu::with_id_and_items(app, "quota", quota_text(false).0, true, &[&why])?;
            let quit_i = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            TrayIconBuilder::with_id("tray").icon(app.default_window_icon().unwrap().clone()).tooltip("AgentInsight")
                .menu(&Menu::with_items(app, &[&toggle_i, &quota, &auto, &quit_i])?).show_menu_on_left_click(false)
                .on_tray_icon_event(|t, e| if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e { toggle(t.app_handle()) })
                .build(app)?;
            app.on_menu_event(move |a, e| on_menu(a, e.id().as_ref(), &auto));

            let h = app.handle().clone();
            let had = AtomicBool::new(false);
            std::thread::spawn(move || engine.run(rx, |v, known| {
                if had.swap(known, Ordering::Relaxed) != known {
                    let (t, w) = quota_text(known);
                    let _ = quota.set_text(t);
                    let _ = why.set_text(w);
                }
                *h.state::<App>().view.lock().unwrap() = v.clone();
                let _ = h.emit("view", v);
            }));
            let h = app.handle().clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_secs(1));
                let st = h.state::<App>();
                if st.moved.swap(false, Ordering::Relaxed) { st.cfg.lock().unwrap().save(); }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("启动失败");
}
