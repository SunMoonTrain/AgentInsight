//! 读会话记录（只读）。一行变成零到多条事实；悬浮窗晚启动时靠整份重放恢复状态。
use crate::model::{Ms, Task};
use crate::text;
use serde_json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};

#[derive(Debug, Clone, PartialEq)]
pub enum Cut2 { ByUser, /** 工具被中止，但没写是谁：刚有拒绝记录就是拒绝，否则是外部停止 */ Tool }

#[derive(Debug)]
pub enum Fact {
    Cwd(String),
    Title(String),
    /// 派出这个会话的父对话编号
    Parent(String),
    Prompt { id: String, human: bool, text: String },
    ToolUse { id: String, name: String, input: Value },
    /// waited：结果里写明是我亲手批准的
    ToolResult { id: String, asked_me: bool, task: Option<(String, Task)>, ended_task: Option<String> },
    CallStarted { id: String },
    Usage { model: String, used: u64 },
    Say(String),
    Stopped,
    /// 我点了拒绝
    Declined,
    Interrupted(Cut2),
    ApiError(String),
    Compacted,
    TaskEnded(String),
    /// `/autocompact auto` 的回执：某个模型的默认上限
    AutoLimit { model: String, tokens: u64 },
}

pub fn parse_ts(v: &Value) -> Option<Ms> {
    chrono::DateTime::parse_from_rfc3339(v.get("timestamp")?.as_str()?).ok().map(|d| d.timestamp_millis())
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str { v.get(k).and_then(Value::as_str).unwrap_or("") }

fn content_text(c: &Value) -> String {
    match c {
        Value::String(t) => t.clone(),
        Value::Array(a) => a.iter().filter(|b| s(b, "type") == "text").map(|b| s(b, "text")).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn between<'a>(t: &'a str, a: &str, b: &str) -> Option<&'a str> {
    let i = t.find(a)? + a.len();
    Some(t[i..i + t[i..].find(b)?].trim())
}

/// 工具结果里带的后台任务编号。
pub fn task_from_response(name: &str, input: &Value, r: &Value, started: Option<Ms>) -> Option<(String, Task)> {
    let desc = |k: &str| text::one_line(s(input, k));
    if !s(r, "backgroundTaskId").is_empty() {
        let d = desc("description");
        let text = if d.is_empty() { text::describe_command(s(input, "command")) } else { d };
        return Some((s(r, "backgroundTaskId").into(), Task { kind: "shell".into(), text, command: s(input, "command").into(), started }));
    }
    if s(r, "status") != "async_launched" { return None; }
    if !s(r, "agentId").is_empty() {
        return Some((s(r, "agentId").into(), Task { kind: "subagent".into(), text: desc("description"), command: String::new(), started }));
    }
    if name == "Workflow" && !s(r, "taskId").is_empty() {
        let d = [desc("name"), text::one_line(s(r, "summary"))].into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| "工作流".into());
        return Some((s(r, "taskId").into(), Task { kind: "workflow".into(), text: d, command: String::new(), started }));
    }
    None
}

/// 只解析用得上的行，别的（有的一行几十万字）直接跳过。
fn relevant(l: &str) -> bool {
    ["\"type\":\"user\"", "\"type\":\"assistant\"", "\"type\":\"system\"", "\"type\":\"call-started\"", "\"type\":\"declined-call\"", "\"type\":\"custom-title\"", "\"type\":\"derived-from\"", "<task-notification>"]
        .iter().any(|k| l.contains(k)) && !l.contains("\"type\":\"api-request-blob\"")
}

pub fn parse_line(line: &str, out: &mut Vec<(Option<Ms>, Fact)>) {
    if !relevant(line) { return; }
    let Ok(v) = serde_json::from_str::<Value>(line) else { return };
    if v.get("isSidechain").and_then(Value::as_bool) == Some(true) { return; }
    let ts = parse_ts(&v).or_else(|| chrono::DateTime::parse_from_rfc3339(v["call"]["at"].as_str()?).ok().map(|d| d.timestamp_millis()));
    let mut add = |f| out.push((ts, f));
    if !s(&v, "cwd").is_empty() { add(Fact::Cwd(s(&v, "cwd").into())); }
    match s(&v, "type") {
        // launch：被别的会话派出来的；subprocess：别的会话用命令行启动的。排第一的是直接的父对话，后面是更上层的。
        // 分叉、清空、压缩指的是它自己的前身；前身后来也可能再记一条 launch，同样不算父对话
        "derived-from" => {
            let all = || v["sessions"].as_array().into_iter().flatten();
            let past: Vec<&str> = all().filter(|p| matches!(s(p, "via"), "fork" | "clear" | "compact")).map(|p| s(p, "id")).chain(["", s(&v, "sessionId")]).collect();
            let from = all().find(|p| matches!(s(p, "via"), "launch" | "subprocess") && !past.contains(&s(p, "id")));
            if let Some(p) = from { add(Fact::Parent(s(p, "id").into())); }
        }
        "custom-title" => add(Fact::Title(s(&v, "customTitle").into())),
        // 我回复之后会再写一遍，带 personWroteAt，那次不算
        "declined-call" if v.get("personWroteAt").is_none() => add(Fact::Declined),
        "call-started" => add(Fact::CallStarted { id: s(&v, "toolUseId").into() }),
        "queue-operation" if s(&v, "operation") == "enqueue" => ended(s(&v, "content"), &mut add),
        "attachment" => ended(s(&v["attachment"], "prompt"), &mut add),
        "system" => match s(&v, "subtype") {
            "stop_hook_summary" => add(Fact::Stopped),
            "compact_boundary" => add(Fact::Compacted),
            "local_command" => {
                if let Some(rest) = between(s(&v, "content"), "Auto-compact window for ", "</local-command-stdout>") {
                    if let (Some((m, _)), Some(n)) = (rest.split_once(" set to auto"), between(rest, "(", " tokens)")) {
                        if let Some(tokens) = parse_tokens(n) { add(Fact::AutoLimit { model: m.into(), tokens }); }
                    }
                }
            }
            _ => {}
        },
        "assistant" => {
            let m = &v["message"];
            let t = content_text(&m["content"]);
            if v.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true) { return add(Fact::ApiError(t)); }
            let u = &m["usage"];
            let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
            let used = n("input_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens");
            if used > 0 && s(m, "model") != "<synthetic>" { add(Fact::Usage { model: s(m, "model").into(), used }); }
            if !t.trim().is_empty() { add(Fact::Say(t)); }
            for b in m["content"].as_array().into_iter().flatten().filter(|b| s(b, "type") == "tool_use") {
                add(Fact::ToolUse { id: s(b, "id").into(), name: s(b, "name").into(), input: b["input"].clone() });
            }
        }
        "user" => {
            let c = &v["message"]["content"];
            let r = &v["toolUseResult"];
            let mut results = false;
            for b in c.as_array().into_iter().flatten().filter(|b| s(b, "type") == "tool_result") {
                results = true;
                let asked = s(&v["permissionDecision"], "source").starts_with("user");
                let ended_task = (!s(r, "task_id").is_empty() && !s(r, "task_type").is_empty()).then(|| s(r, "task_id").to_string());
                let kind = if !s(r, "taskId").is_empty() { "Workflow" } else { "" };
                add(Fact::ToolResult { id: s(b, "tool_use_id").into(), asked_me: asked, task: task_from_response(kind, &Value::Null, r, ts), ended_task });
            }
            if results || v.get("isMeta").and_then(Value::as_bool) == Some(true) || v.get("isCompactSummary").and_then(Value::as_bool) == Some(true) { return; }
            let t = content_text(c);
            if t.starts_with("[Request interrupted") {
                let unclear = t.contains("for tool use") && v.get("interruptedByCancel").is_none();
                return add(Fact::Interrupted(if unclear { Cut2::Tool } else { Cut2::ByUser }));
            }
            if t.starts_with("<local-command") || t.starts_with("<command-name") { return; }
            let kind = s(&v["origin"], "kind");
            ended(&t, &mut add);
            // promptSource 只在真正开始一轮的消息上有
            if !s(&v, "promptSource").is_empty() {
                add(Fact::Prompt { id: s(&v, "promptId").into(), human: kind == "human", text: t });
            }
        }
        _ => {}
    }
}

fn ended(t: &str, add: &mut impl FnMut(Fact)) {
    if !t.trim_start().starts_with("<task-notification>") { return; }
    for part in t.split("<task-notification>").skip(1) {
        let st = between(part, "<status>", "</status>").unwrap_or("");
        if let (Some(id), true) = (between(part, "<task-id>", "</task-id>"), matches!(st, "completed" | "failed" | "killed" | "stopped")) {
            add(Fact::TaskEnded(id.into()));
        }
    }
}

fn parse_tokens(s: &str) -> Option<u64> {
    let s = s.trim().to_lowercase();
    let (n, k) = if let Some(x) = s.strip_suffix('k') { (x, 1e3) } else if let Some(x) = s.strip_suffix('m') { (x, 1e6) } else { (s.as_str(), 1.0) };
    n.parse::<f64>().ok().map(|x| (x * k) as u64)
}

/// 从某个位置接着读新写入的整行。
#[derive(Default)]
pub struct Tail { pub offset: u64, partial: Vec<u8> }

impl Tail {
    pub fn read(&mut self, path: &str, out: &mut Vec<(Option<Ms>, Fact)>) {
        let Ok(mut f) = File::open(path) else { return };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.offset { *self = Tail::default(); }
        if len == self.offset || f.seek(SeekFrom::Start(self.offset)).is_err() { return; }
        let mut rd = BufReader::with_capacity(1 << 18, f.take(len - self.offset));
        loop {
            let n = rd.read_until(b'\n', &mut self.partial).unwrap_or(0);
            if n == 0 { break; }
            self.offset += n as u64;
            if self.partial.last() != Some(&b'\n') { break; }
            if let Ok(l) = std::str::from_utf8(&self.partial) { parse_line(l, out); }
            self.partial.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn one(l: &str) -> Vec<Fact> { let mut o = vec![]; parse_line(l, &mut o); o.into_iter().map(|x| x.1).collect() }

    #[test]
    fn origins() {
        let f = one(r#"{"type":"user","promptId":"p","promptSource":"sdk","origin":{"kind":"human"},"message":{"content":"好"}}"#);
        assert!(matches!(&f[0], Fact::Prompt { human: true, .. }));
        let f = one(r#"{"type":"user","promptId":"p","promptSource":"system","origin":{"kind":"task-notification"},"message":{"content":"<task-notification>\n<task-id>abc</task-id>\n<status>completed</status></task-notification>"}}"#);
        assert!(matches!(&f[0], Fact::TaskEnded(i) if i == "abc") && matches!(&f[1], Fact::Prompt { human: false, .. }));
    }
    #[test]
    fn denied_and_cancelled() {
        let d = one(r#"{"type":"user","message":{"content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#);
        assert!(matches!(d[0], Fact::Interrupted(Cut2::Tool)));
        let c = one(r#"{"type":"user","interruptedByCancel":true,"message":{"content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#);
        assert!(matches!(c[0], Fact::Interrupted(Cut2::ByUser)));
    }
    #[test]
    fn parents() {
        let line = |ps: &str| format!(r#"{{"type":"derived-from","v":1,"sessionId":"me","sessions":[{ps}]}}"#);
        let p = |id: &str, via: &str| format!(r#"{{"type":"claude_code_session","id":{id},"via":"{via}"}}"#);
        for via in ["launch", "subprocess"] {
            let f = one(&line(&format!("{},{}", p("\"me\"", "compact"), p("\"dad\"", via))));
            assert!(matches!(&f[..], [Fact::Parent(x)] if x == "dad"), "{via}");
        }
        let f = one(&line(&format!("{},{}", p("\"dad\"", "launch"), p("\"grandpa\"", "launch"))));
        assert!(matches!(&f[..], [Fact::Parent(x)] if x == "dad"));
        // 分叉、清空、压缩不算；查不到父对话编号的也不算
        for ps in [p("\"dad\"", "fork"), p("\"dad\"", "clear"), p("\"me\"", "compact"), p("null", "launch"), format!("{},{}", p("\"dad\"", "fork"), p("\"dad\"", "launch"))] { assert!(one(&line(&ps)).is_empty(), "{ps}"); }
    }
    #[test]
    fn auto_limit() {
        let f = one(r#"{"type":"system","subtype":"local_command","content":"<local-command-stdout>Auto-compact window for Opus 5.6 set to auto (400k tokens)</local-command-stdout>"}"#);
        assert!(matches!(&f[0], Fact::AutoLimit { model, tokens: 400_000 } if model == "Opus 5.6"));
    }
    #[test]
    fn tail_keeps_partial_lines() {
        let p = std::env::temp_dir().join(format!("ci-tail-{}.jsonl", std::process::id()));
        let l = r#"{"type":"custom-title","customTitle":"标题"}"#;
        std::fs::write(&p, &l[..20]).unwrap();
        let (mut t, mut o) = (Tail::default(), vec![]);
        t.read(p.to_str().unwrap(), &mut o);
        assert!(o.is_empty());
        std::fs::write(&p, format!("{l}\n")).unwrap();
        t.read(p.to_str().unwrap(), &mut o);
        assert!(matches!(&o[0].1, Fact::Title(x) if x == "标题"));
        let _ = std::fs::remove_file(p);
    }
}
