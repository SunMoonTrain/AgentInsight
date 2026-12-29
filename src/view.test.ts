import { expect, test } from 'vitest';
import { ago, clock, moment, quota, ring, step, wan } from './view';

test('时间', () => {
  expect(clock(0)).toBe('0:00');
  expect(clock(65_900)).toBe('1:05');
  expect(clock(3_723_000)).toBe('1:02:03');
  expect(step(12_400)).toBe('12 秒');
  expect(step(185_000)).toBe('3 分 05 秒');
});

test('状态变更时刻', () => {
  const now = new Date(2026, 11, 29, 0, 30).getTime();
  expect(moment(new Date(2026, 11, 29, 0, 5).getTime(), now)).toBe('00:05');
  expect(moment(new Date(2026, 11, 28, 23, 50).getTime(), now)).toBe('昨天 23:50');
});

test('多久以前', () => {
  const [m, h] = [60_000, 3_600_000];
  const got = [0, m - 1, m, 59 * m, h, 24 * h - 1, 24 * h, 73 * h].map((d) => ago(0, d));
  expect(got).toEqual(['刚刚', '刚刚', '1 分钟前', '59 分钟前', '1 小时前', '23 小时前', '1 天前', '3 天前']);
});

test('额度', () => {
  const now = new Date(2026, 11, 29, 22, 0).getTime(); // 周二
  const at = (d: number, h: number, m = 0) => new Date(2026, 11, d, h, m).getTime();
  expect(quota({ left: 58, reset: at(29, 23, 30) }, now)).toBe('剩 58%，23:30 重置');
  expect(quota({ left: 58, reset: at(30, 1, 5) }, now)).toBe('剩 58%，01:05 重置'); // 5 小时的额度跨过零点仍写时刻
  expect(quota({ left: 41, reset: at(31, 9) }, now)).toBe('剩 41%，周四重置');
  expect(quota(null, now)).toBe('无法获取');
});

test('以万为单位', () => {
  expect(wan(367_629)).toBe('36.8万');
  expect(wan(400_000)).toBe('40万');
  expect(wan(9_999)).toBe('不到1万');
  expect(wan(null)).toBe('--');
});

test('圆环', () => {
  const r = (used: number | null, limit: number | null, justCompacted = false, autoOff = false) => ring({ used, limit, justCompacted, autoOff });
  expect(r(120_000, 400_000)).toMatchObject({ kind: 'arc', tone: '', text: '12万 / 40万', tip: '已用 30%' });
  expect(r(320_000, 400_000).tone).toBe('warn');
  expect(r(319_999, 400_000).tone).toBe('');
  expect(r(380_000, 400_000).tone).toBe('bad');
  expect(r(null, 400_000, true)).toMatchObject({ kind: 'base', text: '已压缩 / 40万' });
  expect(r(367_000, null)).toMatchObject({ kind: 'unknown', text: '36.7万 / --', tip: '无法获取' });
  expect(r(null, 400_000)).toMatchObject({ kind: 'unknown', text: '-- / 40万' });
  expect(r(500_000, 1_000_000, false, true).text).toBe('50万 / 100万 不自动压缩');
});
