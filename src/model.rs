//! 会话状态机。所有时间都是毫秒时间戳，由外面传进来，方便测试。
use crate::text;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};

pub type Ms = i64;
pub const GRACE: Ms = 5_000;
pub const STEP_MIN: Ms = 10_000;
pub const QUIET: Ms = 30 * 60_000;
pub const KEEP_DONE: Ms = 2 * 3_600_000;
pub const DROP_SILENT: Ms = 12 * 3_600_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status { Waiting, Running, Done }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub agent: Option<String>,
    pub hash: u64,
    /// None 是记账工具，不显示
    pub text: Option<String>,
    pub request: String,
    pub started: Ms,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub agent: Option<String>,
    pub name: String,
    pub hash: u64,
    pub tool_id: Option<String>,
    pub at: Ms,
    pub text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Task {
    pub kind: String,
    pub text: String,
    pub command: String,
    /// 不知道什么时候开始的就是 None，界面不写用时
    pub started: Option<Ms>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cut { ByUser, Denied, Other }

/// 最近一次开始的底账，用来在会话记录给出真实来源后改正。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LastPrompt { pub id: String, pub human: bool, pub fresh: bool, pub base: Ms, pub at: Ms }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub id: String,
    pub path: String,
    pub project: String,
    pub custom_title: Option<String>,
    pub registry_name: Option<String>,
    pub first_prompt: Option<String>,
    /// 派出它的父对话。标题要存下来，父对话从列表消失后还得显示
    pub parent: Option<String>,
    pub parent_title: Option<String>,
    /// 桌面应用里的会话编号，点一下打开用。会话退出后还要能打开，所以存下来
    pub host: Option<String>,
    pub first_seen: Ms,
    pub last_activity: Ms,
    pub main_running: bool,
    pub unconfirmed: bool,
    pub forced: bool,
    pub cut: Option<Cut>,
    pub declined_at: Ms,
    /// 最近的事件名和时间，只用来排查问题，不含内容
    pub trace: Vec<(Ms, String)>,
    pub final_text: String,
    pub tools: Vec<Tool>,
    pub tasks: BTreeMap<String, Task>,
    pub requests: Vec<Request>,
    pub stop_wait: Option<(String, Ms)>,
    pub pending_ask: Option<String>,
    /// 收尾时带的、没标「必须回答」的问题：停下后仍算已完成，但第二行显示它
    pub pending_open: Option<String>,
    pub open_ask: Option<String>,
    pub grace_until: Option<Ms>,
    pub last_prompt: Option<LastPrompt>,
    pub elapsed: Ms,
    pub settled: Ms,
    pub clock_on: bool,
    pub done_at: Option<Ms>,
    /// 从什么时候起一直在等我（中途换了请求也不变）
    pub wait_from: Option<Ms>,
    pub model: Option<String>,
    pub window: Option<u64>,
    pub used: Option<u64>,
    pub compacted_at: Option<Ms>,
    pub just_compacted: bool,
    pub pid: Option<u32>,
    /// 进程什么时候退出的；停下等我回答的会话从这时起再留 2 小时
    pub exited_at: Option<Ms>,
    /// 已经处理过的登记状态时间，避免同一次等待被重复加回来
    pub handled_wait: Ms,
}

pub fn hash_value(v: &Value) -> u64 {
    fn go(v: &Value, h: &mut impl Hasher) {
        match v {
            Value::Object(m) => {
                let mut ks: Vec<_> = m.keys().collect();
                ks.sort();
                for k in ks { k.hash(h); go(&m[k], h); }
                1u8.hash(h);
            }
            Value::Array(a) => { a.iter().for_each(|x| go(x, h)); 2u8.hash(h); }
            _ => v.to_string().hash(h),
        }
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    go(v, &mut h);
    h.finish()
}

/// 后台任务里哪些算「会自己结束」。来自可修改的配置。
pub struct Resident { pub kinds: Vec<String>, pub commands: Vec<regex::Regex> }

impl Resident {
    pub fn new(kinds: &[String], commands: &[String]) -> Self {
        Self {
            kinds: kinds.iter().map(|s| s.to_lowercase()).collect(),
            commands: commands.iter().filter_map(|s| regex::Regex::new(&format!("(?i){s}")).ok()).collect(),
        }
    }
    pub fn counts(&self, t: &Task) -> bool {
        !self.kinds.contains(&t.kind.to_lowercase()) && !self.commands.iter().any(|r| r.is_match(&t.command))
    }
}

impl Session {
    pub fn new(id: &str, now: Ms) -> Self {
        Self { id: id.into(), first_seen: now, last_activity: now, settled: now, ..Default::default() }
    }

    // ---- 计时 ----
    pub fn settle(&mut self, now: Ms) {
        if self.clock_on { self.elapsed += (now - self.settled).max(0); }
        self.settled = self.settled.max(now);
    }

    /// 每次改动之后调用：重新决定时钟走不走、什么时候算干完。
    pub fn finish(&mut self, now: Ms, r: &Resident) {
        let st = self.status(r);
        self.clock_on = st == Status::Running && self.grace_until.is_none();
        if st == Status::Done { self.done_at.get_or_insert(now); } else { self.done_at = None; }
        if st == Status::Waiting { let at = self.oldest_wait().unwrap_or(now); self.wait_from.get_or_insert(at); } else { self.wait_from = None; }
    }

    fn oldest_wait(&self) -> Option<Ms> {
        self.requests.iter().map(|q| q.at).chain(self.stop_wait.iter().map(|w| w.1)).min()
    }

    pub fn has_tasks(&self, r: &Resident) -> bool {
        self.tasks.values().any(|t| r.counts(t))
    }

    pub fn status(&self, r: &Resident) -> Status {
        if self.forced { return Status::Done; }
        if !self.requests.is_empty() || self.stop_wait.is_some() { return Status::Waiting; }
        if self.main_running || self.grace_until.is_some() || self.has_tasks(r) { return Status::Running; }
        Status::Done
    }

    /// 新事件到了：先结账，再撤掉「标记为已完成」。
    pub fn touch(&mut self, now: Ms) {
        self.settle(now);
        self.last_activity = self.last_activity.max(now);
        self.forced = false;
        self.unconfirmed = false;
        self.exited_at = None;
    }

    /// 会话结束或进程退出。返回 false 表示这一行该移除。
    pub fn on_exit(&mut self, now: Ms, r: &Resident) -> bool {
        if self.status(r) == Status::Done { return true; }
        if self.stop_wait.is_none() || self.main_running { return false; }
        // 进程没了，后台任务和子 agent 的请求也都没了，只剩那个问题
        self.settle(now);
        self.tasks.clear();
        self.tools.clear();
        self.requests.clear();
        self.exited_at.get_or_insert(now);
        true
    }

    // ---- 事件 ----
    pub fn on_prompt(&mut self, now: Ms, id: &str, human: bool) {
        let fresh = !self.main_running;
        if human {
            self.requests.retain(|r| r.agent.is_some());
            self.pending_ask = None;
            self.pending_open = None;
        }
        if fresh || human {
            self.last_prompt = Some(LastPrompt { id: id.into(), human, fresh, base: self.elapsed, at: now });
        }
        if fresh {
            if human { self.elapsed = 0; }
            self.pending_ask = None;
            self.pending_open = None;
            self.tools.retain(|t| t.agent.is_some());
            self.final_text.clear();
        }
        self.resume();
    }

    fn resume(&mut self) {
        self.main_running = true;
        self.stop_wait = None;
        self.open_ask = None;
        self.grace_until = None;
        self.cut = None;
    }

    /// 会话记录给出了这条消息的真实来源，和当初猜的不一样就改正计时。
    pub fn fix_origin(&mut self, id: &str, human: bool) {
        let Some(p) = self.last_prompt.as_mut() else { return };
        if p.id != id || p.human == human { return; }
        p.human = human;
        if p.fresh {
            if human { self.elapsed = (self.elapsed - p.base).max(0) } else { self.elapsed += p.base }
        }
    }

    pub fn on_tool_start(&mut self, now: Ms, agent: Option<String>, id: &str, name: &str, input: &Value) {
        if agent.is_none() {
            if !self.main_running { self.resume(); }
            if text::is_wrap_up(name) {
                let blocked = input.get("blocked").and_then(Value::as_bool).unwrap_or(false);
                let ask = input.get("ask").and_then(Value::as_str).map(text::one_line).filter(|s| !s.is_empty());
                (self.pending_ask, self.pending_open) = if blocked { (ask, None) } else { (None, ask) };
            }
        }
        if self.tools.iter().any(|t| t.id == id) { return; }
        self.tools.push(Tool {
            id: id.into(), name: name.into(), agent, hash: hash_value(input),
            text: text::describe_tool(name, input), request: text::describe_request(name, input), started: now,
        });
    }

    pub fn on_tool_end(&mut self, agent: &Option<String>, id: &str, name: &str, hash: Option<u64>) {
        self.tools.retain(|t| t.id != id);
        let by_id = self.requests.iter().position(|r| r.tool_id.as_deref() == Some(id));
        let by_args = || self.requests.iter().position(|r| {
            r.tool_id.is_none() && r.agent == *agent && r.name == name && Some(r.hash) == hash
        });
        if let Some(i) = by_id.or_else(by_args) { self.requests.remove(i); }
    }

    pub fn on_permission(&mut self, now: Ms, agent: Option<String>, name: &str, input: &Value) {
        let hash = hash_value(input);
        if agent.is_none() && !self.main_running { self.resume(); }
        let taken: Vec<_> = self.requests.iter().filter_map(|r| r.tool_id.clone()).collect();
        let tool_id = self.tools.iter()
            .find(|t| t.agent == agent && t.name == name && t.hash == hash && !taken.contains(&t.id))
            .map(|t| t.id.clone());
        // 没有编号、又和已有请求一模一样，当作重复
        if tool_id.is_none() && self.requests.iter().any(|r| r.agent == agent && r.name == name && r.hash == hash) { return; }
        self.requests.push(Request { agent, name: name.into(), hash, tool_id, at: now, text: text::describe_request(name, input) });
    }

    /// 命令真正开跑：批准了，这一步从现在算起。
    pub fn on_call_started(&mut self, id: &str, at: Ms) {
        self.requests.retain(|r| r.tool_id.as_deref() != Some(id));
        if let Some(t) = self.tools.iter_mut().find(|t| t.id == id) { t.started = t.started.max(at); }
    }

    pub fn clear_requests(&mut self, now: Ms) {
        for r in std::mem::take(&mut self.requests) {
            if let Some(t) = self.tools.iter_mut().find(|t| Some(&t.id) == r.tool_id.as_ref()) { t.started = now; }
        }
    }

    fn halt_main(&mut self) {
        self.main_running = false;
        self.tools.retain(|t| t.agent.is_some());
        self.requests.retain(|r| r.agent.is_some());
        self.grace_until = None;
        self.cut = None;
    }

    /// tasks 为 None 表示事件没带清单，沿用自己记的。
    pub fn on_stop(&mut self, now: Ms, last_msg: Option<&str>, tasks: Option<BTreeMap<String, Task>>) {
        self.halt_main();
        if let Some(m) = last_msg { self.final_text = text::first_sentence(m); }
        if let Some(t) = tasks { self.set_tasks(t); }
        self.drop_orphans();
        self.stop_wait = self.pending_ask.take().map(|q| (q, now));
        self.open_ask = self.pending_open.take();
    }

    pub fn set_tasks(&mut self, mut new: BTreeMap<String, Task>) {
        for (id, t) in new.iter_mut() {
            if let Some(old) = self.tasks.get(id) { t.started = t.started.or(old.started); }
        }
        self.tasks = new;
    }

    /// 子 agent 已经不在跑了，它的请求和工具也不该留着。
    fn drop_orphans(&mut self) {
        // 工作流里的子 agent 不会单独出现在清单里，有工作流在跑就不清
        if self.tasks.values().any(|t| t.kind == "workflow") { return; }
        let ids: Vec<_> = self.tasks.keys().cloned().collect();
        let gone = |a: &Option<String>| a.as_ref().is_some_and(|a| !ids.contains(a));
        self.requests.retain(|r| !gone(&r.agent));
        self.tools.retain(|t| !gone(&t.agent));
    }

    pub fn on_fail(&mut self, now: Ms, reason: &str) {
        self.halt_main();
        self.pending_ask = None;
        self.pending_open = None;
        let r = text::one_line(reason);
        self.stop_wait = Some((if r.is_empty() { "出错，已停止".into() } else { r }, now));
    }

    pub fn on_interrupt(&mut self, cut: Cut) {
        self.halt_main();
        self.pending_ask = None;
        self.pending_open = None;
        self.cut = Some(cut);
    }

    pub fn on_task_start(&mut self, id: &str, t: Task) {
        let e = self.tasks.entry(id.into()).or_insert_with(|| t.clone());
        if e.text.is_empty() { e.text = t.text; }
        if e.command.is_empty() { e.command = t.command; }
        e.started = e.started.or(t.started);
    }

    pub fn on_task_end(&mut self, now: Ms, id: &str, r: &Resident) {
        let had = self.has_tasks(r);
        self.tasks.remove(id);
        self.after_tasks(now, had, r);
    }

    fn after_tasks(&mut self, now: Ms, had: bool, r: &Resident) {
        if had && !self.main_running && !self.has_tasks(r) { self.grace_until = Some(now + GRACE); }
    }

    /// 清单里仍会列着刚结束的这个子 agent，要先去掉。
    pub fn on_subagent_stop(&mut self, now: Ms, agent: &str, tasks: Option<BTreeMap<String, Task>>, r: &Resident) {
        self.requests.retain(|q| q.agent.as_deref() != Some(agent));
        self.tools.retain(|t| t.agent.as_deref() != Some(agent));
        let had = self.has_tasks(r);
        if let Some(mut t) = tasks {
            t.remove(agent);
            self.set_tasks(t);
        } else {
            self.tasks.remove(agent);
        }
        self.after_tasks(now, had, r);
    }

    pub fn on_compact(&mut self, at: Ms) {
        self.just_compacted = true;
        self.used = None;
        self.compacted_at = Some(at);
    }

    pub fn on_usage(&mut self, at: Ms, model: &str, used: u64) {
        if self.compacted_at.is_some_and(|c| at <= c) { return; }
        self.just_compacted = false;
        self.used = Some(used);
        self.model = Some(model.into());
    }

    pub fn note(&mut self, now: Ms, what: &str) {
        self.trace.push((now, what.into()));
        if self.trace.len() > 40 { self.trace.remove(0); }
    }

    /// 会话记录里的打断：hooks 的打断事件没送到时，靠它补上。
    pub fn on_cut_record(&mut self, at: Ms, by_user: bool) -> bool {
        // 之后已经又开始了一轮，这是迟到的旧记录
        if self.last_prompt.as_ref().is_some_and(|p| p.at > at) || (!self.main_running && self.cut.is_some()) { return false; }
        self.on_interrupt(if by_user { Cut::ByUser } else if at - self.declined_at < 2_000 { Cut::Denied } else { Cut::Other });
        true
    }

    // ---- 右键 ----
    pub fn mark_handled(&mut self, now: Ms) {
        self.settle(now);
        self.clear_requests(now);
        self.stop_wait = None;
        self.open_ask = None;
        self.handled_wait = now;
    }

    pub fn force_done(&mut self, now: Ms) {
        self.mark_handled(now);
        self.tasks.clear();
        self.tools.clear();
        self.main_running = false;
        self.unconfirmed = false;
        self.grace_until = None;
        self.forced = true;
    }

    /// Claude 自己的登记状态：waiting / busy / idle。补 hooks 覆盖不到的地方。
    pub fn on_registry(&mut self, now: Ms, status: &str, updated: Ms) -> bool {
        if self.forced { return false; }
        let newest = self.requests.iter().map(|r| r.at).max();
        match status {
            "waiting" => {
                // hooks 没报、登记文件却一直说在等（多半是悬浮窗晚启动）
                if newest.is_none() && self.stop_wait.is_none() && updated > self.handled_wait
                    && now - updated > 1_500 && self.last_activity <= updated + 500
                {
                    let t = self.tools.iter().filter(|t| t.name != "Agent").min_by_key(|t| t.started).cloned();
                    self.settle(updated.max(self.settled));
                    self.requests.push(Request {
                        agent: t.as_ref().and_then(|t| t.agent.clone()),
                        name: t.as_ref().map(|t| t.name.clone()).unwrap_or_default(),
                        hash: t.as_ref().map_or(0, |t| t.hash),
                        text: t.as_ref().map_or("有待处理的请求".into(), |t| t.request.clone()),
                        tool_id: t.map(|t| t.id),
                        at: updated,
                    });
                    self.handled_wait = updated;
                    self.unconfirmed = false;
                    return true;
                }
            }
            "busy" | "idle" => {
                if newest.is_some_and(|at| updated > at) {
                    self.settle(now);
                    self.clear_requests(now);
                    return true;
                }
                if status == "idle" && self.main_running && updated >= self.last_activity && now - updated > 3_000 {
                    self.settle(updated.max(self.settled));
                    self.halt_main();
                    self.unconfirmed = false;
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    pub fn tick(&mut self, now: Ms) -> bool {
        if self.grace_until.is_some_and(|g| now >= g) {
            self.settle(now);
            self.grace_until = None;
            return true;
        }
        false
    }

    pub fn expired(&self, now: Ms, r: &Resident) -> bool {
        match self.status(r) {
            Status::Done => self.done_at.is_some_and(|d| now - d >= KEEP_DONE),
            _ => self.exited_at.is_some_and(|e| now - e >= KEEP_DONE) || now - self.last_activity >= DROP_SILENT,
        }
    }

    // ---- 显示 ----
    pub fn title(&self) -> String { self.named().unwrap_or_else(|| "新会话".into()) }

    pub fn named(&self) -> Option<String> {
        let pick = |o: &Option<String>| o.clone().filter(|s| !s.trim().is_empty());
        pick(&self.custom_title).or_else(|| pick(&self.registry_name)).or_else(|| pick(&self.first_prompt))
    }

    /// (第二行, 这一步开始的时间, 超过多久才写用时)
    fn line(&self, now: Ms, r: &Resident) -> (String, Option<Ms>, Ms) {
        let plain = |s: &str| (s.to_string(), None, 0);
        match self.status(r) {
            Status::Waiting => {
                let mut all: Vec<(Ms, &str)> = self.requests.iter().map(|q| (q.at, q.text.as_str())).collect();
                if let Some((q, at)) = &self.stop_wait { all.push((*at, q)); }
                all.sort_by_key(|x| x.0);
                let more = all.len() - 1;
                (if more > 0 { format!("{}（另有 {more} 项）", all[0].1) } else { all[0].1.to_string() }, None, 0)
            }
            Status::Running if self.unconfirmed => plain("状态待确认"),
            Status::Running if self.main_running => {
                let mut ts: Vec<&Tool> = self.tools.iter().filter(|t| t.agent.is_none() && t.text.is_some()).collect();
                ts.sort_by_key(|t| t.started);
                let Some(t) = ts.first() else {
                    let quiet = !self.has_tasks(r) && self.tools.is_empty() && now - self.last_activity >= QUIET;
                    return plain(if quiet { "长时间无活动" } else { "思考中" });
                };
                let s = t.text.clone().unwrap_or_default();
                (if ts.len() > 1 { format!("{s}（共 {} 个）", ts.len()) } else { s }, Some(t.started), STEP_MIN)
            }
            Status::Running => {
                let ts: Vec<&Task> = {
                    let mut v: Vec<_> = self.tasks.values().filter(|t| r.counts(t)).collect();
                    v.sort_by_key(|t| t.started.unwrap_or(Ms::MAX));
                    v
                };
                let Some(t) = ts.first() else { return plain("后台任务已结束") };
                if self.cut == Some(Cut::ByUser) { return ("已中断，后台运行中".into(), t.started, 0); }
                let n = if ts.len() > 1 { format!("（共 {} 个）", ts.len()) } else { String::new() };
                (format!("后台运行中：{}{n}", t.text), t.started, 0)
            }
            Status::Done => match self.cut {
                Some(Cut::ByUser) => plain("已手动中断"),
                Some(Cut::Denied) => plain("权限被拒绝，已停止"),
                Some(Cut::Other) => plain("已中断"),
                None => (self.open_ask.as_ref().map_or_else(|| self.final_text.clone(), |q| format!("待回答：{q}")), None, 0),
            },
        }
    }

    /// 固定提示要高亮；普通内容（包括恰好同名的回复）不高亮
    fn tone(&self, status: Status, line: &str) -> Option<&'static str> {
        match status {
            Status::Done if self.cut.is_some() => Some("cut"),
            Status::Done if self.open_ask.is_some() => Some("ask"),
            Status::Running if !self.main_running && self.cut == Some(Cut::ByUser) => Some("cut"),
            Status::Running if self.unconfirmed || (self.main_running && self.tools.is_empty() && line == "长时间无活动") => Some("quiet"),
            _ => None,
        }
    }

    pub fn row(&self, now: Ms, r: &Resident, limit: Option<u64>, auto_off: bool) -> Row {
        let status = self.status(r);
        let (line, step_since, step_min) = self.line(now, r);
        let since = match status {
            Status::Waiting => self.oldest_wait(),
            _ => None,
        };
        let elapsed = self.elapsed + if self.clock_on { (now - self.settled).max(0) } else { 0 };
        Row {
            id: self.id.clone(), title: self.title(), project: self.project.clone(), parent: self.parent_title.clone(), host: self.host.clone(), status, tone: self.tone(status, &line), line, step_since, step_min,
            // 界面自己走秒：起点固定，状态不变就不用反复推送
            clock_from: since.or_else(|| self.clock_on.then_some(now - elapsed)),
            elapsed,
            changed_at: match status { Status::Waiting => self.wait_from, Status::Done => self.done_at, Status::Running => None },
            used: self.used, limit, just_compacted: self.just_compacted, auto_off,
            order: match status { Status::Waiting => since.unwrap_or(0), Status::Running => self.first_seen, Status::Done => -self.done_at.unwrap_or(0) },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub project: String,
    /// 父对话标题；不是子对话就是 None
    pub parent: Option<String>,
    /// 桌面应用里的会话编号；没有就点不开
    pub host: Option<String>,
    pub status: Status,
    pub line: String,
    pub tone: Option<&'static str>,
    pub step_since: Option<Ms>,
    pub step_min: Ms,
    pub clock_from: Option<Ms>,
    pub elapsed: Ms,
    pub changed_at: Option<Ms>,
    pub used: Option<u64>,
    pub limit: Option<u64>,
    pub just_compacted: bool,
    pub auto_off: bool,
    pub order: Ms,
}

pub fn sort_rows(rows: &mut [Row]) {
    rows.sort_by(|a, b| (a.status as u8, a.order, &a.id).cmp(&(b.status as u8, b.order, &b.id)));
}

pub type Sessions = HashMap<String, Session>;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn r() -> Resident { Resident::new(&["monitor".into()], &[r"\bnpm run dev\b".into()]) }
    struct T { s: Session, r: Resident }
    impl T {
        fn new() -> Self { let mut t = T { s: Session::new("a", 0), r: r() }; t.at(0, |s| s.on_prompt(0, "p1", true)); t }
        fn at(&mut self, now: Ms, f: impl FnOnce(&mut Session)) { self.s.touch(now); f(&mut self.s); self.s.finish(now, &self.r); }
        fn row(&self, now: Ms) -> Row { self.s.row(now, &self.r, None, false) }
        fn tick(&mut self, now: Ms) { if self.s.tick(now) { self.s.finish(now, &self.r); } }
        fn reg(&mut self, now: Ms, st: &str, up: Ms) { if self.s.on_registry(now, st, up) { self.s.finish(now, &self.r); } }
    }
    fn bash(c: &str) -> Value { json!({"command": c, "description": c}) }
    fn task(kind: &str, cmd: &str, at: Ms) -> Task { Task { kind: kind.into(), text: "编译".into(), command: cmd.into(), started: Some(at) } }

    #[test]
    fn run_and_stop() {
        let mut t = T::new();
        assert_eq!(t.row(3000).line, "思考中");
        t.at(1000, |s| s.on_tool_start(1000, None, "t1", "Bash", &bash("跑测试")));
        let row = t.row(12_000);
        assert_eq!((row.line.as_str(), row.step_since, row.elapsed), ("跑测试", Some(1000), 12_000));
        t.at(13_000, |s| s.on_tool_end(&None, "t1", "Bash", None));
        t.at(20_000, |s| s.on_stop(20_000, Some("## 结论\n做好了。"), Some(Default::default())));
        let row = t.row(99_000);
        assert_eq!((row.status, row.elapsed, row.line.as_str(), row.changed_at), (Status::Done, 20_000, "做好了。", Some(20_000)));
    }

    #[test]
    fn two_requests_one_approved() {
        let mut t = T::new();
        let (a, b) = (Some("s1".to_string()), Some("s2".to_string()));
        t.at(1000, |s| { s.on_tool_start(1000, a.clone(), "x", "Bash", &bash("甲")); s.on_permission(1000, a.clone(), "Bash", &bash("甲")); });
        t.at(2000, |s| { s.on_tool_start(2000, b.clone(), "y", "Bash", &bash("乙")); s.on_permission(2000, b.clone(), "Bash", &bash("乙")); });
        let row = t.row(5000);
        assert_eq!((row.status, row.clock_from, row.line.as_str()), (Status::Waiting, Some(1000), "请求运行：甲（另有 1 项）"));
        t.at(9000, |s| s.on_tool_end(&a, "x", "Bash", None));
        let row = t.row(9000);
        assert_eq!((row.status, row.clock_from, row.line.as_str()), (Status::Waiting, Some(2000), "请求运行：乙"));
        assert_eq!(row.changed_at, Some(1000)); // 状态没变过，变更时刻不动
        // 等待期间总时间暂停
        t.reg(10_000, "busy", 9_900);
        assert_eq!((t.row(12_000).status, t.row(12_000).elapsed), (Status::Running, 3000));
    }

    #[test]
    fn registry_older_than_request_is_ignored() {
        let mut t = T::new();
        t.at(5000, |s| s.on_permission(5000, None, "Bash", &bash("甲")));
        t.reg(5100, "busy", 4000);
        assert_eq!(t.row(5100).status, Status::Waiting);
    }

    #[test]
    fn approval_restarts_step_clock() {
        let mut t = T::new();
        t.at(1000, |s| { s.on_tool_start(1000, None, "x", "Bash", &bash("甲")); s.on_permission(1000, None, "Bash", &bash("甲")); });
        t.at(8000, |s| s.on_call_started("x", 8000));
        let row = t.row(9000);
        assert_eq!((row.status, row.step_since, row.elapsed), (Status::Running, Some(8000), 2000));
    }

    #[test]
    fn stop_clears_main_requests_keeps_subagents() {
        let mut t = T::new();
        t.at(1000, |s| { s.on_permission(1000, None, "Bash", &bash("主")); s.on_permission(1500, Some("s1".into()), "Bash", &bash("子")); });
        t.at(2000, |s| s.on_stop(2000, None, Some([("s1".to_string(), task("subagent", "", 500))].into())));
        assert_eq!((t.row(2000).status, t.row(2000).line.as_str()), (Status::Waiting, "请求运行：子"));
        t.at(3000, |s| s.on_subagent_stop(3000, "s1", None, &r()));
        assert_eq!(t.row(3000).status, Status::Running); // 5 秒缓冲
        t.tick(8000);
        assert_eq!(t.row(8000).status, Status::Done);
    }

    #[test]
    fn blocked_question_survives_stop() {
        let mut t = T::new();
        t.at(1000, |s| s.on_tool_start(1000, None, "w", "mcp__ccd_turn__wrap_up", &json!({"ask":"继续吗？","blocked":true})));
        assert_eq!(t.row(1000).line, "思考中");
        t.at(1100, |s| s.on_tool_end(&None, "w", "mcp__ccd_turn__wrap_up", None));
        t.at(4000, |s| s.on_stop(4000, Some("等你"), Some(Default::default())));
        let row = t.row(9000);
        assert_eq!((row.status, row.line.as_str(), row.clock_from), (Status::Waiting, "继续吗？", Some(4000)));
        // 自动续跑后按新的收尾判断，时间不清零
        t.at(10_000, |s| s.on_prompt(10_000, "p2", false));
        assert_eq!((t.row(10_000).status, t.row(10_000).elapsed), (Status::Running, 4000));
        t.at(12_000, |s| s.on_stop(12_000, Some("好了"), Some(Default::default())));
        assert_eq!((t.row(12_000).status, t.row(12_000).elapsed), (Status::Done, 6000));
        // 我回复：清零
        t.at(20_000, |s| s.on_prompt(20_000, "p3", true));
        assert_eq!((t.row(21_000).status, t.row(21_000).elapsed), (Status::Running, 1000));
    }

    #[test]
    fn unblocked_question_is_done() {
        let mut t = T::new();
        t.at(1000, |s| s.on_tool_start(1000, None, "w", "mcp__ccd_turn__wrap_up", &json!({"ask":"继续吗？"})));
        t.at(2000, |s| s.on_stop(2000, Some("好"), Some(Default::default())));
        let row = t.row(2000);
        assert_eq!((row.status, row.line.as_str(), row.tone), (Status::Done, "待回答：继续吗？", Some("ask")));
        // 右键标记为已处理后，换回最后一条回复
        t.s.mark_handled(3000);
        t.s.finish(3000, &t.r);
        assert_eq!((t.row(3000).status, t.row(3000).line.as_str(), t.row(3000).tone), (Status::Done, "好", None));
        // 新一轮收尾没有问题，就不沿用旧的
        t.at(4000, |s| s.on_tool_start(4000, None, "w2", "mcp__ccd_turn__wrap_up", &json!({"ask":"再问一次？"})));
        t.at(5000, |s| s.on_stop(5000, Some("好"), Some(Default::default())));
        assert_eq!(t.row(5000).tone, Some("ask"));
        t.at(6000, |s| s.on_prompt(6000, "p2", true));
        t.at(7000, |s| s.on_stop(7000, Some("做完了"), Some(Default::default())));
        assert_eq!((t.row(7000).line.as_str(), t.row(7000).tone), ("做完了", None));
    }

    #[test]
    fn error_then_continue_resets() {
        let mut t = T::new();
        t.at(5000, |s| s.on_fail(5000, "API Error: 断线"));
        assert_eq!((t.row(6000).status, t.row(6000).line.as_str()), (Status::Waiting, "API Error: 断线"));
        t.at(9000, |s| s.on_prompt(9000, "p2", true));
        assert_eq!(t.row(9500).elapsed, 500);
    }

    #[test]
    fn background_wake_keeps_time_and_grace_is_free() {
        let mut t = T::new();
        t.at(10_000, |s| s.on_stop(10_000, Some("等编译"), Some([("b".to_string(), task("shell", "make", 4000))].into())));
        let row = t.row(20_000);
        assert_eq!((row.status, row.line.as_str(), row.step_since, row.elapsed), (Status::Running, "后台运行中：编译", Some(4000), 20_000));
        t.at(30_000, |s| s.on_task_end(30_000, "b", &r()));
        assert_eq!(t.row(34_000).elapsed, 30_000);
        t.tick(35_000);
        assert_eq!((t.row(36_000).status, t.row(36_000).elapsed), (Status::Done, 30_000));
        t.at(40_000, |s| s.on_prompt(40_000, "p2", false));
        assert_eq!(t.row(41_000).elapsed, 31_000);
    }

    #[test]
    fn dev_server_does_not_count() {
        let mut t = T::new();
        let tasks = [("d".to_string(), task("shell", "cd web && npm run dev", 0)), ("m".to_string(), task("monitor", "tail -f x", 0))].into();
        t.at(1000, |s| s.on_stop(1000, Some("好"), Some(tasks)));
        assert_eq!(t.row(1000).status, Status::Done);
    }

    #[test]
    fn interrupt_variants() {
        let mut t = T::new();
        t.at(1000, |s| s.on_task_start("b", task("shell", "make", 500)));
        t.at(2000, |s| s.on_interrupt(Cut::ByUser));
        assert_eq!((t.row(2000).status, t.row(2000).line.as_str()), (Status::Running, "已中断，后台运行中"));
        t.at(4300, |s| s.on_prompt(4300, "p2", true));
        assert_eq!((t.row(5300).status, t.row(5300).elapsed, t.row(5300).line.as_str()), (Status::Running, 1000, "思考中"));
        t.at(6000, |s| { s.tasks.clear(); s.on_interrupt(Cut::Denied) });
        assert_eq!((t.row(6000).status, t.row(6000).line.as_str()), (Status::Done, "权限被拒绝，已停止"));
    }

    #[test]
    fn message_while_running_does_not_reset() {
        let mut t = T::new();
        t.at(5000, |s| s.on_prompt(5000, "p2", true));
        assert_eq!(t.row(6000).elapsed, 6000);
    }

    #[test]
    fn origin_correction() {
        let mut t = T::new();
        t.at(5000, |s| s.on_stop(5000, None, Some(Default::default())));
        t.at(9000, |s| s.on_prompt(9000, "p2", true));
        t.at(10_000, |s| s.fix_origin("p2", false));
        assert_eq!(t.row(10_000).elapsed, 6000);
        t.at(11_000, |s| s.fix_origin("p2", true));
        assert_eq!(t.row(11_000).elapsed, 2000);
    }

    #[test]
    fn forced_done_until_next_event() {
        let mut t = T::new();
        t.at(1000, |s| s.on_permission(1000, None, "Bash", &bash("甲")));
        t.s.force_done(2000);
        t.s.finish(2000, &t.r);
        assert_eq!(t.row(3000).status, Status::Done);
        t.reg(9000, "waiting", 1000);
        assert_eq!(t.row(9000).status, Status::Done);
        t.at(10_000, |s| s.on_tool_start(10_000, None, "z", "Read", &json!({"file_path":"a.ts"})));
        assert_eq!((t.row(10_000).status, t.row(10_000).line.as_str()), (Status::Running, "正在读取 a.ts"));
    }

    #[test]
    fn context_after_compact() {
        let mut t = T::new();
        t.s.on_usage(100, "claude-opus-5-6", 367_000);
        t.s.on_compact(200);
        t.s.on_usage(150, "claude-opus-5-6", 367_000); // 迟到的旧记录
        assert!(t.s.just_compacted && t.s.used.is_none());
        t.s.on_usage(300, "claude-opus-5-6", 90_000);
        assert_eq!((t.s.just_compacted, t.s.used), (false, Some(90_000)));
    }

    #[test]
    fn unanswered_question_stays_two_hours_after_exit() {
        let mut t = T::new();
        t.at(1000, |s| s.on_tool_start(1000, None, "w", "mcp__ccd_turn__wrap_up", &json!({"ask":"继续吗？","blocked":true})));
        t.at(2000, |s| s.on_stop(2000, None, Some([("b".to_string(), task("shell", "make", 500))].into())));
        assert!(t.s.on_exit(10_000, &t.r));
        assert!(t.s.on_exit(12_000, &t.r)); // 重复通知不重新起算
        assert_eq!((t.row(20_000).status, t.row(20_000).line.as_str(), t.row(20_000).clock_from), (Status::Waiting, "继续吗？", Some(2000)));
        assert!(!t.s.expired(KEEP_DONE + 9_999, &t.r) && t.s.expired(KEEP_DONE + 10_000, &t.r));
        // 重新打开继续聊，就恢复正常
        t.at(30_000, |s| s.on_prompt(30_000, "p2", true));
        assert_eq!((t.row(30_000).status, t.s.exited_at), (Status::Running, None));
        // 权限请求随进程一起没了，照旧移除
        let mut u = T::new();
        u.at(1000, |s| s.on_permission(1000, None, "Bash", &bash("甲")));
        assert!(!u.s.on_exit(2000, &u.r));
    }

    #[test]
    fn tones() {
        let mut t = T::new();
        assert_eq!((t.row(0).tone, t.row(QUIET).tone), (None, Some("quiet")));
        t.at(1000, |s| s.on_interrupt(Cut::ByUser));
        assert_eq!(t.row(1000).tone, Some("cut"));
        t.at(2000, |s| s.on_prompt(2000, "p", true));
        t.at(3000, |s| s.on_stop(3000, Some("已手动中断"), None));
        assert_eq!(t.row(3000).tone, None);
    }

    #[test]
    fn quiet_and_expiry() {
        let mut t = T::new();
        assert_eq!(t.row(QUIET).line, "长时间无活动");
        assert!(!t.s.expired(QUIET, &t.r) && t.s.expired(DROP_SILENT, &t.r));
        t.at(1000, |s| s.on_stop(1000, None, Some(Default::default())));
        assert!(!t.s.expired(KEEP_DONE, &t.r) && t.s.expired(KEEP_DONE + 1000, &t.r));
    }

    #[test]
    fn order() {
        let r = r();
        let mk = |id: &str, seen: Ms, f: &dyn Fn(&mut Session)| { let mut s = Session::new(id, seen); s.on_prompt(seen, "p", true); f(&mut s); s.finish(100, &r); s.row(100, &r, None, false) };
        let mut rows = vec![
            mk("done-old", 1, &|s| { s.on_stop(5, None, None); s.done_at = Some(5) }),
            mk("run-late", 9, &|_| {}),
            mk("run-early", 2, &|_| {}),
            mk("wait-late", 1, &|s| s.on_fail(50, "x")),
            mk("wait-early", 3, &|s| s.on_fail(20, "x")),
            mk("done-new", 1, &|s| { s.on_stop(8, None, None); s.done_at = Some(8) }),
        ];
        sort_rows(&mut rows);
        let ids: Vec<_> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["wait-early", "wait-late", "run-early", "run-late", "done-new", "done-old"]);
    }
}
