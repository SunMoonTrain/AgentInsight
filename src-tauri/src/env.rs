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
        let _ = std::fs::create_dir_all(data_dir());
        let _ = write_atomic(&data_dir().join("config.json"), &serde_json::to_string_pretty(self).unwrap());
    }
}

// ---- 会话登记文件：只读 .json，绝不碰同目录的 .key ----
#[derive(Clone, Debug, Default)]
pub struct Reg { pub session: String, pub pid: u32, pub name: Option<String>, pub status: String, pub updated: Ms, pub started: Ms }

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

fn parse_reg(v: &Value) -> Option<Reg> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let n = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0);
    let id = s("sessionId");
    (!id.is_empty()).then(|| Reg {
        session: id, pid: n("pid") as u32, name: Some(s("name")).filter(|x| !x.is_empty()),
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
    fn resident_defaults() {
        let c = Config::default();
        let r = crate::model::Resident::new(&c.resident_kinds, &c.resident_commands);
        assert_eq!(r.commands.len(), c.resident_commands.len());
        let t = |cmd: &str| r.counts(&crate::model::Task { kind: "shell".into(), command: cmd.into(), ..Default::default() });
        for c in ["cd a && npm run dev", "npx vite", "npx tauri dev", "python -m http.server 80", "tsc --watch", "tail -f x.log"] { assert!(!t(c), "{c}"); }
        for c in ["npm test", "npx vite build", "cargo build", "sleep 60", "npm run build", "tail -n 5 x"] { assert!(t(c), "{c}"); }
    }
}
