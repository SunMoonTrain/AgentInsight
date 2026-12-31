//! 假数据：测试和截图用，正式版里没有。`cargo run -- --demo all|family|edge|30|85|97|compact|unknown|many|empty|finish|low [light] [tip]`
use crate::engine::View;
use crate::env::{now, Quota};
use crate::model::{Row, Status};

pub fn base() -> Row {
    let now = now();
    Row {
        id: "x".into(), title: "优化图片加载速度".into(), project: "web-shop".into(), parent: None, host: None, status: Status::Running, line: "正在修改 ImageLoader.ts".into(), tone: None,
        step_since: Some(now - 24_000), step_min: 10_000, clock_from: Some(now - 754_000), elapsed: 754_000, changed_at: None,
        used: Some(120_000), limit: Some(400_000), just_compacted: false, auto_off: false, order: 0,
    }
}

#[cfg_attr(test, allow(dead_code))]
pub fn view(case: &str) -> View {
    let now = now();
    let done = |id: &str, title: &str, project: &str, line: &str, tone, elapsed, ago, used| Row {
        id: id.into(), title: title.into(), project: project.into(), status: Status::Done, line: line.into(), tone, step_since: None, clock_from: None, elapsed, changed_at: Some(now - ago), used: Some(used), ..base()
    };
    let wait = |id: &str, title: &str, line: &str, used| Row {
        id: id.into(), title: title.into(), status: Status::Waiting, line: line.into(), step_since: None, clock_from: Some(now - 95_000), changed_at: Some(now - 95_000), used: Some(used), ..base()
    };
    let up = Some("优化图片加载速度".to_string());
    let rows = match case {
        "30" => vec![base()],
        "85" => vec![Row { used: Some(340_000), ..base() }],
        "97" => vec![Row { used: Some(388_000), ..base() }],
        "compact" => vec![Row { used: None, just_compacted: true, line: "思考中".into(), step_since: None, ..base() }],
        "unknown" => vec![Row { used: Some(367_000), limit: None, ..base() }],
        "many" => (0..11).map(|i| Row { id: format!("r{i}"), title: format!("会话 {}", i + 1), ..base() }).collect(),
        "family" => vec![
            Row { parent: up.clone(), ..wait("k2", "补上传接口的测试", "请求运行：跑上传接口的测试", 120_000) },
            Row { id: "k1".into(), title: "把旧图片批量转成 WebP".into(), parent: up, line: "正在修改 convert.ts".into(), ..base() },
            done("dad", "优化图片加载速度", "web-shop", "派出两个子对话，等它们做完再汇总。", None, 336_000, 300_000, 120_000),
            Row { parent: Some("一个同样特别特别长的父对话标题看看省略号".into()), ..done("far", "一个特别特别长的子对话标题用来看看会怎么截断显示", "web-shop", "已修好，测试全部通过。", None, 754_000, 4_000_000, 120_000) },
        ],
        "edge" => vec![
            Row { id: "a".into(), title: "一个特别特别长的会话标题用来看看会怎么截断显示还要更长一点才行".into(), project: "a-very-long-project-name".into(), ..base() },
            Row { id: "b".into(), line: "已中断，后台运行中".into(), tone: Some("cut"), step_since: Some(now - 65_000), step_min: 0, ..base() },
            Row { id: "c".into(), line: "长时间无活动".into(), tone: Some("quiet"), step_since: None, ..base() },
            Row { limit: None, ..done("d", "优化图片加载速度", "web-shop", "权限被拒绝，已停止", Some("cut"), 754_000, 86_400_000, 120_000) },
        ],
        "empty" => vec![],
        _ => vec![
            wait("a", "给导出功能加进度条", "进度条放在哪里？", 340_000),
            Row { id: "b".into(), ..base() },
            Row { id: "c".into(), title: "升级依赖并修复构建".into(), project: "api-server".into(), line: "后台运行中：跑全部测试".into(), step_since: Some(now - 1_265_000), step_min: 0, clock_from: Some(now - 5_025_000), used: Some(388_000), ..base() },
            done("d", "整理接口文档", "docs-site", "待回答：旧版接口要一起删掉吗？", Some("ask"), 336_000, 300_000, 87_000),
            done("e", "重构登录流程", "web-shop", "已手动中断", Some("cut"), 98_000, 1_500_000, 212_000),
            Row { parent: up, ..done("f", "修复首页闪烁", "web-shop", "已修好，测试全部通过。", None, 754_000, 4_000_000, 156_000) },
        ],
    };
    let error = (case == "empty").then(|| "无法写入 settings.json：这是一条用来看换行效果的很长的报错，拒绝访问，请检查文件权限后重启悬浮窗再试。".to_string());
    let quota = matches!(case, "family" | "all" | "quota").then_some(Quota { five: Some(58), seven: Some(41), at: now - 300_000 })
        .or((case == "low").then_some(Quota { five: Some(4), seven: Some(18), at: now }));
    View { rows, error, quota }
}
