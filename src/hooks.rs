//! 往 Claude 的 settings.json 里增删本工具的 hooks，别的一概不动。
use crate::env::{claude_dir, data_dir, now, write_atomic};
use serde_json::{json, Value};

const MARK: &str = "/agentinsight/";
/// 全部支持 http，所以不需要任何 command hook。
pub const EVENTS: &[&str] = &[
    "UserPromptSubmit", "PreToolUse", "PermissionRequest", "PermissionDenied", "PostToolUse", "PostToolUseFailure",
    "SubagentStop", "Stop", "StopFailure", "Interrupt", "PostCompact", "Elicitation", "ElicitationResult", "SessionEnd",
];

fn mine(h: &Value) -> bool {
    h.get("url").and_then(Value::as_str).is_some_and(|u| u.starts_with("http://127.0.0.1:") && u.contains(MARK))
}

fn strip(s: &mut Value) {
    let Some(hooks) = s.get_mut("hooks").and_then(Value::as_object_mut) else { return };
    let mut touched = false;
    for groups in hooks.values_mut() {
        let Some(gs) = groups.as_array_mut() else { continue };
        gs.retain_mut(|g| {
            let Some(hs) = g.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
            let n = hs.len();
            hs.retain(|h| !mine(h));
            touched |= hs.len() != n;
            !(hs.is_empty() && n > 0)
        });
    }
    if touched {
        hooks.retain(|_, g| g.as_array().is_none_or(|a| !a.is_empty()));
        if hooks.is_empty() { s.as_object_mut().unwrap().shift_remove("hooks"); }
    }
}

pub fn add(s: &mut Value, port: u16, token: &str) -> Result<(), String> {
    strip(s);
    let root = s.as_object_mut().ok_or("settings.json 不是一个对象")?;
    let hooks = root.entry("hooks").or_insert_with(|| json!({})).as_object_mut().ok_or("hooks 的格式不认识")?;
    for ev in EVENTS {
        let h = json!({"type": "http", "url": format!("http://127.0.0.1:{port}{MARK}{ev}"), "headers": {"X-AgentInsight-Token": token}, "timeout": 2});
        hooks.entry(*ev).or_insert_with(|| json!([])).as_array_mut().ok_or("hooks 的格式不认识")?.push(json!({"hooks": [h]}));
    }
    Ok(())
}

fn edit(f: impl FnOnce(&mut Value) -> Result<(), String>) -> Result<bool, String> {
    let p = claude_dir().join("settings.json");
    let raw = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "{}".into(),
        Err(e) => return Err(format!("无法读取 settings.json：{e}")),
    };
    let old: Value = serde_json::from_str(&raw).map_err(|e| format!("settings.json 不是合法的 JSON，没有改动：{e}"))?;
    let mut new = old.clone();
    f(&mut new)?;
    if new == old { return Ok(false); }
    let dir = data_dir().join("backups");
    std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(format!("settings.{}.json", now())), &raw))
        .map_err(|e| format!("备份失败，没有改动 settings.json：{e}"))?;
    let mut out = serde_json::to_string_pretty(&new).unwrap();
    if raw.ends_with('\n') { out.push('\n'); }
    write_atomic(&p, &out).map_err(|e| format!("无法写入 settings.json：{e}"))?;
    Ok(true)
}

pub fn install(port: u16, token: &str) -> Result<bool, String> { edit(|s| add(s, port, token)) }
pub fn uninstall() -> Result<bool, String> { edit(|s| { strip(s); Ok(()) }) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip_keeps_everything_else() {
        for raw in [r#"{"env":{"B":"1","A":"2"},"z":1}"#, r#"{"b":1,"hooks":{"Stop":[{"hooks":[{"type":"command","command":"x"}]}],"PreToolUse":[]},"a":2}"#] {
            let orig: Value = serde_json::from_str(raw).unwrap();
            let mut s = orig.clone();
            add(&mut s, 1, "t").unwrap();
            let once = s.clone();
            add(&mut s, 1, "t").unwrap();
            assert_eq!(s, once, "重复安装不该变");
            assert_eq!(s["hooks"].as_object().unwrap().values().filter(|g| g.to_string().contains(MARK)).count(), EVENTS.len());
            strip(&mut s);
            if raw.contains("Stop") { assert_eq!(s["hooks"]["Stop"], orig["hooks"]["Stop"]); } else { assert_eq!(s.to_string(), raw); }
        }
    }
}
