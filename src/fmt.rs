//! 界面上的时间和数字怎么写。
use crate::model::{Ms, Row, Status};
use chrono::{DateTime, Datelike, Local, Timelike};

pub fn label(s: Status) -> &'static str {
    match s { Status::Waiting => "等待处理", Status::Running => "工作中", Status::Done => "已完成" }
}

fn local(at: Ms) -> DateTime<Local> { DateTime::from_timestamp_millis(at).unwrap_or_default().with_timezone(&Local) }

pub fn clock(ms: Ms) -> String {
    let s = ms.max(0) / 1000;
    let (h, m) = (s / 3600, s / 60 % 60);
    if h > 0 { format!("{h}:{m:02}:{:02}", s % 60) } else { format!("{m}:{:02}", s % 60) }
}

/// 状态变更的时刻；不是今天就写明
pub fn moment(at: Ms, now: Ms) -> String {
    let (a, n) = (local(at), local(now));
    let t = format!("{:02}:{:02}", a.hour(), a.minute());
    match (n.date_naive() - a.date_naive()).num_days() {
        0 => t,
        1 => format!("昨天 {t}"),
        _ => format!("{}/{} {t}", a.month(), a.day()),
    }
}

/// 悬停时看的精确时刻
pub fn exact(at: Ms) -> String { local(at).format("%H:%M:%S").to_string() }

/// 多久以前结束的
pub fn ago(at: Ms, now: Ms) -> String {
    match (now - at).max(0) / 60_000 {
        0 => "刚刚".into(),
        m if m < 60 => format!("{m} 分钟前"),
        m if m < 1440 => format!("{} 小时前", m / 60),
        m => format!("{} 天前", m / 1440),
    }
}

pub fn step(ms: Ms) -> String {
    let s = ms.max(0) / 1000;
    if s < 60 { format!("{s} 秒") } else if s < 3600 { format!("{} 分 {:02} 秒", s / 60, s % 60) } else { format!("{} 小时 {:02} 分", s / 3600, s / 60 % 60) }
}

pub fn wan(n: Option<u64>) -> String {
    match n {
        None => "--".into(),
        Some(n) if n < 10_000 => "不到1万".into(),
        Some(n) => format!("{}万", format!("{:.1}", (n as f64 / 1000.0).round() / 10.0).trim_end_matches(".0")),
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RingKind { Arc, Base, Unknown }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tone { Plain, Warn, Bad }

pub struct Ring { pub kind: RingKind, pub pct: f64, pub tone: Tone, pub text: String, pub tip: String }

pub fn ring(r: &Row) -> Ring {
    let text = format!("{} / {}{}", if r.just_compacted { "已压缩".into() } else { wan(r.used) }, wan(r.limit), if r.auto_off { " 不自动压缩" } else { "" });
    let none = |kind, tip: &str| Ring { kind, pct: 0.0, tone: Tone::Plain, text: text.clone(), tip: tip.into() };
    match (r.used, r.limit) {
        (_, None) => none(RingKind::Unknown, "无法获取"),
        _ if r.just_compacted => none(RingKind::Base, "已压缩，等待新回复"),
        (None, _) => none(RingKind::Unknown, "无法获取"),
        (Some(u), Some(l)) => {
            let pct = u as f64 / l as f64 * 100.0;
            let tone = if pct >= 95.0 { Tone::Bad } else if pct >= 80.0 { Tone::Warn } else { Tone::Plain };
            Ring { kind: RingKind::Arc, pct, tone, tip: format!("已用 {}%", pct.floor()), text }
        }
    }
}

/// 额度快用完时变色，和上下文的 80%、95% 对应
pub fn quota_tone(left: u8) -> Tone {
    match left { 0..=5 => Tone::Bad, 6..=20 => Tone::Warn, _ => Tone::Plain }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn times() {
        assert_eq!([0, 65_900, 3_723_000].map(clock), ["0:00", "1:05", "1:02:03"]);
        assert_eq!([12_400, 185_000, 3_723_000].map(step), ["12 秒", "3 分 05 秒", "1 小时 02 分"]);
        let at = |d, h, m| Local.with_ymd_and_hms(2026, 12, d, h, m, 0).unwrap().timestamp_millis();
        let now = at(29, 0, 30);
        assert_eq!([at(29, 0, 5), at(28, 23, 50), at(27, 9, 0)].map(|a| moment(a, now)), ["00:05", "昨天 23:50", "12/27 09:00"]);
    }

    #[test]
    fn how_long_ago() {
        let (m, h) = (60_000, 3_600_000);
        let got = [0, m - 1, m, 59 * m, h, 24 * h - 1, 24 * h, 73 * h].map(|d| ago(0, d));
        assert_eq!(got, ["刚刚", "刚刚", "1 分钟前", "59 分钟前", "1 小时前", "23 小时前", "1 天前", "3 天前"]);
    }

    #[test]
    fn numbers() {
        assert_eq!([Some(367_629), Some(400_000), Some(9_999), None].map(wan), ["36.8万", "40万", "不到1万", "--"]);
    }

    #[test]
    fn quota_tones() { assert_eq!([0, 5, 6, 20, 21, 100].map(quota_tone), [Tone::Bad, Tone::Bad, Tone::Warn, Tone::Warn, Tone::Plain, Tone::Plain]); }

    #[test]
    fn rings() {
        let r = |used, limit, just_compacted, auto_off| ring(&Row { used, limit, just_compacted, auto_off, ..crate::demo::base() });
        let full = |u| r(Some(u), Some(400_000), false, false);
        let a = full(120_000);
        assert_eq!((a.kind, a.tone, a.text.as_str(), a.tip.as_str()), (RingKind::Arc, Tone::Plain, "12万 / 40万", "已用 30%"));
        assert_eq!([320_000, 319_999, 380_000].map(|u| full(u).tone), [Tone::Warn, Tone::Plain, Tone::Bad]);
        let see = |x: Ring| (x.kind, x.text, x.tip);
        assert_eq!(see(r(None, Some(400_000), true, false)), (RingKind::Base, "已压缩 / 40万".into(), "已压缩，等待新回复".into()));
        assert_eq!(see(r(Some(367_000), None, false, false)), (RingKind::Unknown, "36.7万 / --".into(), "无法获取".into()));
        assert_eq!(see(r(None, Some(400_000), false, false)), (RingKind::Unknown, "-- / 40万".into(), "无法获取".into()));
        assert_eq!(r(Some(500_000), Some(1_000_000), false, true).text, "50万 / 100万 不自动压缩");
    }
}
