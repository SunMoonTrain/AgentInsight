// 假数据，只用来截图。?case=30|85|97|compact|unknown|all|edge
import { Board, type Row } from '../src/view';

const now = Date.now();
const base: Row = {
  id: 'x', title: '优化图片加载速度', project: 'web-shop', parent: null, status: 'running', line: '正在修改 ImageLoader.ts', tone: null,
  stepSince: now - 24_000, stepMin: 10_000, clockFrom: now - 754_000, elapsed: 754_000, changedAt: null, used: 120_000, limit: 400_000, justCompacted: false, autoOff: false,
};
const cases: Record<string, Partial<Row>> = {
  '30': { used: 120_000 }, '85': { used: 340_000 }, '97': { used: 388_000 },
  compact: { used: null, justCompacted: true, line: '思考中', stepSince: null }, unknown: { used: 367_000, limit: null },
};
const all: Row[] = [
  { ...base, id: 'a', status: 'waiting', title: '给导出功能加进度条', project: 'web-shop', line: '进度条放在哪里？', stepSince: null, clockFrom: now - 95_000, changedAt: now - 95_000, used: 340_000 },
  { ...base, id: 'b' },
  { ...base, id: 'c', title: '升级依赖并修复构建', project: 'api-server', line: '后台运行中：跑全部测试', stepSince: now - 1_265_000, stepMin: 0, clockFrom: now - 5_025_000, used: 388_000 },
  { ...base, id: 'd', status: 'done', title: '整理接口文档', project: 'docs-site', line: '待回答：旧版接口要一起删掉吗？', tone: 'ask', stepSince: null, clockFrom: null, elapsed: 336_000, changedAt: now - 300_000, used: 87_000 },
  { ...base, id: 'e', status: 'done', title: '重构登录流程', project: 'web-shop', line: '已手动中断', tone: 'cut', stepSince: null, clockFrom: null, elapsed: 98_000, changedAt: now - 1_500_000, used: 212_000 },
  { ...base, id: 'f', status: 'done', title: '修复首页闪烁', project: 'web-shop', parent: '优化图片加载速度', line: '已修好，测试全部通过。', stepSince: null, clockFrom: null, elapsed: 754_000, changedAt: now - 4_000_000, used: 156_000 },
];
// ?case=family：一个父对话派出两个子对话，再加一个父对话已经不在列表里的
const family: Row[] = [
  { ...base, id: 'k2', status: 'waiting', title: '补上传接口的测试', parent: '优化图片加载速度', line: '请求运行：跑上传接口的测试', stepSince: null, clockFrom: now - 95_000, changedAt: now - 95_000 },
  { ...base, id: 'k1', title: '把旧图片批量转成 WebP', parent: '优化图片加载速度', line: '正在修改 convert.ts' },
  { ...base, id: 'dad', status: 'done', line: '派出两个子对话，等它们做完再汇总。', stepSince: null, clockFrom: null, elapsed: 336_000, changedAt: now - 300_000 },
  { ...base, id: 'far', status: 'done', title: '一个特别特别长的子对话标题用来看看会怎么截断显示', parent: '一个同样特别特别长的父对话标题看看省略号', line: '已修好，测试全部通过。', stepSince: null, clockFrom: null, elapsed: 754_000, changedAt: now - 4_000_000 },
];
// ?case=edge：长标题、长时间无活动等边角情况
const edge: Row[] = [
  { ...base, id: 'a', title: '一个特别特别长的会话标题用来看看会怎么截断显示', project: 'a-very-long-project-name' },
  { ...base, id: 'b', line: '已中断，后台运行中', tone: 'cut', stepSince: now - 65_000, stepMin: 0 },
  { ...base, id: 'c', line: '长时间无活动', tone: 'quiet', stepSince: null },
  { ...base, id: 'd', status: 'done', line: '权限被拒绝，已停止', tone: 'cut', stepSince: null, clockFrom: null, changedAt: now - 86_400_000, limit: null },
];
const key = new URLSearchParams(location.search).get('case') ?? 'all';
const n = Number(new URLSearchParams(location.search).get('n') ?? 0);
const rows = n ? Array.from({ length: n }, (_, i) => ({ ...base, id: `r${i}`, title: `会话 ${i + 1}` })) : key === 'all' ? all : key === 'edge' ? edge : key === 'family' ? family : [{ ...base, ...cases[key] }];
const board = new Board(document.getElementById('app')!, () => {});
// ?quota=1：看拿到额度时的顶部一行；?quota=7：只有 7 天的
const quota = new URLSearchParams(location.search).has('quota') ? { five: new URLSearchParams(location.search).get('quota') === '7' ? null : 58, seven: 41, at: now - 300_000 } : null;
board.update({ rows, error: null, quota });
setInterval(() => board.tick(), 1000);
// ?finish=1：1 秒后第一行从「工作中」变「已完成」，看打勾动画
if (new URLSearchParams(location.search).has('finish')) setTimeout(() => board.update({ rows: rows.map((r) => ({ ...r, status: 'done', line: '做好了。', clockFrom: null })), error: null, quota }), 1000);
