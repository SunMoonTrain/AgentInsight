// 纯显示：给一份数据，更新界面。不碰 Tauri，假数据页也用它。
export type Status = 'waiting' | 'running' | 'done';
export interface Row {
  id: string; title: string; project: string; parent: string | null; status: Status; line: string; tone: 'cut' | 'quiet' | 'ask' | null;
  stepSince: number | null; stepMin: number; clockFrom: number | null; elapsed: number; changedAt: number | null;
  used: number | null; limit: number | null; justCompacted: boolean; autoOff: boolean;
}
/** 还剩百分之几、什么时候重置 */
export interface Quota { left: number; reset: number }
export interface View { rows: Row[]; error: string | null; quota: { five: Quota | null; seven: Quota | null } | null }

const LABEL: Record<Status, string> = { waiting: '等待处理', running: '工作中', done: '已完成' };
const two = (n: number) => String(n).padStart(2, '0');

export function clock(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  const [h, m] = [Math.floor(s / 3600), Math.floor(s / 60) % 60];
  return h ? `${h}:${two(m)}:${two(s % 60)}` : `${m}:${two(s % 60)}`;
}

/** 状态变更的时刻；不是今天就写明 */
export function moment(at: number, now: number): string {
  const [a, n] = [new Date(at), new Date(now)];
  const t = `${two(a.getHours())}:${two(a.getMinutes())}`;
  return a.toDateString() === n.toDateString() ? t : a.toDateString() === new Date(now - 86_400_000).toDateString() ? `昨天 ${t}` : `${a.getMonth() + 1}/${a.getDate()} ${t}`;
}

/** 今天重置写时刻，之后写周几 */
export function quota(q: Quota | null, now: number): string {
  if (!q) return '无法获取';
  const d = new Date(q.reset);
  const near = d.toDateString() === new Date(now).toDateString() || q.reset - now < 5 * 3_600_000;
  return `剩 ${q.left}%，${near ? `${two(d.getHours())}:${two(d.getMinutes())} ` : `周${'日一二三四五六'[d.getDay()]}`}重置`;
}

/** 多久以前结束的 */
export function ago(at: number, now: number): string {
  const m = Math.floor(Math.max(0, now - at) / 60_000);
  if (m < 1) return '刚刚';
  if (m < 60) return `${m} 分钟前`;
  return m < 1440 ? `${Math.floor(m / 60)} 小时前` : `${Math.floor(m / 1440)} 天前`;
}

export function step(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return `${s} 秒`;
  if (s < 3600) return `${Math.floor(s / 60)} 分 ${two(s % 60)} 秒`;
  return `${Math.floor(s / 3600)} 小时 ${two(Math.floor(s / 60) % 60)} 分`;
}

export function wan(n: number | null): string {
  if (n === null) return '--';
  if (n < 10_000) return '不到1万';
  return `${(n / 10_000).toFixed(1).replace(/\.0$/, '')}万`;
}

export interface Ring { kind: 'arc' | 'base' | 'unknown'; pct: number; tone: '' | 'warn' | 'bad'; text: string; tip: string }
export function ring(r: Pick<Row, 'used' | 'limit' | 'justCompacted' | 'autoOff'>): Ring {
  const text = `${r.justCompacted ? '已压缩' : wan(r.used)} / ${wan(r.limit)}${r.autoOff ? ' 不自动压缩' : ''}`;
  if (r.limit === null || (r.used === null && !r.justCompacted)) return { kind: 'unknown', pct: 0, tone: '', text, tip: '无法获取' };
  if (r.justCompacted || r.used === null) return { kind: 'base', pct: 0, tone: '', text, tip: '已压缩，等待新回复' };
  const pct = (r.used / r.limit) * 100;
  return { kind: 'arc', pct, tone: pct >= 95 ? 'bad' : pct >= 80 ? 'warn' : '', text, tip: `已用 ${Math.floor(pct)}%` };
}

const C = 2 * Math.PI * 6; // 直径 14、线宽 2，半径按线的中心算
const ROW_HTML = `
  <div class="l1"><span class="title"></span><span class="project"></span><span class="at"></span><time></time></div>
  <div class="l2"><span class="line"></span><span class="step"></span><span class="ctx">
    <svg class="ring" viewBox="0 0 14 14" width="14" height="14"><circle class="base" cx="7" cy="7" r="6"/><circle class="arc" cx="7" cy="7" r="6" transform="rotate(-90 7 7)"/></svg>
    <span class="num"></span></span><span class="status"><svg class="mark" viewBox="0 0 16 16" width="16" height="16">
      <g class="m-done"><circle cx="8" cy="8" r="6.2" pathLength="1"/><path d="M5 8.3 7.2 10.5 11.2 5.9" pathLength="1"/></g>
    </svg><i class="m-run"><b></b><b></b><b></b></i><i class="m-wait"><b></b><b></b></i><span class="label"></span></span></div>`;

function set(el: Element, text: string) { if (el.textContent !== text) el.textContent = text; }
function tip(el: Element, text: string) { if (el.getAttribute('title') !== text) el.setAttribute('title', text); }

export class Board {
  private rows = new Map<string, { el: HTMLElement; data: Row }>();
  private list: HTMLElement;
  private empty: HTMLElement;
  private error: HTMLElement;
  private head: HTMLElement;

  constructor(root: HTMLElement, onMenu: (id: string) => void) {
    root.innerHTML = `<header hidden><span>5 小时 <b></b></span><span>7 天 <b></b></span></header><main></main><p class="empty">暂无会话</p><p class="error" hidden></p>`;
    this.list = root.querySelector('main')!;
    this.head = root.querySelector('header')!;
    this.empty = root.querySelector('.empty')!;
    this.error = root.querySelector('.error')!;
    root.addEventListener('contextmenu', (e) => {
      e.preventDefault();
      const id = (e.target as Element).closest<HTMLElement>('.row')?.dataset.id;
      if (id) onMenu(id);
    });
  }

  update(v: View) {
    const ids = new Set(v.rows.map((r) => r.id));
    for (const [id, r] of this.rows) if (!ids.has(id)) { r.el.remove(); this.rows.delete(id); }
    v.rows.forEach((data, i) => {
      let r = this.rows.get(data.id);
      if (!r) {
        const el = document.createElement('section');
        el.innerHTML = ROW_HTML;
        el.dataset.id = data.id;
        r = { el, data };
        this.rows.set(data.id, r);
      }
      r.data = data;
      // 顺序没变就不动，免得滚动位置和悬停跳掉
      if (this.list.children[i] !== r.el) this.list.insertBefore(r.el, this.list.children[i] ?? null);
      this.paint(r.el, data);
    });
    this.head.hidden = !v.quota;
    if (v.quota) {
      const [five, seven] = this.head.querySelectorAll('b');
      set(five, quota(v.quota.five, Date.now()));
      set(seven, quota(v.quota.seven, Date.now()));
    }
    this.empty.hidden = v.rows.length > 0;
    this.error.hidden = !v.error;
    set(this.error, v.error ?? '');
    this.tick();
  }

  private paint(el: HTMLElement, d: Row) {
    const q = (s: string) => el.querySelector(s)!;
    // 刚变成「已完成」时打勾动画放一次；换位置、刷新都不重放
    if (el.classList.contains('running') && d.status === 'done') {
      el.classList.add('just');
      setTimeout(() => el.classList.remove('just'), 1200);
    }
    for (const s of ['waiting', 'running', 'done'] as const) el.classList.toggle(s, s === d.status);
    el.classList.add('row');
    set(q('.title'), d.title); tip(q('.title'), d.title);
    const from = q('.project');
    from.classList.toggle('parent', d.parent !== null);
    set(from, d.parent === null ? d.project : `↳ ${d.parent}`);
    tip(from, d.parent === null ? d.project : `父对话：${d.parent}\n项目：${d.project}`);
    set(q('.line'), d.line); tip(q('.line'), d.line);
    q('.line').className = `line ${d.tone ?? ''}`;
    set(q('.label'), LABEL[d.status]);
    const r = ring(d);
    const ctx = q('.ctx');
    ctx.className = `ctx ${r.kind} ${r.tone}`;
    tip(ctx, r.tip);
    set(q('.num'), r.text);
    const arc = q('.arc') as SVGCircleElement;
    arc.style.strokeDasharray = `${C}`;
    arc.style.strokeDashoffset = `${C * (1 - Math.min(r.pct, 100) / 100)}`;
  }

  tick(now = Date.now()) {
    for (const { el, data: d } of this.rows.values()) {
      set(el.querySelector('time')!, clock(d.clockFrom === null ? d.elapsed : now - d.clockFrom));
      const at = el.querySelector('.at')!;
      set(at, d.changedAt === null ? '' : d.status === 'waiting' ? `${moment(d.changedAt, now)} 起` : ago(d.changedAt, now));
      if (d.changedAt !== null) tip(at, `${new Date(d.changedAt).toLocaleTimeString('zh-CN', { hour12: false })} 变更为「${LABEL[d.status]}」`);
      const used = d.stepSince === null ? -1 : now - d.stepSince;
      set(el.querySelector('.step')!, d.stepSince !== null && used >= d.stepMin ? step(used) : '');
    }
  }
}
