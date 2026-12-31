//! 界面：给一份数据，画出来。不碰状态判断。
use crate::engine::View;
use crate::env::now;
use crate::fmt::*;
use crate::model::{Ms, Row, Status};
use crate::tip::Tip;
use crate::win;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};
use std::sync::Arc;
use std::time::Duration;
use windows_sys::Win32::Foundation::HWND;

struct Colors {
    bg: u32, head: u32, line: u32, hover: u32, text: u32, sub: u32, faint: u32, wait: u32, wait_bg: u32, run: u32, done: u32, cut: u32, cut_bg: u32,
    quiet: u32, quiet_bg: u32, ring: u32, used: u32, warn: u32, bad: u32,
}
const LIGHT: Colors = Colors {
    bg: 0xfbfbfa, head: 0xf1f1ef, line: 0xe3e3df, hover: 0xf3f3f0, text: 0x1d1e20, sub: 0x5f6368, faint: 0x8b8f94, wait: 0x2f62d9, wait_bg: 0xe8eefc, run: 0xc15f3c, done: 0x1c7f4f,
    cut: 0xa8327f, cut_bg: 0xf9e4f1, quiet: 0x7a6200, quiet_bg: 0xf6eec9, ring: 0xd3d3ce, used: 0x8e9298, warn: 0xc96a10, bad: 0xd1352b,
};
const DARK: Colors = Colors {
    bg: 0x1e2023, head: 0x26282c, line: 0x33363b, hover: 0x282b2f, text: 0xeceef0, sub: 0xaab0b7, faint: 0x7e858d, wait: 0x8fb0ff, wait_bg: 0x26324d, run: 0xd97757, done: 0x63c793,
    cut: 0xf39ad0, cut_bg: 0x46263a, quiet: 0xe6cf6b, quiet_bg: 0x3b3520, ring: 0x44494f, used: 0xb9bec5, warn: 0xf0943e, bad: 0xff6b60,
};

/// 一行 62 像素，8 行之后滚动
const ROW: f32 = 62.0;
const MAX_LIST: f32 = ROW * 8.0;
const RING_MS: Ms = 300;
const TICK_MS: Ms = 1_200;

/// 每行自己的动画状态
struct Anim { status: Status, pct: f64, from: f64, ring_at: Ms, done_at: Ms }

pub struct Board {
    view: View,
    anims: HashMap<String, Anim>,
    scroll: ScrollHandle,
    grabbed: Option<Pixels>,
    hwnd: HWND,
    tip: Tip,
    /// 鼠标正停着的地方，和要显示的提示
    hover: Option<(SharedString, String)>,
    /// 这次移动有没有落在带提示的地方
    touched: bool,
    fitted: (f32, f32),
    moving: bool,
    ticker: Task<()>,
    on_menu: fn(&str),
}

impl Board {
    pub fn new(view: View, hwnd: HWND, on_menu: fn(&str), window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        let mut b = Self {
            view: View::default(), anims: HashMap::new(), scroll: ScrollHandle::new(), grabbed: None, hwnd, tip: Tip::new(hwnd), hover: None, touched: false,
            fitted: (0.0, 0.0), moving: true, ticker: Task::ready(()), on_menu,
        };
        b.update(view, cx);
        b
    }

    pub fn update(&mut self, view: View, cx: &mut Context<Self>) {
        let now = now();
        self.moving = win::animations();
        self.anims.retain(|id, _| view.rows.iter().any(|r| r.id == *id));
        for r in &view.rows {
            let pct = ring(r).pct.min(100.0);
            let a = self.anims.entry(r.id.clone()).or_insert(Anim { status: r.status, pct, from: pct, ring_at: 0, done_at: 0 });
            // 刚变成「已完成」时打勾动画放一次；换位置、刷新都不重放
            if a.status == Status::Running && r.status == Status::Done { a.done_at = now; }
            a.status = r.status;
            if a.pct != pct { a.from = a.shown(now, self.moving); a.pct = pct; a.ring_at = now; }
        }
        self.view = view;
        self.wake(cx);
        cx.notify();
    }

    /// 只在需要时重画：打勾和圆环过渡 30 次/秒，小圆点 10 次/秒，平时一秒一次。
    fn wait(&self) -> Duration {
        let now = now();
        let fast = self.moving && self.anims.values().any(|a| now - a.ring_at < RING_MS || now - a.done_at < TICK_MS);
        let dots = self.moving && self.view.rows.iter().any(|r| r.status != Status::Done);
        Duration::from_millis(if !win::visible(self.hwnd) { 1000 } else if fast { 33 } else if dots { 100 } else { 1005 - (now % 1000) as u64 })
    }

    fn wake(&mut self, cx: &mut Context<Self>) {
        let first = self.wait();
        self.ticker = cx.spawn(async move |this, cx| {
            let mut wait = first;
            loop {
                cx.background_executor().timer(wait).await;
                let next = this.update(cx, |b, cx| { if win::visible(b.hwnd) { cx.notify(); } b.wait() });
                match next { Ok(n) => wait = n, Err(_) => return }
            }
        });
    }

    fn point_at(&mut self, id: &SharedString, text: &str, dark: bool, cx: &mut Context<Self>) {
        self.touched = true;
        if self.hover.as_ref().is_some_and(|h| h.0 == *id) { return; }
        self.tip.hide();
        self.hover = Some((id.clone(), text.into()));
        if text.is_empty() { return; }
        let id = id.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let _ = this.update(cx, |b, _| if let Some((h, t)) = &b.hover && *h == id { b.tip.show(t, dark) });
        }).detach();
    }

    #[cfg(debug_assertions)]
    pub fn demo_tip(&self) { self.tip.show("父对话：优化图片加载速度\n项目：web-shop", true); }

    /// 点在哪一行上（窗口内的逻辑像素），返回那个会话在桌面应用里的编号
    pub fn hit(&self, y: f32) -> Option<String> {
        let list = self.scroll.bounds();
        if y < list.top().as_f32() || y >= list.bottom().as_f32() { return None; }
        let i = ((y - list.top().as_f32() - self.scroll.offset().y.as_f32()) / ROW) as usize;
        self.view.rows.get(i)?.host.clone()
    }

    pub fn hide_tip(&mut self) { if self.hover.take().is_some() { self.tip.hide(); } }
}

impl Anim {
    fn shown(&self, now: Ms, moving: bool) -> f64 {
        let t = (now - self.ring_at) as f64 / RING_MS as f64;
        if !moving || t >= 1.0 { return self.pct; }
        self.from + (self.pct - self.from) * (1.0 - (1.0 - t.max(0.0)).powi(3))
    }
}

impl Render for Board {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        #[cfg(debug_assertions)]
        let dark = dark && !std::env::args().any(|a| a == "light");
        let c = if dark { &DARK } else { &LIGHT };
        // 鼠标离开窗口时框架只会重画，不会通知里面的元素
        if !window.is_window_hovered() { self.hide_tip(); }
        let now = now();
        let ui = Font {
            fallbacks: Some(FontFallbacks::from_fonts(vec!["Microsoft YaHei UI".into()])),
            // 数字等宽，走秒时不抖
            features: FontFeatures(Arc::new(vec![("tnum".into(), 1)])),
            ..font("Segoe UI")
        };

        let head = self.view.quota.map(|q| {
            let part = |name: &'static str, left: Option<u8>| left.map(|n| {
                let (ink, stroke) = inks(quota_tone(n), c, c.faint);
                div().flex().items_center().gap(px(5.)).child(name).child(circle(RingKind::Arc, n as f64, stroke, c)).child(div().text_color(rgb(ink)).child(format!("剩 {n}%")))
            });
            div().id("head").flex_none().h(px(34.)).px(px(14.)).flex().items_center().justify_between().bg(rgb(c.head)).text_color(rgb(c.sub)).text_size(px(14.))
                .on_mouse_move(tipped("head".into(), format!("{} 更新", moment(q.at, now)), dark, cx))
                .children(part("5 小时", q.five)).children(part("7 天", q.seven))
        });
        let has_head = head.is_some();

        let moving = self.moving;
        let mut rows = Vec::new();
        for (i, r) in self.view.rows.iter().enumerate() {
            rows.push(row(r, &self.anims[&r.id], c, now, moving, i > 0 || has_head, self.on_menu, dark, cx));
        }
        let n = rows.len();
        let full = ROW * n as f32;
        win::set_bar(full > MAX_LIST);

        // 内容多高，窗口就多高
        let me = cx.weak_entity();
        let measure = canvas(move |b, window, cx| {
            let want = (b.size.height.as_f32(), window.scale_factor());
            let _ = me.update(cx, |this, cx| if this.fitted != want {
                let first = this.fitted.0 == 0.0;
                this.fitted = want;
                let h = this.hwnd as isize;
                // 正在画的时候不能改窗口大小，画完再改
                cx.spawn(async move |_, _| {
                    win::fit(h as HWND, want.0 as f64);
                    // 大小和位置都对了才第一次露面，免得闪一下
                    if first { win::show(h as HWND, true); }
                }).detach();
            });
        }, |_, _, _, _| {}).absolute().size_full();

        let note = |top: bool| div().flex_none().px(px(14.)).py(px(14.)).when(top, |d| d.border_t_1().border_color(rgb(c.line))).text_size(px(14.));
        div().size_full().flex().flex_col().bg(rgb(c.bg)).text_color(rgb(c.text)).font(ui).text_size(px(15.)).line_height(relative(1.4))
            .on_mouse_down(MouseButton::Left, cx.listener(|b, _, _, _| b.hide_tip()))
            // 里面的元素先收到，最后才轮到这里
            .on_mouse_move(cx.listener(|b, _, _, _| if !std::mem::take(&mut b.touched) { b.hide_tip() }))
            .child(div().relative().flex_none().w_full().flex().flex_col()
                .child(measure)
                .children(head)
                .child(div().relative().flex_none().w_full().h(px(full.min(MAX_LIST)))
                    .child(div().id("list").size_full().overflow_y_scroll().track_scroll(&self.scroll).children(rows))
                    .when(full > MAX_LIST, |d| d.child(self.bar(full, c, cx))))
                .when(n == 0, |d| d.child(note(has_head).text_color(rgb(c.faint)).child("暂无会话")))
                .children(self.view.error.clone().map(|e| note(true).text_color(rgb(c.bad)).child(e))))
    }
}

impl Board {
    /// 滚动条：浮在右边，可以拖。这一条不能拿来拖窗口（见 win.rs 的命中测试）。
    fn bar(&self, full: f32, c: &'static Colors, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let thumb = MAX_LIST * MAX_LIST / full;
        let room = full - MAX_LIST;
        let k = room / (MAX_LIST - thumb);
        let y = (-self.scroll.offset().y.as_f32() / k).clamp(0.0, MAX_LIST - thumb);
        let jump = move |b: &mut Self, to: f32, cx: &mut Context<Self>| {
            b.scroll.set_offset(point(px(0.), px(-(to * k).clamp(0.0, room))));
            cx.notify();
        };
        div().id("bar").absolute().right_0().top_0().w(px(win::BAR as f32)).h_full().occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(move |b, e: &MouseDownEvent, _, cx| {
                let at = e.position.y - b.scroll.bounds().top();
                let inside = at.as_f32() >= y && at.as_f32() <= y + thumb;
                b.grabbed = Some(if inside { at - px(y) } else { px(thumb / 2.) });
                if !inside { jump(b, at.as_f32() - thumb / 2., cx); }
                cx.stop_propagation();
            }))
            .on_mouse_move(cx.listener(move |b, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button != Some(MouseButton::Left) { b.grabbed = None; }
                if let Some(g) = b.grabbed { jump(b, (e.position.y - b.scroll.bounds().top() - g).as_f32(), cx); }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|b, _, _, _| b.grabbed = None))
            .child(div().absolute().right(px(2.)).top(px(y)).w(px(5.)).h(px(thumb)).rounded_full().bg(rgb(c.faint)).opacity(0.6))
    }
}

/// 停够半秒就显示提示
fn tipped(id: SharedString, text: String, dark: bool, cx: &mut Context<Board>) -> impl Fn(&MouseMoveEvent, &mut Window, &mut App) + use<> {
    let me = cx.weak_entity();
    move |_, _, cx| { let _ = me.update(cx, |b, cx| b.point_at(&id, &text, dark, cx)); }
}

#[allow(clippy::too_many_arguments)]
fn row(
    r: &Row, a: &Anim, c: &'static Colors, now: Ms, moving: bool, ruled: bool, on_menu: fn(&str),
    dark: bool, cx: &mut Context<Board>,
) -> Stateful<Div> {
    let id = |k: &str| SharedString::from(format!("{k}|{}", r.id));
    let done = r.status == Status::Done;
    // 单行、放不下就省略号
    let clip = |k: &str, shrink: f32| { let mut d = div().id(id(k)).min_w_0().truncate(); d.style().flex_shrink = Some(shrink); d };
    let color = match r.status { Status::Waiting => c.wait, Status::Running => c.run, Status::Done => c.done };

    let from = match &r.parent {
        // 父对话标题要认得出来：和标题按比例一起缩，不像项目名那样先让位
        Some(p) => clip("from", 1.0).max_w(relative(0.5)).child(format!("↳ {p}")),
        None => clip("from", 5.0).max_w(px(120.)).child(r.project.clone()),
    };
    let from_tip = r.parent.as_ref().map_or_else(|| r.project.clone(), |p| format!("父对话：{p}\n项目：{}", r.project));
    let at = match (r.changed_at, r.status) {
        (None, _) => String::new(),
        (Some(t), Status::Waiting) => format!("{} 起", moment(t, now)),
        (Some(t), _) => ago(t, now),
    };
    let at_tip = r.changed_at.map_or(String::new(), |t| format!("{} 变更为「{}」", exact(t), label(r.status)));
    let l1 = div().flex().items_baseline()
        .child(clip("title", 1.0).font_weight(FontWeight::SEMIBOLD).when(done, |d| d.text_color(rgb(c.sub))).child(r.title.clone()).on_mouse_move(tipped(id("title"), r.title.clone(), dark, cx)))
        .child(from.min_w(px(34.)).ml(px(7.)).text_size(px(13.)).text_color(rgb(c.faint)).on_mouse_move(tipped(id("from"), from_tip, dark, cx)))
        .child(div().id(id("at")).flex_none().ml_auto().pl(px(10.)).text_size(px(13.)).text_color(rgb(c.faint)).child(at).on_mouse_move(tipped(id("at"), at_tip, dark, cx)))
        .child(div().flex_none().pl(px(10.)).when(done, |d| d.text_color(rgb(c.sub))).child(clock(r.clock_from.map_or(r.elapsed, |f| now - f))));

    let mark = |fg: u32, bg: u32| (rgb(fg), rgb(bg));
    let tone = match r.tone { Some("cut") => Some(mark(c.cut, c.cut_bg)), Some("quiet") => Some(mark(c.quiet, c.quiet_bg)), Some("ask") => Some(mark(c.wait, c.wait_bg)), _ => None };
    let line = clip("line", 1.0).child(r.line.clone())
        .when(r.status == Status::Waiting, |d| d.text_color(rgb(c.text)))
        .when_some(tone, |d, (fg, bg)| d.px(px(7.)).rounded(px(5.)).font_weight(FontWeight::SEMIBOLD).text_color(fg).bg(bg))
        .on_mouse_move(tipped(id("line"), r.line.clone(), dark, cx));
    let used = r.step_since.map(|t| now - t).filter(|u| *u >= r.step_min);

    let g = ring(r);
    let arc = a.shown(now, moving);
    let (ink, stroke) = inks(g.tone, c, c.sub);
    let since = if moving { now - a.done_at } else { TICK_MS };
    let (status, still) = (r.status, !moving);
    let mark = canvas(|_, _, _| {}, move |b, _, w, _| paint_mark(w, b.origin, status, now, since, still, color)).size(px(16.)).flex_none();
    let l2 = div().mt(px(2.)).flex().items_center().text_size(px(14.)).text_color(rgb(c.sub))
        .child(line)
        .children(used.map(|u| div().flex_none().ml(px(6.)).text_color(rgb(c.faint)).child(step(u))))
        .child(div().id(id("ctx")).flex_none().ml_auto().pl(px(10.)).flex().items_center().gap(px(5.)).text_size(px(13.)).text_color(rgb(ink)).child(circle(g.kind, arc, stroke, c)).child(g.text)
            .on_mouse_move(tipped(id("ctx"), g.tip, dark, cx)))
        .child(div().flex_none().ml(px(10.)).flex().items_center().gap(px(4.)).text_color(rgb(color)).when(r.status == Status::Waiting, |d| d.font_weight(FontWeight::SEMIBOLD))
            .child(mark).child(label(r.status)));

    let key = r.id.clone();
    div().id(id("row")).flex_none().w_full().h(px(ROW)).px(px(14.)).map(|d| if ruled { d.pt(px(8.)).border_t_1().border_color(rgb(c.line)) } else { d.pt(px(9.)) })
        .map(|d| if r.status == Status::Waiting { d.bg(rgb(c.wait_bg)) } else { d.hover(|s| s.bg(rgb(c.hover))) })
        .on_mouse_down(MouseButton::Right, cx.listener(move |b, _, _, cx| {
            b.hide_tip();
            cx.stop_propagation();
            // 菜单会一直占着到关掉，要等这次处理完再弹
            let key = key.clone();
            cx.spawn(async move |_, _| on_menu(&key)).detach();
        }))
        .child(l1).child(l2)
}

/// (文字颜色, 圆环颜色)
fn inks(t: Tone, c: &Colors, plain: u32) -> (u32, u32) {
    match t { Tone::Bad => (c.bad, c.bad), Tone::Warn => (c.warn, c.warn), Tone::Plain => (plain, c.used) }
}

/// 小圆环：从正上方开始顺时针画 pct
fn circle(kind: RingKind, pct: f64, stroke: u32, c: &'static Colors) -> impl IntoElement {
    canvas(|_, _, _| {}, move |b, _, w, _| {
        let mid = b.center();
        if kind == RingKind::Unknown {
            for i in 0..8 { let s = i as f32 * TAU / 8.0; stroke_arc(w, mid, 6.0, s, s + TAU / 8.0 * 0.467, 2.0, rgb(c.faint)); }
            return;
        }
        stroke_arc(w, mid, 6.0, 0.0, TAU, 2.0, rgb(c.ring));
        if kind == RingKind::Arc && pct > 0.0 { stroke_arc(w, mid, 6.0, -PI / 2.0, -PI / 2.0 + TAU * (pct / 100.0) as f32, 2.0, rgb(stroke)); }
    }).size(px(14.)).flex_none()
}

fn stroke_arc(w: &mut Window, mid: Point<Pixels>, r: f32, from: f32, to: f32, width: f32, color: Rgba) {
    let n = (((to - from) / TAU * 48.0).ceil() as usize).max(2);
    let at = |i: usize| { let t = from + (to - from) * i as f32 / n as f32; mid + point(px(r * t.cos()), px(r * t.sin())) };
    let mut p = PathBuilder::stroke(px(width));
    p.move_to(at(0));
    for i in 1..=n { p.line_to(at(i)); }
    if let Ok(p) = p.build() { w.paint_path(p, color); }
}

fn dot(w: &mut Window, mid: Point<Pixels>, d: f32, color: Rgba, alpha: f32) {
    let b = Bounds { origin: mid - point(px(d / 2.), px(d / 2.)), size: size(px(d), px(d)) };
    w.paint_quad(fill(b, Rgba { a: alpha, ..color }).corner_radii(px(d / 2.)));
}

/// 状态前的小图：三个点起伏、一个点扩散、打勾
fn paint_mark(w: &mut Window, o: Point<Pixels>, s: Status, now: Ms, since: Ms, still: bool, color: u32) {
    let color = rgb(color);
    let at = |x: f32, y: f32| o + point(px(x), px(y));
    match s {
        Status::Running => for i in 0..3 {
            let t = ((now - i * 150).rem_euclid(1200)) as f32 / 1200.0;
            let up = if still { 0.0 } else { (1.0 - (t - 0.3).abs() / 0.3).max(0.0) };
            dot(w, at(2.0 + 6.0 * i as f32, 8.0 - 3.5 * up), 4.0, color, if still { 1.0 } else { 0.45 + 0.55 * up });
        },
        Status::Waiting => {
            let t = now.rem_euclid(1600) as f32 / 1600.0;
            if !still { dot(w, at(8.0, 8.0), 6.0 * (1.0 + 1.6 * t), color, 0.6 * (1.0 - t)); }
            dot(w, at(8.0, 8.0), 6.0, color, 1.0);
        }
        Status::Done => {
            let ease = |t: f32| 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(2);
            let (a, b) = (ease(since as f32 / 500.0), ease((since - 400) as f32 / 350.0));
            if a > 0.0 { stroke_arc(w, at(8.0, 8.0), 6.2, 0.0, TAU * a, 1.5, color); }
            // 勾由两段折线组成，按长度逐渐画出来
            let p = [(5.0f32, 8.3f32), (7.2, 10.5), (11.2, 5.9)];
            let len = |i: usize| ((p[i + 1].0 - p[i].0).powi(2) + (p[i + 1].1 - p[i].1).powi(2)).sqrt();
            let mut left = b * (len(0) + len(1));
            if left <= 0.0 { return; }
            let mut path = PathBuilder::stroke(px(1.5));
            path.move_to(at(p[0].0, p[0].1));
            for i in 0..2 {
                let k = (left / len(i)).clamp(0.0, 1.0);
                if k > 0.0 { path.line_to(at(p[i].0 + (p[i + 1].0 - p[i].0) * k, p[i].1 + (p[i + 1].1 - p[i].1) * k)); }
                left -= len(i);
            }
            if let Ok(path) = path.build() { w.paint_path(path, color); }
        }
    }
}
