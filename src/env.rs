//! 本机文件：自己的配置和状态、Claude 的设置和登记文件、项目名。
use crate::model::Ms;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub fn now() -> Ms { chrono::Utc::now().timestamp_millis() }

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("AGENTINSIGHT_DATA").map(PathBuf::from);
    base.unwrap_or_else(|| PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("AgentInsight"))
}

pub fn claude_dir() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(".claude"))
}

/// 先写临时文件再改名，写到一半断电也不会坏。
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("ci-tmp{}", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path).inspect_err(|_| { let _ = std::fs::remove_file(&tmp); })
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub port: u16,
    pub token: String,
    pub position: Option<(i32, i32)>,
    /// 拖动调整过的窗口宽度（逻辑像素）；没调过就用默认值
    pub width: Option<f64>,
    /// 会话完成或等我处理时响一声
    pub sound: bool,
    /// 不算后台任务的类型
    pub resident_kinds: Vec<String>,
    /// 命令匹配上任意一条正则，就当作常驻，不算后台任务
    pub resident_commands: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect();
        Self {
            port: 47616,
            token: String::new(),
            position: None,
            width: None,
            sound: true,
            resident_kinds: v(&["monitor", "teammate", "cloud session"]),
            resident_commands: v(&[
                r"\b(npm|pnpm|yarn|bun)\s+(run\s+)?(dev|start|serve|watch|preview)\b",
                r"\b(tauri|next|nuxt|astro|wrangler)\s+dev\b",
                r"\bvite(\s+(dev|serve|preview))?\s*($|[;&|>]|--)",
                r"\s--?watch(All)?\b",
                r"\b(nodemon|live-server|http-server|browser-sync|webpack-dev-server|cargo\s+watch|chokidar|watchexec|inotifywait)\b",
                r"-m\s+http\.server\b",
                r"\b(uvicorn|gunicorn|flask\s+run|manage\.py\s+runserver|streamlit\s+run|jupyter)\b",
                r"\btail\s+(-\S+\s+)*-[a-zA-Z]*[fF]\b",
            ]),
        }
    }
}

impl Config {
    pub fn load() -> Self {
        let p = data_dir().join("config.json");
        let old = std::fs::read_to_string(&p).ok();
        let mut c: Config = old.as_deref().and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
        if c.token.len() < 32 {
            let mut b = [0u8; 24];
            getrandom::fill(&mut b).expect("系统随机数不可用");
            c.token = b.iter().map(|x| format!("{x:02x}")).collect();
        }
        c.save();
        c
    }
    pub fn save(&self) {
        // 没从文件读过的默认配置（假数据模式）不能存，会盖掉真的
        if self.token.is_empty() { return; }
        let _ = std::fs::create_dir_all(data_dir());
        let _ = write_atomic(&data_dir().join("config.json"), &serde_json::to_string_pretty(self).unwrap());
    }
}

// ---- 会话登记文件：只读 .json，绝不碰同目录的 .key ----
#[derive(Clone, Debug, Default)]
pub struct Reg { pub session: String, pub host: Option<String>, pub pid: u32, pub name: Option<String>, pub status: String, pub updated: Ms, pub started: Ms }

#[derive(Default)]
pub struct Registry { cache: HashMap<PathBuf, (SystemTime, Option<Reg>)> }

impl Registry {
    pub fn scan(&mut self) -> Vec<Reg> {
        let mut seen = Vec::new();
        for e in std::fs::read_dir(claude_dir().join("sessions")).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") { continue; }
            let Ok(t) = e.metadata().and_then(|m| m.modified()) else { continue };
            if self.cache.get(&p).is_none_or(|c| c.0 != t) {
                // 读到写了一半的内容就留着旧值，下次再读
                match std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
                    Some(v) => { self.cache.insert(p.clone(), (t, parse_reg(&v))); }
                    None => { self.cache.entry(p.clone()).or_insert((SystemTime::UNIX_EPOCH, None)); }
                }
            }
            seen.push(p);
        }
        self.cache.retain(|k, _| seen.contains(k));
        self.cache.values().filter_map(|c| c.1.clone()).collect()
    }
}

/// 桌面应用里的会话编号，形如 local_ 加一串十六进制。要拼进链接，所以只认这一种写法。
pub fn is_host(id: &str) -> bool {
    id.strip_prefix("local_").is_some_and(|x| x.len() == 36 && x.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
}

/// 在桌面应用里打开这个会话的链接
pub fn session_link(host: &str) -> Option<String> { is_host(host).then(|| format!("claude://claude.ai/epitaxy/{host}")) }

fn parse_reg(v: &Value) -> Option<Reg> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let n = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0);
    let id = s("sessionId");
    (!id.is_empty()).then(|| Reg {
        session: id, host: Some(s("hostSessionId")).filter(|x| is_host(x)), pid: n("pid") as u32, name: Some(s("name")).filter(|x| !x.is_empty()),
        status: s("status"), updated: n("statusUpdatedAt"), started: n("startedAt"),
    })
}

#[cfg(windows)]
pub fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return GetLastError() == ERROR_ACCESS_DENIED; }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == 259
    }
}
#[cfg(not(windows))]
pub fn pid_alive(_pid: u32) -> bool { true }

// ---- 自动压缩上限 ----
#[derive(Default)]
pub struct Limits { stamp: Option<SystemTime>, per_model: HashMap<String, u64>, pub auto_off: bool, pub defaults: HashMap<String, u64> }

fn model_key(m: &str) -> String {
    let m = m.to_lowercase();
    let m = m.trim_start_matches("claude").split('[').next().unwrap_or("");
    m.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>().trim_matches('-').to_string()
}

impl Limits {
    pub fn refresh(&mut self) -> bool {
        let p = claude_dir().join("settings.json");
        let t = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
        if t == self.stamp { return false; }
        let Some(v) = std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) else { return false };
        self.stamp = t;
        self.per_model = v["modelSettings"].as_object().into_iter().flatten()
            .filter_map(|(k, m)| Some((model_key(k), m.get("autoCompactWindow")?.as_u64()?))).collect();
        self.auto_off = v.get("autoCompactEnabled").and_then(Value::as_bool) == Some(false);
        true
    }
    /// 设置里写明的，其次是见过的默认值；都没有就是 None，界面写「--」。
    pub fn get(&self, model: Option<&str>, window: Option<u64>) -> Option<u64> {
        if self.auto_off { return window; }
        let k = model_key(model?);
        let v = *self.per_model.get(&k).or_else(|| self.defaults.get(&k))?;
        Some(window.map_or(v, |w| v.min(w)))
    }
    pub fn learn(&mut self, model: &str, tokens: u64) { self.defaults.insert(model_key(model), tokens); }
}

// ---- 额度：桌面应用自己记的用量历史，约 15 分钟一条，没有重置时间 ----
/// 超过这么久没更新就当作拿不到，不显示旧数字
const QUOTA_STALE: Ms = 3_600_000;

/// 还剩百分之几；没有哪个窗口就是 None。at 是桌面应用记下它的时间
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quota { pub five: Option<u8>, pub seven: Option<u8>, pub at: Ms }

#[derive(Default)]
pub struct PlanUsage { checked: Ms, stamp: Option<(PathBuf, SystemTime)>, last: Option<Quota> }

impl PlanUsage {
    pub fn get(&mut self, now: Ms) -> Option<Quota> {
        if now - self.checked >= 5_000 { self.checked = now; self.refresh(); }
        self.last.filter(|q| now - q.at < QUOTA_STALE)
    }
    fn refresh(&mut self) {
        // 只碰这一个文件，同目录里别的一概不读
        let newest = plan_files().into_iter().filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p))).max();
        let Some((t, p)) = newest else { self.stamp = None; self.last = None; return };
        let stamp = Some((p, t));
        if stamp == self.stamp { return; }
        // 读到写了一半的内容就留着旧值，下次再读
        let Some(v) = std::fs::read_to_string(&stamp.as_ref().unwrap().0).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) else { return };
        self.last = parse_plan(&v);
        self.stamp = stamp;
    }
}

fn plan_files() -> Vec<PathBuf> {
    const NAME: &str = "plan-usage-history.json";
    let dir = |k: &str| PathBuf::from(std::env::var_os(k).unwrap_or_default());
    let mut v = vec![dir("APPDATA").join("Claude").join(NAME)];
    v.extend(std::fs::read_dir(dir("LOCALAPPDATA").join("Claude-Data")).into_iter().flatten().flatten().map(|d| d.path().join(NAME)));
    v
}

/// `{"samples":[{"t":毫秒,"u":{"fh":已用百分比,"sd":已用百分比}}]}`，最新的在最后。
fn parse_plan(v: &Value) -> Option<Quota> {
    let s = v["samples"].as_array()?.last()?;
    let left = |k: &str| s["u"][k].as_f64().map(|u| (100.0 - u).clamp(0.0, 100.0).floor() as u8);
    let q = Quota { five: left("fh"), seven: left("sd"), at: s["t"].as_i64()? };
    (q.five.is_some() || q.seven.is_some()).then_some(q)
}

// ---- 项目名：主仓库名，不是仓库就用启动目录名 ----
pub fn project_name(cwd: &str) -> String {
    let last = |p: &Path| p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned());
    let norm = cwd.replace('/', "\\");
    // 工作树可能已经删了，先按桌面应用的固定位置认
    if let Some(i) = norm.find("\\.claude\\worktrees\\") { return last(Path::new(&norm[..i])); }
    let start = Path::new(cwd);
    for d in start.ancestors() {
        let g = d.join(".git");
        if g.is_dir() { return last(d); }
        if g.is_file() {
            let txt = std::fs::read_to_string(&g).unwrap_or_default().replace('/', "\\");
            if let Some(i) = txt.find("\\.git\\worktrees\\") { return last(Path::new(txt["gitdir:".len().min(i)..i].trim())); }
            return last(d);
        }
    }
    last(start)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projects() {
        assert_eq!(project_name(r"C:\x\my-repo\.claude\worktrees\feature-a"), "my-repo");
        let d = std::env::temp_dir().join(format!("ci-proj-{}", std::process::id()));
        std::fs::create_dir_all(d.join("Main/.git/worktrees/w")).unwrap();
        std::fs::create_dir_all(d.join("Main/a/b")).unwrap();
        std::fs::create_dir_all(d.join("wt/sub")).unwrap();
        std::fs::write(d.join("wt/.git"), format!("gitdir: {}/Main/.git/worktrees/w\n", d.display())).unwrap();
        assert_eq!(project_name(d.join("Main/a/b").to_str().unwrap()), "Main");
        assert_eq!(project_name(d.join("wt/sub").to_str().unwrap()), "Main");
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn limits() {
        let mut l = Limits::default();
        l.per_model.insert(model_key("claude-opus-5-6"), 1_000_000);
        l.learn("Opus 5.5", 400_000);
        assert_eq!(l.get(Some("claude-opus-5-6"), None), Some(1_000_000));
        assert_eq!(l.get(Some("claude-opus-5-6"), Some(200_000)), Some(200_000));
        assert_eq!(l.get(Some("claude-opus-5-5"), None), Some(400_000));
        assert_eq!(l.get(Some("claude-sonnet-5-6"), Some(1_000_000)), None);
        l.auto_off = true;
        assert_eq!(l.get(Some("claude-sonnet-5-6"), Some(1_000_000)), Some(1_000_000));
    }
    #[test]
    fn links() {
        assert_eq!(session_link("local_ffce5bf9-c492-452a-9e33-f57e177adfd6").unwrap(), "claude://claude.ai/epitaxy/local_ffce5bf9-c492-452a-9e33-f57e177adfd6");
        for bad in ["", "local_", "local_../../x", "local_ffce5bf9-c492-452a-9e33-f57e177adf&x"] { assert_eq!(session_link(bad), None, "{bad}"); }
        let r = |h: &str| parse_reg(&serde_json::json!({"sessionId": "a", "hostSessionId": h})).unwrap().host;
        assert_eq!((r("local_ffce5bf9-c492-452a-9e33-f57e177adfd6").is_some(), r("x")), (true, None));
    }
    #[test]
    fn plan_usage() {
        let p = |s: &str| parse_plan(&serde_json::from_str(s).unwrap());
        assert_eq!(p(r#"{"version":2,"samples":[{"t":1,"u":{"fh":1,"sd":2}},{"t":9,"org":"x","u":{"fh":42,"sd":69}}]}"#), Some(Quota { five: Some(58), seven: Some(31), at: 9 }));
        // 有的账号没有 5 小时这一项
        assert_eq!(p(r#"{"samples":[{"t":9,"u":{"sd":100}}]}"#), Some(Quota { five: None, seven: Some(0), at: 9 }));
        for s in [r#"{"samples":[]}"#, r#"{"samples":[{"t":9,"u":{}}]}"#, "{}"] { assert_eq!(p(s), None, "{s}"); }
        let mut u = PlanUsage { checked: 100, last: p(r#"{"samples":[{"t":100,"u":{"sd":5}}]}"#), ..Default::default() };
        assert!(u.get(200).is_some());
        u.checked = 100 + QUOTA_STALE;
        assert_eq!(u.get(100 + QUOTA_STALE), None);
    }
    #[test]
    fn resident_defaults() {
        let c = Config::default();
        let r = crate::model::Resident::new(&c.resident_kinds, &c.resident_commands);
        assert_eq!(r.commands.len(), c.resident_commands.len());
        let t = |cmd: &str| r.counts(&crate::model::Task { kind: "shell".into(), command: cmd.into(), ..Default::default() });
        for c in ["cd a && npm run dev", "npx vite", "npx tauri dev", "python -m http.server 80", "tsc --watch", "tail -f x.log"] { assert!(!t(c), "{c}"); }
        for c in ["npm test", "npx vite build", "cargo build", "sleep 60", "npm run build", "tail -n 5 x"] { assert!(t(c), "{c}"); }
    }
}
