// 假数据，只用来截图。?case=30|85|97|compact|unknown|all
import { Board, type Row } from '../src/view';

const now = Date.now();
const base: Row = {
  id: 'x', title: '优化图片加载速度', project: 'web-shop', status: 'running', line: '正在修改 CharacterShadow.shader', tone: null,
  stepSince: now - 24_000, stepMin: 10_000, clockFrom: now - 754_000, elapsed: 754_000, changedAt: null, used: 120_000, limit: 400_000, justCompacted: false, autoOff: false,
};
const cases: Record<string, Partial<Row>> = {
  '30': { used: 120_000 }, '85': { used: 340_000 }, '97': { used: 388_000 },
  compact: { used: null, justCompacted: true, line: '思考中', stepSince: null }, unknown: { used: 367_000, limit: null },
};
const all: Row[] = [
  { ...base, id: 'a', status: 'waiting', title: '给导出功能加进度条', project: 'photo-app', line: '颜色选哪个？（共 2 个问题）（另有 1 项）', stepSince: null, clockFrom: now - 95_000, changedAt: now - 95_000, used: 340_000 },
  { ...base, id: 'b' },
  { ...base, id: 'c', title: '一个特别长的标题看看怎么截断', project: 'my-repo', line: '后台运行中：编译整个工作区并运行所有对照测试', stepSince: now - 1_265_000, stepMin: 0, clockFrom: now - 5_025_000, used: 388_000 },
  { ...base, id: 'd', status: 'done', title: '项目进度', project: 'docs-site', line: '已提交到本地 main，还没推送。', stepSince: null, clockFrom: null, elapsed: 336_000, changedAt: now - 1_500_000, limit: null },
  { ...base, id: 'e', status: 'done', title: '重构登录流程', line: '已手动中断', tone: 'cut', stepSince: null, clockFrom: null, elapsed: 98_000, changedAt: now - 86_400_000 },
  { ...base, id: 'f', title: '升级依赖', line: '已中断，后台运行中', tone: 'cut', stepSince: now - 65_000, stepMin: 0 },
  { ...base, id: 'g', title: '修复首页闪烁', project: 'api-server', line: '长时间无活动', tone: 'quiet', stepSince: null },
];
const key = new URLSearchParams(location.search).get('case') ?? 'all';
const n = Number(new URLSearchParams(location.search).get('n') ?? 0);
const rows = n ? Array.from({ length: n }, (_, i) => ({ ...base, id: `r${i}`, title: `会话 ${i + 1}` })) : key === 'all' ? all : [{ ...base, ...cases[key] }];
const board = new Board(document.getElementById('app')!, () => {});
board.update({ rows, error: null });
setInterval(() => board.tick(), 1000);
// ?finish=1：1 秒后第一行从「工作中」变「已完成」，看打勾动画
if (new URLSearchParams(location.search).has('finish')) setTimeout(() => board.update({ rows: rows.map((r) => ({ ...r, status: 'done', line: '做好了。', clockFrom: null })), error: null }), 1000);
