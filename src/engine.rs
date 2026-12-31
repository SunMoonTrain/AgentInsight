//! 单线程处理所有输入：hooks 事件、会话记录的新内容、登记文件、右键操作。
use crate::env::{self, claude_dir, data_dir, Config, Limits, PlanUsage, Quota, Reg, Registry};
use crate::model::*;
use crate::sound::Chime;
use crate::text;
use crate::transcript::{task_from_response, Cut2, Fact, Tail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime};

pub enum Msg {
    Hook(String, Value),
    Handled(String),
    ForceDone(String),
    Quit(Sender<()>),
}

/// 停下后过这么久还没接着干，才响
const SETTLED: Ms = 1_000;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved { sessions: Sessions, defaults: HashMap<String, u64> }

/// 界面要显示的全部内容。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View { pub rows: Vec<Row>, pub error: Option<String>, pub quota: Option<Quota> }

pub struct Engine {
    sessions: Sessions,
    tails: HashMap<String, Tail>,
    registry: Registry,
    missing: HashMap<String, Ms>,
    limits: Limits,
    resident: Resident,
    error: Option<String>,
    last_view: Option<View>,
    saved_at: Ms,
    dirty: bool,
    pid_checked: Ms,
    plan: PlanUsage,
    /// 已经翻过会话记录找标题的父对话，找不到也不反复翻
    looked: HashSet<String>,
    /// 正在干活的会话，等它们停下时响
    working: HashSet<String>,
    /// 刚从干活变成等我处理、还没响的
    asking: HashSet<String>,
}

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str { v.get(k).and_then(Value::as_str).unwrap_or("") }

fn parse_tasks(v: &Value) -> Option<BTreeMap<String, Task>> {
    let a = v.get("background_tasks")?.as_array()?;
    Some(a.iter().filter(|t| !matches!(str_of(t, "status"), "completed" | "failed" | "killed" | "stopped")).map(|t| {
        let text = [str_of(t, "description"), str_of(t, "name"), str_of(t, "command")].into_iter().find(|s| !s.is_empty()).unwrap_or("未命名任务");
        (str_of(t, "id").to_string(), Task { kind: str_of(t, "type").into(), text: text::one_line(text), command: str_of(t, "command").into(), started: None })
    }).collect())
}

/// 把整份会话记录按时间重放一遍，得到它最后的样子。
pub fn replay(id: &str, path: &str, now: Ms, r: &Resident, limits: &mut Limits) -> (Session, Tail) {
    let (mut s, mut tail, mut facts) = (Session::new(id, now), Tail::default(), Vec::new());
    s.path = path.into();
    tail.read(path, &mut facts);
    let mut uses: HashMap<String, (String, Value, Ms)> = HashMap::new();
    let mut started: HashMap<String, Ms> = HashMap::new();
    let (mut ts, mut say) = (facts.iter().find_map(|f| f.0).unwrap_or(now), String::new());
    s.last_activity = ts;
    s.settled = ts;
    for (t, f) in facts {
        ts = t.unwrap_or(ts).max(ts);
        if s.tick(ts) { s.finish(ts, r); }
        match f {
            Fact::Cwd(c) => { if s.project.is_empty() { s.project = env::project_name(&c); } continue }
            Fact::Title(x) => { s.custom_title = Some(x); continue }
            Fact::Parent(p) => { s.parent = Some(p); continue }
            Fact::AutoLimit { model, tokens } => { limits.learn(&model, tokens); continue }
            Fact::Say(x) => { say = x; continue }
            Fact::Usage { model, used } => { s.on_usage(ts, &model, used); continue }
            Fact::Compacted => { s.on_compact(ts); continue }
            Fact::TaskEnded(i) => { s.settle(ts); s.on_task_end(ts, &i, r); }
            Fact::Prompt { id, human, text } => {
                if human && s.first_prompt.is_none() { s.first_prompt = text::prompt_title(&text); }
                s.touch(ts);
                s.on_prompt(ts, &id, human);
            }
            Fact::ToolUse { id, name, input } => {
                s.touch(ts);
                s.on_tool_start(ts, None, &id, &name, &input);
                uses.insert(id, (name, input, ts));
            }
            Fact::CallStarted { id } => { s.settle(ts); s.on_call_started(&id, ts); started.insert(id, ts); }
            Fact::ToolResult { id, asked_me, task, ended_task } => {
                s.touch(ts);
                s.on_tool_end(&None, &id, "", None);
                if let Some((name, input, at)) = uses.remove(&id) {
                    // 等我点允许、等我答题的时间不算进总用时
                    if asked_me {
                        let until = if name == "AskUserQuestion" || name == "ExitPlanMode" { ts } else { started.remove(&id).unwrap_or(at) };
                        s.elapsed = (s.elapsed - (until - at).max(0)).max(0);
                    }
                    if let Some((tid, mut t)) = task {
                        t.command = str_of(&input, "command").into();
                        let d = ["description", "name"].iter().map(|k| str_of(&input, k)).find(|d| !d.is_empty());
                        t.text = d.map(text::one_line).unwrap_or(t.text);
                        s.on_task_start(&tid, t);
                    }
                }
                if let Some(e) = ended_task { s.on_task_end(ts, &e, r); }
            }
            Fact::Stopped => { if !s.main_running { continue } s.touch(ts); s.on_stop(ts, Some(&say), None); }
            Fact::Declined => { s.declined_at = ts; continue }
            Fact::Interrupted(c) => { s.touch(ts); s.on_cut_record(ts, c == Cut2::ByUser); }
            Fact::ApiError(e) => { s.touch(ts); s.on_fail(ts, &e); }
        }
        s.finish(ts, r);
    }
    if let Some(p) = &s.last_prompt { s.first_seen = p.at; }
    (s, tail)
}

impl Engine {
    pub fn new(cfg: &Config, error: Option<String>) -> Self {
        Self {
            sessions: HashMap::new(), tails: HashMap::new(), registry: Registry::default(), missing: HashMap::new(), limits: Limits::default(),
            resident: Resident::new(&cfg.resident_kinds, &cfg.resident_commands),
            error, last_view: None, saved_at: 0, dirty: false, pid_checked: 0, plan: PlanUsage::default(), looked: HashSet::new(), working: HashSet::new(), asking: HashSet::new(),
        }
    }

    // ---- 启动 ----
    pub fn restore(&mut self, now: Ms) {
        let saved: Saved = std::fs::read_to_string(data_dir().join("state.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        self.limits.defaults = saved.defaults;
        self.limits.refresh();
        let regs: HashMap<String, Reg> = self.registry.scan().into_iter().filter(|r| env::pid_alive(r.pid)).map(|r| (r.session.clone(), r)).collect();
        for (id, path, mtime) in transcripts() {
            let old = saved.sessions.get(&id);
            let reg = regs.get(&id);
            let recent = now - mtime < KEEP_DONE;
            let active = reg.is_some_and(|r| r.status == "busy" || r.status == "waiting");
            if !recent && !active && old.is_none_or(|o| o.status(&self.resident) == Status::Done) { continue; }
            let (s, tail) = replay(&id, &path, now, &self.resident, &mut self.limits);
            if s.last_prompt.is_none() { continue; }
            if let Some(mut s) = self.reconcile(s, reg, old, now) {
                s.finish(now, &self.resident);
                if s.expired(now, &self.resident) { continue; }
                self.tails.insert(id.clone(), tail);
                self.sessions.insert(id, s);
            }
        }
    }

    /// 用登记文件和上次保存的状态校正重放结果；进程已退出又没干完的返回 None。
    fn reconcile(&self, mut s: Session, reg: Option<&Reg>, old: Option<&Session>, now: Ms) -> Option<Session> {
        let r = &self.resident;
        let last = s.last_activity;
        let same = old.filter(|o| last <= o.last_activity + 2_000);
        // 我已经右键处理过的问题，重启后不要再冒出来
        if same.is_some_and(|o| o.handled_wait > last) { s.open_ask = None; s.handled_wait = now; }
        if let Some(o) = old {
            s.first_seen = o.first_seen;
            s.window = o.window;
            s.parent_title = o.parent_title.clone();
            s.host = o.host.clone();
            // 停下事件给的后台清单比自己从记录里推的可靠
            s.tasks.retain(|k, t| o.tasks.contains_key(k) || t.started.is_some_and(|x| x > o.last_activity));
        }
        let Some(reg) = reg else {
            s.grace_until = None;
            s.exited_at = same.and_then(|o| o.exited_at);
            // 我已经右键处理过的提问不要再冒出来
            if same.is_some_and(|o| o.stop_wait.is_none()) { s.stop_wait = None; }
            // 没见过它退出，只好当作最后一次动静时退出的
            let gone = if same.is_some() { now } else { last };
            if s.stop_wait.is_none() { s.tasks.clear(); }
            if !s.on_exit(gone, r) { return None; }
            s.finish(last, r);
            if let Some(o) = same.filter(|o| o.done_at.is_some()) { s.done_at = o.done_at; s.elapsed = o.elapsed; s.cut = o.cut; }
            return Some(s);
        };
        s.pid = Some(reg.pid);
        s.registry_name = reg.name.clone();
        if reg.host.is_some() { s.host = reg.host.clone(); }
        s.tasks.retain(|_, t| t.started.is_none_or(|x| x >= reg.started));
        if let Some(o) = same {
            s.elapsed = o.elapsed;
            s.settled = o.settled;
            s.clock_on = o.clock_on;
            if o.forced { s.force_done(now); s.done_at = o.done_at; return Some(s); }
            if o.done_at.is_some() { s.done_at = o.done_at; s.cut = o.cut; }
            s.handled_wait = o.handled_wait;
            if o.stop_wait.is_none() && o.handled_wait > last { s.stop_wait = None; }
            if reg.status == "waiting" && o.requests.iter().map(|q| q.at).max().is_some_and(|m| reg.updated <= m + 500) {
                s.requests = o.requests.clone();
                s.tools = o.tools.clone();
                s.wait_from = o.wait_from;
            }
        }
        let stale = last < reg.started;
        match reg.status.as_str() {
            "busy" if !s.main_running => { s.main_running = true; s.stop_wait = None; s.unconfirmed = true; }
            "idle" if s.main_running => { s.settle(last); s.on_stop(last, None, None); }
            "busy" | "idle" => {}
            "waiting" if s.requests.is_empty() => { s.handled_wait = s.handled_wait.min(reg.updated - 1); s.last_activity = s.last_activity.min(reg.updated); s.on_registry(now.max(reg.updated + 1_501), "waiting", reg.updated); }
            "waiting" => {}
            _ if s.main_running && stale => { s.settle(last); s.on_stop(last, None, None); }
            _ if s.main_running => s.unconfirmed = true,
            _ => {}
        }
        // 只靠推出来的后台任务撑着「工作中」，不能算确定
        if !s.main_running && s.has_tasks(r) && same.is_none() { s.unconfirmed = true; }
        s.settle(now);
        Some(s)
    }

    // ---- hooks ----
    pub fn hook(&mut self, ev: &str, b: &Value, now: Ms) {
        let id = str_of(b, "session_id");
        if id.is_empty() { return; }
        if ev == "SessionEnd" {
            self.exited(id, now);
            return;
        }
        let agent = Some(str_of(b, "agent_id").to_string()).filter(|a| !a.is_empty());
        // 压缩时内部用的子 agent，类型是空的
        if ev == "SubagentStop" && str_of(b, "agent_type").is_empty() { return; }
        if !self.sessions.contains_key(id) {
            let (mut s, tail) = replay(id, str_of(b, "transcript_path"), now, &self.resident, &mut self.limits);
            if s.project.is_empty() { s.project = env::project_name(str_of(b, "cwd")); }
            s.first_seen = now;
            s.settled = s.settled.max(if s.main_running { 0 } else { now });
            self.tails.insert(id.into(), tail);
            self.sessions.insert(id.into(), s);
        }
        let r = &self.resident;
        let s = self.sessions.get_mut(id).unwrap();
        let (name, tid, input) = (str_of(b, "tool_name"), str_of(b, "tool_use_id"), &b["tool_input"]);
        if ev == "PostCompact" { s.on_compact(now); return; }
        s.touch(now);
        s.note(now, &format!("{ev}{}{}", if agent.is_some() { "(子)" } else { "" }, if ev == "Interrupt" { format!(":{}/{}", str_of(b, "source"), str_of(b, "reason")) } else { String::new() }));
        if agent.is_none() {
            if let Some(w) = b["context_window"]["context_window_size"].as_u64() { s.window = Some(w); }
            if s.model.is_none() { s.model = Some(str_of(b, "model").to_string()).filter(|m| !m.is_empty()); }
        }
        match ev {
            "UserPromptSubmit" => {
                let p = str_of(b, "prompt");
                let human = !text::human_part(p).is_empty();
                if human && s.first_prompt.is_none() { s.first_prompt = text::prompt_title(p); }
                s.on_prompt(now, str_of(b, "prompt_id"), human);
            }
            "PreToolUse" => s.on_tool_start(now, agent, tid, name, input),
            "PermissionRequest" => s.on_permission(now, agent, name, input),
            "PermissionDenied" | "PostToolUse" | "PostToolUseFailure" => {
                s.on_tool_end(&agent, tid, name, Some(hash_value(input)));
                if let Some((i, t)) = task_from_response(name, input, &b["tool_response"], Some(now)) { s.on_task_start(&i, t); }
                if name == "TaskStop" && ev == "PostToolUse" { s.on_task_end(now, str_of(input, "task_id"), r); }
            }
            "Elicitation" => s.on_permission(now, agent, "Elicitation", b),
            "ElicitationResult" => s.requests.retain(|q| q.name != "Elicitation"),
            "SubagentStop" => s.on_subagent_stop(now, agent.as_deref().unwrap_or(""), parse_tasks(b), r),
            "Stop" => s.on_stop(now, Some(str_of(b, "last_assistant_message")), parse_tasks(b)),
            "StopFailure" => {
                let why = ["last_assistant_message", "error_details", "error"].iter().map(|k| str_of(b, k)).find(|x| !x.is_empty()).unwrap_or("");
                s.on_fail(now, why);
            }
            "Interrupt" => s.on_interrupt(match (str_of(b, "reason"), str_of(b, "source")) {
                ("permission_denied", _) => Cut::Denied,
                (_, "user") => Cut::ByUser,
                _ => Cut::Other,
            }),
            _ => {}
        }
        s.finish(now, r);
    }

    // ---- 会话记录的新内容 ----
    fn follow(&mut self, now: Ms) {
        for (id, tail) in self.tails.iter_mut() {
            let Some(s) = self.sessions.get_mut(id) else { continue };
            let mut facts = Vec::new();
            tail.read(&s.path, &mut facts);
            for (t, f) in facts {
                let at = t.unwrap_or(now);
                s.settle(now);
                match f {
                    Fact::Cwd(c) => if s.project.is_empty() { s.project = env::project_name(&c) },
                    Fact::Title(x) => s.custom_title = Some(x),
                    Fact::Parent(p) => s.parent = Some(p),
                    Fact::AutoLimit { model, tokens } => self.limits.learn(&model, tokens),
                    Fact::Usage { model, used } => s.on_usage(at, &model, used),
                    // hooks 已经先报过；这里带的是准确时间
                    Fact::Compacted => if s.compacted_at.is_none_or(|c| (c - at).abs() > 5_000 && at > c) { s.on_compact(at) },
                    Fact::TaskEnded(i) => { s.last_activity = now; s.on_task_end(now, &i, &self.resident) }
                    Fact::Prompt { id, human, .. } => s.fix_origin(&id, human),
                    Fact::Declined => s.declined_at = at,
                    Fact::Interrupted(c) => if s.on_cut_record(at, c == Cut2::ByUser) { s.last_activity = now; s.unconfirmed = false; s.note(now, "记录:打断") },
                    Fact::CallStarted { id } => { s.last_activity = now; s.on_call_started(&id, at) }
                    Fact::ToolResult { id, .. } => s.on_tool_end(&None, &id, "", None),
                    _ => {}
                }
                s.finish(now, &self.resident);
            }
        }
    }

    fn poll(&mut self, now: Ms) {
        self.limits.refresh();
        self.follow(now);
        let regs = self.registry.scan();
        for g in &regs {
            let Some(s) = self.sessions.get_mut(&g.session) else { continue };
            s.pid = Some(g.pid);
            if g.name.is_some() { s.registry_name = g.name.clone(); }
            if g.host.is_some() { s.host = g.host.clone(); }
            if s.on_registry(now, &g.status, g.updated) { s.finish(now, &self.resident); }
        }
        if now - self.pid_checked > 2_000 {
            self.pid_checked = now;
            let live: Vec<&str> = regs.iter().filter(|g| env::pid_alive(g.pid)).map(|g| g.session.as_str()).collect();
            self.missing.retain(|k, _| !live.contains(&k.as_str()));
            let mut gone = Vec::new();
            for (id, s) in &self.sessions {
                // 见过它的进程，现在连续 4 秒找不到，才算退出
                if s.pid.is_some() && !live.contains(&id.as_str()) && now - *self.missing.entry(id.clone()).or_insert(now) > 4_000 {
                    gone.push(id.clone());
                }
            }
            for id in gone {
                self.exited(&id, now);
            }
        }
        for s in self.sessions.values_mut() { if s.tick(now) { s.finish(now, &self.resident); } }
        let old: Vec<String> = self.sessions.iter().filter(|(_, s)| s.expired(now, &self.resident)).map(|x| x.0.clone()).collect();
        self.link(&regs);
        for id in old { self.remove(&id); }
    }

    /// 给子对话填父对话的标题。父对话改名就跟着改；从列表消失后沿用最后一次的；从没见过就翻一次它的会话记录。
    fn link(&mut self, regs: &[Reg]) {
        let kids: Vec<(String, String, bool)> = self.sessions.values().filter_map(|s| Some((s.id.clone(), s.parent.clone()?, s.parent_title.is_some()))).collect();
        for (id, dad, known) in kids {
            let mut t = self.sessions.get(&dad).and_then(Session::named)
                .or_else(|| regs.iter().find(|g| g.session == dad).and_then(|g| g.name.clone()));
            if t.is_none() && !known && self.looked.insert(dad.clone()) { t = title_on_disk(&dad); }
            if t.is_some() { self.sessions.get_mut(&id).unwrap().parent_title = t; }
        }
    }

    fn exited(&mut self, id: &str, now: Ms) {
        let Some(s) = self.sessions.get_mut(id) else { return };
        if s.on_exit(now, &self.resident) { s.finish(now, &self.resident); } else { self.remove(id); }
    }

    fn remove(&mut self, id: &str) {
        self.sessions.remove(id);
        self.tails.remove(id);
        self.missing.remove(id);
        self.dirty = true;
    }

    // ---- 输出 ----
    pub fn rows(&self, now: Ms) -> Vec<Row> {
        let mut rows: Vec<Row> = self.sessions.values()
            .map(|s| s.row(now, &self.resident, self.limits.get(s.model.as_deref(), s.window), self.limits.auto_off)).collect();
        sort_rows(&mut rows);
        rows
    }

    /// 这一刻该响哪种提示音。只认「工作中」自己变成「已完成」或「等待处理」：
    /// 被打断的、我右键标记的、启动时就已经那样的都不响。
    /// 新状态稳住 1 秒才算，免得刚停下又接着干、刚请求就自动放行时白响。
    /// 同时有几个只响一次，等我处理的优先。
    fn chime(&mut self, now: Ms) -> Option<Chime> {
        let mut ring = None;
        self.working.retain(|id| self.sessions.contains_key(id));
        self.asking.retain(|id| self.sessions.contains_key(id));
        let held = |since: Option<Ms>| since.is_some_and(|x| now - x >= SETTLED);
        for (id, s) in &self.sessions {
            match s.status(&self.resident) {
                Status::Running => { self.asking.remove(id); if !self.working.contains(id) { self.working.insert(id.clone()); } }
                Status::Waiting => {
                    if self.working.remove(id) { self.asking.insert(id.clone()); }
                    if held(s.wait_from) && self.asking.remove(id) { ring = Some(Chime::Ask); }
                }
                Status::Done => {
                    self.asking.remove(id);
                    if s.forced || s.cut.is_some() { self.working.remove(id); }
                    if held(s.done_at) && self.working.remove(id) { ring = ring.or(Some(Chime::Done)); }
                }
            }
        }
        ring
    }

    fn save(&mut self, now: Ms) {
        self.saved_at = now;
        self.dirty = false;
        let v = serde_json::json!({ "sessions": &self.sessions, "defaults": &self.limits.defaults });
        let _ = env::write_atomic(&data_dir().join("state.json"), &v.to_string());
    }

    pub fn run(mut self, rx: Receiver<Msg>, show: impl Fn(View), ring: impl Fn(Chime)) {
        self.restore(env::now());
        let mut polled = 0;
        loop {
            let msg = rx.recv_timeout(Duration::from_millis(200));
            let now = env::now();
            match msg {
                Ok(Msg::Hook(ev, b)) => self.hook(&ev, &b, now),
                Ok(Msg::Handled(id)) => if let Some(s) = self.sessions.get_mut(&id) { s.mark_handled(now); s.finish(now, &self.resident); },
                Ok(Msg::ForceDone(id)) => if let Some(s) = self.sessions.get_mut(&id) { s.force_done(now); s.finish(now, &self.resident); },
                Ok(Msg::Quit(done)) => { self.save(now); let _ = done.send(()); return; }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if now - polled >= 200 { self.poll(now); polled = now; }
            if let Some(c) = self.chime(now) { ring(c); }
            let quota = self.plan.get(now);
            let view = View { rows: self.rows(now), error: self.error.clone(), quota };
            if self.last_view.as_ref() != Some(&view) { self.dirty = true; self.last_view = Some(view.clone()); show(view); }
            if self.dirty && now - self.saved_at > 2_000 { self.save(now); }
        }
    }
}

fn title_on_disk(id: &str) -> Option<String> {
    let path = transcripts().into_iter().find(|t| t.0 == id)?.1;
    let (mut facts, mut s) = (Vec::new(), Session::default());
    Tail::default().read(&path, &mut facts);
    for (_, f) in facts {
        match f {
            Fact::Title(x) => s.custom_title = Some(x),
            Fact::Prompt { human: true, text, .. } if s.first_prompt.is_none() => s.first_prompt = text::prompt_title(&text),
            _ => {}
        }
    }
    s.named()
}

/// (会话编号, 路径, 修改时间)。只看项目目录第一层，子 agent 的记录在更里面。
fn transcripts() -> Vec<(String, String, Ms)> {
    let ms = |t: SystemTime| t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as Ms);
    let ls = |p: PathBuf| std::fs::read_dir(p).into_iter().flatten().flatten();
    ls(claude_dir().join("projects")).flat_map(|d| ls(d.path())).filter_map(|f| {
        let p = f.path();
        if p.extension()?.to_str()? != "jsonl" { return None; }
        Some((p.file_stem()?.to_str()?.into(), p.to_str()?.into(), ms(f.metadata().ok()?.modified().ok()?)))
    }).collect()
}

#[cfg(test)]
mod real {
    //! 用本机真实数据回放，默认不跑：cargo test real -- --ignored --nocapture
    use super::*;
    fn engine() -> Engine { Engine::new(&Config::default(), None) }

    #[test]
    #[ignore]
    fn recorded_events() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/probe/.local/");
        let read = |f: &str| -> Vec<Value> { std::fs::read_to_string(format!("{dir}{f}")).unwrap().lines().filter_map(|l| serde_json::from_str(l).ok()).collect() };
        let mut all: Vec<(Ms, bool, Value)> = read("events.jsonl").into_iter().map(|v| (v["at"].as_i64().unwrap(), true, v["body"].clone())).collect();
        all.extend(read("status.jsonl").into_iter().map(|v| (v["at"].as_i64().unwrap(), false, v)));
        all.sort_by_key(|x| x.0);
        let mut e = engine();
        let mut last = HashMap::new();
        for (at, is_hook, mut b) in all {
            // 5 秒缓冲在两条事件之间到期
            for s in e.sessions.values_mut() { if let Some(g) = s.grace_until { if at >= g { s.tick(g); s.finish(g, &e.resident); println!("   {} 缓冲结束 -> {:?}", &s.id[..4], s.status(&e.resident)); } } }
            let id = b["session_id"].as_str().or(b["sessionId"].as_str()).unwrap_or("").to_string();
            let what = if is_hook {
                let ev = b["hook_event_name"].as_str().unwrap_or("").to_string();
                if !hooks_has(&ev) { continue; }
                b["transcript_path"] = Value::Null;
                e.hook(&ev, &b, at);
                ev
            } else if let Some(s) = e.sessions.get_mut(&id) {
                if s.on_registry(at, b["status"].as_str().unwrap_or(""), b["statusUpdatedAt"].as_i64().unwrap_or(0)) { s.finish(at, &e.resident); }
                format!("登记={}", b["status"])
            } else { continue };
            let Some(s) = e.sessions.get(&id) else { continue };
            let r = s.row(at, &e.resident, None, false);
            let show = format!("{:?} | {} | 用时 {:.1}s", r.status, r.line, r.elapsed as f64 / 1000.0);
            let key = format!("{:?}{}", r.status, r.line);
            if last.insert(id.clone(), key.clone()) != Some(key) {
                println!("{} {} {what:<18} {show}", chrono::DateTime::from_timestamp_millis(at + 8 * 3_600_000).unwrap().format("%H:%M:%S%.3f"), &id[..4]);
            }
        }
    }
    fn hooks_has(ev: &str) -> bool { crate::hooks::EVENTS.contains(&ev) }

    #[test]
    #[ignore]
    fn startup_scan() {
        let t = std::time::Instant::now();
        let mut e = engine();
        e.restore(env::now());
        println!("启动扫描 {:?}", t.elapsed());
        e.poll(env::now());
        for r in e.rows(env::now()) { println!("{r:?}"); }
    }

    #[test]
    #[ignore]
    fn replay_everything() {
        let (e, mut n) = (engine(), 0);
        let mut lim = Limits::default();
        for (id, path, m) in transcripts() {
            let t = std::time::Instant::now();
            let (s, _) = replay(&id, &path, m, &e.resident, &mut lim);
            n += 1;
            println!("{:>5}ms {:?} {:>7}s 用量{:?} [{}] {} | {}", t.elapsed().as_millis(), s.status(&e.resident), s.elapsed / 1000, s.used, s.project, s.title(), s.row(m, &e.resident, None, false).line);
        }
        println!("{n} 份，默认上限 {:?}", lim.defaults);
    }
}

#[cfg(test)]
mod live {
    //! 走完整流程：hooks 事件和会话记录的新内容交替到达，和真实情况一样。
    use super::*;
    use serde_json::json;
    use std::io::Write;

    /// 打断事件没送到，只有会话记录
    #[test]
    fn records_alone_are_enough() {
        for (row, want) in [("declined", "权限被拒绝，已停止"), ("cancel", "已手动中断"), ("outside", "已中断")] {
            let p = std::env::temp_dir().join(format!("ci-rec-{row}-{}.jsonl", std::process::id()));
            std::fs::write(&p, "").unwrap();
            let mut e = Engine::new(&Config::default(), None);
            let t0 = env::now();
            e.hook("UserPromptSubmit", &json!({"session_id": "s", "transcript_path": p.to_str().unwrap(), "cwd": "C:/x", "prompt": "继续", "prompt_id": "p"}), t0);
            let iso = |ms: Ms| chrono::DateTime::from_timestamp_millis(ms).unwrap().to_rfc3339();
            let mut rec = json!({"type":"user","timestamp":iso(t0 + 5001),"message":{"content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}});
            if row == "cancel" { rec["interruptedByCancel"] = json!(true); }
            let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
            if row == "declined" { writeln!(f, "{}", json!({"type":"declined-call","call":{"at":iso(t0 + 5000)}})).unwrap(); }
            writeln!(f, "{rec}").unwrap();
            e.follow(t0 + 5200);
            assert_eq!((e.rows(t0 + 5200)[0].status, e.rows(t0 + 5200)[0].line.as_str()), (Status::Done, want));
            // 又开始一轮后，迟到的旧记录不能把它打断
            e.hook("UserPromptSubmit", &json!({"session_id": "s", "prompt": "好", "prompt_id": "q"}), t0 + 6000);
            writeln!(f, "{rec}").unwrap();
            e.follow(t0 + 6200);
            assert_eq!(e.rows(t0 + 6200)[0].status, Status::Running);
            let _ = std::fs::remove_file(p);
        }
    }

    /// 验收：一个父对话派出两个子对话，三行各写各的，后两行带父对话标题；父对话消失后标题还在
    #[test]
    fn children_show_their_own_line_and_parent() {
        let dir = std::env::temp_dir().join(format!("ci-kids-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut e = Engine::new(&Config::default(), None);
        let t0 = env::now();
        let ev = |e: &mut Engine, id: &str, n: &str, mut b: Value, at: Ms| {
            b["session_id"] = json!(id); b["cwd"] = json!("C:/x"); b["transcript_path"] = json!(dir.join(format!("{id}.jsonl")).to_str().unwrap());
            e.hook(n, &b, at);
        };
        let title = |t: &str| json!({"type":"custom-title","customTitle":t}).to_string();
        let from = |id: &str| json!({"type":"derived-from","v":1,"sessionId":id,"sessions":[{"type":"claude_code_session","id":"dad","via":"launch","started":id}]}).to_string();
        std::fs::write(dir.join("dad.jsonl"), title("父标题") + "\n").unwrap();
        std::fs::write(dir.join("k1.jsonl"), from("k1") + "\n").unwrap();
        // k2 的记录比第一个事件晚写出来
        for id in ["dad", "k1", "k2"] { ev(&mut e, id, "UserPromptSubmit", json!({"prompt": "做事", "prompt_id": "p"}), t0); }
        std::fs::write(dir.join("k2.jsonl"), from("k2") + "\n").unwrap();
        ev(&mut e, "dad", "Stop", json!({"last_assistant_message": "派出去两个。", "background_tasks": []}), t0 + 10);
        ev(&mut e, "k1", "PreToolUse", json!({"tool_name": "Edit", "tool_use_id": "a", "tool_input": {"file_path": "a.ts"}}), t0 + 10);
        ev(&mut e, "k2", "PermissionRequest", json!({"tool_name": "Bash", "tool_input": {"command": "x", "description": "跑测试"}}), t0 + 10);
        let see = |e: &Engine, id: &str| { let r = e.rows(t0 + 100).into_iter().find(|r| r.id == id).unwrap(); (r.line, r.parent) };
        e.follow(t0 + 50);
        e.link(&[]);
        let dad = Some("父标题".to_string());
        assert_eq!(see(&e, "dad"), ("派出去两个。".into(), None));
        assert_eq!(see(&e, "k1"), ("正在修改 a.ts".into(), dad.clone()));
        assert_eq!(see(&e, "k2"), ("请求运行：跑测试".into(), dad.clone()));
        ev(&mut e, "k1", "Stop", json!({"last_assistant_message": "## 结论\n一号做完了。还有。", "background_tasks": []}), t0 + 60);
        assert_eq!(see(&e, "k1"), ("一号做完了。".into(), dad.clone()));
        // 改名跟着改；移除后留着最后一次的标题，存盘再读也在
        std::fs::write(dir.join("dad.jsonl"), format!("{}\n{}\n", title("父标题"), title("新名字"))).unwrap();
        e.follow(t0 + 70);
        e.link(&[]);
        e.remove("dad");
        e.link(&[]);
        assert_eq!(see(&e, "k1").1.as_deref(), Some("新名字"));
        let back: Session = serde_json::from_str(&serde_json::to_string(&e.sessions["k1"]).unwrap()).unwrap();
        assert_eq!((back.parent.as_deref(), back.parent_title.as_deref()), (Some("dad"), Some("新名字")));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 干完响一次；接着干、打断、右键标记都不响
    #[test]
    fn rings_once_when_work_is_done() {
        let mut e = Engine::new(&Config::default(), None);
        let t = env::now();
        let ev = |e: &mut Engine, id: &str, n: &str, mut b: Value, at: Ms| { b["session_id"] = json!(id); b["cwd"] = json!("C:/x"); e.hook(n, &b, at); e.chime(at) };
        let go = |e: &mut Engine, id: &str, at: Ms| ev(e, id, "UserPromptSubmit", json!({"prompt": "做事", "prompt_id": format!("p{at}")}), at);
        let stop = |e: &mut Engine, id: &str, at: Ms| ev(e, id, "Stop", json!({"last_assistant_message": "好了。", "background_tasks": []}), at);
        // 两个几乎同时完成，只响一次，之后不再响
        assert_eq!((go(&mut e, "a", t), go(&mut e, "b", t)), (None, None));
        assert_eq!((stop(&mut e, "a", t + 100), stop(&mut e, "b", t + 100)), (None, None));
        assert_eq!(e.chime(t + 1_000), None);
        assert_eq!(e.chime(t + 1_100), Some(Chime::Done));
        assert_eq!(e.chime(t + 1_300), None);
        // 停下不到 1 秒又接着干：等真正停下才响
        go(&mut e, "a", t + 2_000);
        stop(&mut e, "a", t + 2_100);
        go(&mut e, "a", t + 2_600);
        assert_eq!(e.chime(t + 3_500), None);
        stop(&mut e, "a", t + 4_000);
        assert_eq!(e.chime(t + 5_000), Some(Chime::Done));
        // 打断
        go(&mut e, "a", t + 6_000);
        ev(&mut e, "a", "Interrupt", json!({"source": "user"}), t + 6_100);
        assert_eq!(e.chime(t + 8_000), None);
        // 右键标记为已完成
        go(&mut e, "a", t + 9_000);
        let mark = |e: &mut Engine, at: Ms, f: fn(&mut Session, Ms)| { let s = e.sessions.get_mut("a").unwrap(); f(s, at); s.finish(at, &e.resident); };
        mark(&mut e, t + 9_100, Session::force_done);
        assert_eq!(e.chime(t + 11_000), None);
        // 主 agent 停了但后台任务还在跑：不响；任务结束、缓冲过完才响
        go(&mut e, "a", t + 12_000);
        ev(&mut e, "a", "Stop", json!({"last_assistant_message": "等。", "background_tasks": [{"id": "x", "type": "shell", "command": "cargo build"}]}), t + 12_100);
        assert_eq!(e.chime(t + 14_000), None);
        mark(&mut e, t + 15_000, |s, at| s.on_task_end(at, "x", &Resident::new(&[], &[])));
        assert_eq!(e.chime(t + 19_000), None);
        mark(&mut e, t + 20_000, |s, at| { s.tick(at); });
        assert_eq!(e.chime(t + 21_000), Some(Chime::Done));
    }

    /// 等我处理响另一种，一次等待只响一次；很快放行的、我马上右键处理的不响
    #[test]
    fn rings_differently_when_waiting_for_me() {
        let mut e = Engine::new(&Config::default(), None);
        let t = env::now();
        let ev = |e: &mut Engine, id: &str, n: &str, mut b: Value, at: Ms| { b["session_id"] = json!(id); b["cwd"] = json!("C:/x"); e.hook(n, &b, at); e.chime(at) };
        let go = |e: &mut Engine, id: &str, at: Ms| ev(e, id, "UserPromptSubmit", json!({"prompt": "做事", "prompt_id": format!("p{at}")}), at);
        let ask = |e: &mut Engine, cmd: &str, at: Ms| ev(e, "a", "PermissionRequest", json!({"tool_name": "Bash", "tool_input": {"command": cmd}}), at);
        let ran = |e: &mut Engine, cmd: &str, at: Ms| ev(e, "a", "PostToolUse", json!({"tool_name": "Bash", "tool_use_id": cmd, "tool_input": {"command": cmd}}), at);
        // 请求权限；等着的时候又来一个请求，不再响
        go(&mut e, "a", t);
        assert_eq!(ask(&mut e, "x", t + 100), None);
        assert_eq!(e.chime(t + 1_000), None);
        assert_eq!(e.chime(t + 1_100), Some(Chime::Ask));
        ask(&mut e, "y", t + 1_500);
        assert_eq!(e.chime(t + 4_000), None);
        // 批准后接着干，再次请求又响
        ran(&mut e, "x", t + 5_000);
        ran(&mut e, "y", t + 5_000);
        assert_eq!(e.sessions["a"].status(&e.resident), Status::Running);
        ask(&mut e, "z", t + 6_000);
        assert_eq!(e.chime(t + 7_000), Some(Chime::Ask));
        // 不到 1 秒就放行
        ran(&mut e, "z", t + 8_000);
        ask(&mut e, "w", t + 9_000);
        ran(&mut e, "w", t + 9_500);
        assert_eq!(e.chime(t + 12_000), None);
        // 出错停下也是等我处理；同一刻别的会话完成，只响等我的
        go(&mut e, "b", t + 12_500);
        ev(&mut e, "a", "StopFailure", json!({"error": "额度用完"}), t + 13_000);
        ev(&mut e, "b", "Stop", json!({"last_assistant_message": "好了。", "background_tasks": []}), t + 13_000);
        assert_eq!(e.chime(t + 14_000), Some(Chime::Ask));
        assert_eq!(e.chime(t + 14_200), None);
        // 刚停下我就右键「标记为已处理」：变成已完成，哪种都不响
        go(&mut e, "a", t + 15_000);
        ev(&mut e, "a", "StopFailure", json!({"error": "额度用完"}), t + 16_000);
        let s = e.sessions.get_mut("a").unwrap();
        s.mark_handled(t + 16_300);
        s.finish(t + 16_300, &e.resident);
        assert_eq!(e.sessions["a"].status(&e.resident), Status::Done);
        assert_eq!(e.chime(t + 16_400), None);
        assert_eq!(e.chime(t + 18_000), None);
    }

    /// 第一次见到时就已经完成、或已经在等我的会话不响
    #[test]
    fn silent_for_sessions_already_stopped() {
        let mut e = Engine::new(&Config::default(), None);
        let mut s = Session::new("a", 0);
        s.done_at = Some(0);
        e.sessions.insert("a".into(), s);
        let mut s = Session::new("b", 0);
        s.on_fail(0, "出错");
        s.finish(0, &e.resident);
        e.sessions.insert("b".into(), s);
        assert_eq!(e.chime(60_000), None);
    }

    #[test]
    fn deny_then_transcript_catches_up() {
        let p = std::env::temp_dir().join(format!("ci-live-{}.jsonl", std::process::id()));
        std::fs::write(&p, "").unwrap();
        let path = p.to_str().unwrap().to_string();
        let mut e = Engine::new(&Config::default(), None);
        let ev = |e: &mut Engine, n: &str, mut b: Value, at: Ms| { b["session_id"] = json!("s"); b["transcript_path"] = json!(path); b["cwd"] = json!("C:/x"); e.hook(n, &b, at); };
        let t0 = env::now();
        ev(&mut e, "UserPromptSubmit", json!({"prompt": "继续", "prompt_id": "p"}), t0);
        let tool = json!({"tool_name": "Bash", "tool_use_id": "t", "tool_input": {"command": "touch a", "description": "请拒绝"}});
        ev(&mut e, "PreToolUse", tool.clone(), t0 + 1000);
        ev(&mut e, "PermissionRequest", json!({"tool_name": "Bash", "tool_input": tool["tool_input"]}), t0 + 1010);
        ev(&mut e, "Interrupt", json!({"source": "user", "reason": "permission_denied"}), t0 + 5000);
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        writeln!(f, "{}", json!({"type":"user","timestamp":"2026-12-29T06:38:27.687Z","message":{"content":[{"type":"tool_result","tool_use_id":"t","is_error":true,"content":"rejected"}]}})).unwrap();
        writeln!(f, "{}", json!({"type":"user","timestamp":"2026-12-29T06:38:27.688Z","message":{"content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}})).unwrap();
        e.follow(t0 + 5200);
        let r = &e.rows(t0 + 5200)[0];
        assert_eq!((r.status, r.line.as_str()), (Status::Done, "权限被拒绝，已停止"));
        let _ = std::fs::remove_file(p);
    }
}
