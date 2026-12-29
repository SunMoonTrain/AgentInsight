//! 把工具调用、命令、回复变成第二行的短句。只做文字处理，不调用任何 AI。
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

/// 记账工具：不显示，当作「思考中」。
const BOOKKEEPING: &[&str] = &[
    "update_plan", "wrap_up", "mark_chapter", "MarkChapter", "TodoWrite", "TaskCreate", "TaskUpdate", "TaskList", "TaskGet",
];

/// `mcp__服务__工具` 只留最后一段。
pub fn short_name(name: &str) -> &str {
    if name.starts_with("mcp__") { name.rsplit("__").next().unwrap_or(name) } else { name }
}

pub fn is_wrap_up(name: &str) -> bool {
    short_name(name) == "wrap_up"
}

pub fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn str_of<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn file_name(p: &str) -> &str {
    p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(p)
}

fn has_ext(p: &str) -> bool {
    file_name(p).trim_start_matches('.').contains('.')
}

/// 工具正在做什么；记账工具返回 None。
pub fn describe_tool(name: &str, input: &Value) -> Option<String> {
    let short = short_name(name);
    if BOOKKEEPING.contains(&short) {
        return None;
    }
    let file = str_of(input, "file_path").or_else(|| str_of(input, "notebook_path")).map(file_name);
    Some(match name {
        "Bash" | "PowerShell" => match str_of(input, "description") {
            Some(d) => one_line(d),
            None => describe_command(str_of(input, "command").unwrap_or("")),
        },
        "Read" => format!("正在读取 {}", file.unwrap_or("文件")),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => format!("正在修改 {}", file.unwrap_or("文件")),
        "Grep" | "Glob" => match str_of(input, "path").filter(|p| has_ext(p)) {
            Some(p) => format!("正在搜索 {}", file_name(p)),
            None => "正在搜索文件".into(),
        },
        "Agent" | "Task" => format!("子 agent：{}", one_line(str_of(input, "description").unwrap_or("未命名任务"))),
        _ => format!("正在使用 {short}"),
    })
}

/// 请求的内容：问题原文、要批准的事。
pub fn describe_request(name: &str, input: &Value) -> String {
    match name {
        "AskUserQuestion" => {
            let qs = input.get("questions").and_then(Value::as_array);
            let n = qs.map_or(0, Vec::len);
            let first = qs.and_then(|q| q.first()).and_then(|q| str_of(q, "question")).unwrap_or("有问题待回答");
            if n > 1 { format!("{}（共 {n} 个问题）", one_line(first)) } else { one_line(first) }
        }
        "ExitPlanMode" => {
            let title = str_of(input, "plan").map(first_sentence).filter(|s| !s.is_empty());
            format!("批准计划：{}", title.unwrap_or_else(|| "请看计划内容".into()))
        }
        "Bash" | "PowerShell" => {
            let what = str_of(input, "description").or_else(|| str_of(input, "command")).unwrap_or("一条命令");
            format!("请求运行：{}", one_line(what))
        }
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            let f = str_of(input, "file_path").or_else(|| str_of(input, "notebook_path")).map(file_name);
            format!("请求修改：{}", f.unwrap_or("文件"))
        }
        "Elicitation" => one_line(str_of(input, "message").unwrap_or("需要填写信息")),
        "Read" => format!("请求读取：{}", str_of(input, "file_path").map(file_name).unwrap_or("文件")),
        _ => format!("请求使用：{}", short_name(name)),
    }
}

/// 没有说明的命令：取第一个真正干活的命令名。
pub fn describe_command(cmd: &str) -> String {
    let mut saw_cd = false;
    for seg in split_segments(cmd) {
        let mut words = split_words(&seg).into_iter().peekable();
        while let Some(raw) = words.next() {
            let w = raw.trim_start_matches(['(', '{', '&', '!']).to_string();
            if w.is_empty() || is_assignment(&w) {
                // PowerShell 的 `$x = 命令`：赋值整段跳过
                if w.starts_with('$') && words.peek().is_some_and(|n| n == "=") {
                    break;
                }
                continue;
            }
            if w.starts_with('$') && words.peek().is_some_and(|n| n == "=") {
                break;
            }
            let base = file_name(w.trim_matches(['"', '\''])).to_string();
            let base = base.strip_suffix(".exe").unwrap_or(&base).to_string();
            match base.as_str() {
                "cd" | "pushd" | "popd" | "Set-Location" => {
                    saw_cd = true;
                    break;
                }
                "export" | "set" | "local" | "declare" => break,
                "env" | "sudo" => {
                    while words.peek().is_some_and(|n| n.starts_with('-')) {
                        words.next();
                    }
                    continue;
                }
                "for" | "while" | "until" | "if" | "case" | "select" | "foreach" | "switch" | "function" | "[" | "[[" => {
                    return "正在运行脚本".into();
                }
                _ => return format!("正在运行 {base}"),
            }
        }
    }
    if saw_cd { "正在运行 cd".into() } else { "正在运行脚本".into() }
}

fn is_assignment(w: &str) -> bool {
    let Some((k, _)) = w.split_once('=') else { return false };
    let k = k.trim_end_matches('+');
    !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !k.starts_with(|c: char| c.is_ascii_digit())
}

/// 按 ; 换行 | && || 切段，引号、$() 和反引号里的不切；整行注释丢掉。
fn split_segments(cmd: &str) -> Vec<String> {
    scan(cmd, |c| matches!(c, ';' | '\n' | '|' | '&'), true)
}

fn split_words(seg: &str) -> Vec<String> {
    scan(seg, char::is_whitespace, false)
}

fn scan(s: &str, is_sep: impl Fn(char) -> bool, comments: bool) -> Vec<String> {
    let (mut out, mut cur) = (Vec::new(), String::new());
    let (mut quote, mut depth, mut prev) = (None::<char>, 0usize, '\n');
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if let Some(q) = quote {
            cur.push(c);
            if c == '\\' && q == '"' {
                // Windows 路径里的反斜杠不当转义，只处理 \"
                if it.peek() == Some(&'"') { cur.push(it.next().unwrap()); }
            } else if c == q {
                quote = None;
            }
        } else if comments && c == '#' && cur.trim().is_empty() {
            while it.peek().is_some_and(|n| *n != '\n') { it.next(); }
        } else if matches!(c, '"' | '\'' | '`') {
            quote = Some(c);
            cur.push(c);
        } else if c == '(' && (depth > 0 || prev == '$') {
            depth += 1;
            cur.push(c);
        } else if c == ')' && depth > 0 {
            depth -= 1;
            cur.push(c);
        } else if depth == 0 && is_sep(c) {
            // 2>&1、&> 里的 & 不是分隔
            if c == '&' && (prev == '>' || it.peek() == Some(&'>')) {
                cur.push(c);
            } else if !cur.trim().is_empty() {
                out.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        } else {
            cur.push(c);
        }
        prev = c;
    }
    if !cur.trim().is_empty() { out.push(cur); }
    out
}

/// 最后一条回复的第一句正文：跳过标题、代码块、表格，去掉 Markdown 符号；没有正文就用标题。
pub fn first_sentence(md: &str) -> String {
    let (mut heading, mut in_code) = (None::<String>, false);
    for line in md.lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_code = !in_code;
            continue;
        }
        if in_code || t.is_empty() || t.starts_with('|') || t.chars().all(|c| matches!(c, '-' | '*' | '_' | '=' | ' ')) {
            continue;
        }
        if t.starts_with('#') {
            let h = strip_md(t.trim_start_matches('#'));
            if heading.is_none() && !h.is_empty() { heading = Some(h); }
            continue;
        }
        let body = strip_md(t);
        if !body.is_empty() {
            return cut_sentence(&body);
        }
    }
    heading.unwrap_or_default()
}

fn cut_sentence(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    for (i, c) in cs.iter().enumerate() {
        let end = matches!(c, '。' | '！' | '？')
            || (matches!(c, '.' | '!' | '?') && cs.get(i + 1).is_some_and(|n| n.is_whitespace()) && i > 1 && !cs[i - 1].is_ascii_digit());
        if end {
            return cs[..=i].iter().collect();
        }
    }
    s.to_string()
}

fn strip_md(s: &str) -> String {
    static RE: OnceLock<[Regex; 4]> = OnceLock::new();
    let [lead, link, emph, tag] = RE.get_or_init(|| {
        [
            Regex::new(r"^(?:\s*(?:>|[-*+]\s|\d+[.)]\s|\[[ xX]\]\s))+").unwrap(),
            Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").unwrap(),
            Regex::new(r"\*\*|__|~~|`|\*").unwrap(),
            Regex::new(r"</?[a-zA-Z][^>]*>").unwrap(),
        ]
    });
    let s = lead.replace(s, "");
    let s = link.replace_all(&s, "$1");
    let s = tag.replace_all(&s, "");
    one_line(&emph.replace_all(&s, ""))
}

/// 去掉系统自动夹带的标签块，剩下的才是人写的。
pub fn human_part(prompt: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        let tags = ["system-reminder", "side-sessions-event", "task-notification", "agent-message", "cross-session-message",
            "ci-monitor-event", "artifact-view-context", "local-command-caveat", "local-command-stdout"];
        let alt: Vec<String> = tags.iter().map(|t| format!(r"<{t}[\s>].*?</{t}[^>]*>")).collect();
        Regex::new(&format!("(?s){}", alt.join("|"))).unwrap()
    });
    let rest = re.replace_all(prompt, "").trim().to_string();
    // 标签没闭合（内容被截断）时，整段仍是系统发的
    let auto = ["<task-notification", "<agent-message", "<cross-session-message", "<system-reminder", "<side-sessions-event", "<ci-monitor-event"];
    if auto.iter().any(|t| rest.starts_with(t)) { String::new() } else { rest }
}

pub fn prompt_title(prompt: &str) -> Option<String> {
    let t = one_line(&human_part(prompt).replace("<pasted_content", " <pasted_content"));
    let t = Regex::new(r"</?pasted_content[^>]*>").unwrap().replace_all(&t, "").trim().to_string();
    (!t.is_empty()).then(|| t.chars().take(30).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn commands() {
        for (cmd, want) in [
            ("sed -n 1p a", "正在运行 sed"),
            ("cd /c/x && git status", "正在运行 git"),
            ("cd \"/c/a b\"; S=/tmp/x; cat $S | grep y", "正在运行 cat"),
            ("S=$(cat a; echo b) && node x.js", "正在运行 node"),
            ("FOO=1 BAR=2 npm test", "正在运行 npm"),
            ("env A=1 python x.py", "正在运行 python"),
            ("sudo -E apt install", "正在运行 apt"),
            ("cd /c/x", "正在运行 cd"),
            ("for i in 1 2; do echo $i; done", "正在运行脚本"),
            ("cd x; if [ -f a ]; then ls; fi", "正在运行脚本"),
            ("A=1", "正在运行脚本"),
            ("# 说明\nls -la", "正在运行 ls"),
            ("/usr/bin/curl.exe -s http://x 2>&1", "正在运行 curl"),
            ("\"C:\\Program Files\\Git\\bin\\git.exe\" log", "正在运行 git"),
            ("$x = Get-Date; Get-Process", "正在运行 Get-Process"),
            ("export A=1; make", "正在运行 make"),
        ] {
            assert_eq!(describe_command(cmd), want, "{cmd}");
        }
    }

    #[test]
    fn tools() {
        let d = |n: &str, v| describe_tool(n, &v);
        assert_eq!(d("Bash", json!({"command":"ls","description":"列出文件"})).unwrap(), "列出文件");
        assert_eq!(d("Edit", json!({"file_path":"C:\\a\\CharacterShadow.shader"})).unwrap(), "正在修改 CharacterShadow.shader");
        assert_eq!(d("Grep", json!({"pattern":"x","path":"src/a.ts"})).unwrap(), "正在搜索 a.ts");
        assert_eq!(d("Grep", json!({"pattern":"x"})).unwrap(), "正在搜索文件");
        assert_eq!(d("mcp__unityMCP__run_tests", json!({})).unwrap(), "正在使用 run_tests");
        assert_eq!(d("mcp__ccd_turn__update_plan", json!({})), None);
        assert_eq!(d("Agent", json!({"description":"查文档"})).unwrap(), "子 agent：查文档");
    }

    #[test]
    fn requests() {
        let q = json!({"questions":[{"question":"颜色选哪个？"},{"question":"大小？"}]});
        assert_eq!(describe_request("AskUserQuestion", &q), "颜色选哪个？（共 2 个问题）");
        assert_eq!(describe_request("ExitPlanMode", &json!({"plan":"# 重构登录\n"})), "批准计划：重构登录");
    }

    #[test]
    fn sentences() {
        assert_eq!(first_sentence("## 1. 一句话结论\n\n**改好了**，测试全过。还有一点。"), "改好了，测试全过。");
        assert_eq!(first_sentence("## 只有标题\n```\ncode\n```"), "只有标题");
        assert_eq!(first_sentence("- 见 [a.ts](x/a.ts) 的 `foo`。"), "见 a.ts 的 foo。");
        assert_eq!(first_sentence("用 1.5 版。好"), "用 1.5 版。");
        assert_eq!(first_sentence("| a |\n|---|\nDone here. Next"), "Done here.");
    }

    #[test]
    fn human() {
        assert_eq!(human_part("<system-reminder>\nx\n</system-reminder>\n\n都点完了"), "都点完了");
        assert_eq!(human_part("<task-notification>\n<task-id>a</task-id>\n</task-notification>"), "");
        assert_eq!(human_part("<task-notification>\n<task-id>a</task-id> 截断"), "");
        assert_eq!(human_part("<agent-message from=\"a\">\nhi</agent-message>"), "");
        assert_eq!(prompt_title("\n<pasted_content id=\"7\">\n你好 世界\n</pasted_content id=\"7\">").unwrap(), "你好 世界");
    }
}
