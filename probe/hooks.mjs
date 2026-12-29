// 用法：node probe/hooks.mjs install | uninstall
// 只增删带有本探路标记（端口 + /probe/ 路径）的 hooks 和状态栏，其他设置不动。
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const local = path.join(path.dirname(fileURLToPath(import.meta.url)), '.local');
const file = path.join(os.homedir(), '.claude', 'settings.json');
const token = fs.readFileSync(path.join(local, 'token'), 'utf8').trim();
const base = `http://127.0.0.1:${process.env.PROBE_PORT || 47615}/probe/`;

const httpEvents = [
  'UserPromptSubmit', 'PreToolUse', 'PermissionRequest', 'PermissionDenied', 'PostToolUse', 'PostToolUseFailure',
  'Notification', 'SubagentStart', 'SubagentStop', 'Stop', 'StopFailure', 'Interrupt',
  'PreCompact', 'PostCompact', 'Elicitation', 'ElicitationResult', 'SessionEnd',
];
const commandEvents = ['SessionStart'];

// 任何失败都吞掉并返回 0，绝不返回 2
const curl = (name) =>
  `curl -s -m 2 -o /dev/null -H "X-Probe-Token: ${token}" --data-binary @- ${base}${name} >/dev/null 2>&1 || true`;
const mine = (h) => JSON.stringify(h).includes(base);

const raw = fs.readFileSync(file, 'utf8');
const s = JSON.parse(raw);
const strip = () => {
  for (const [ev, groups] of Object.entries(s.hooks ?? {})) {
    const left = groups.map((g) => ({ ...g, hooks: g.hooks.filter((h) => !mine(h)) })).filter((g) => g.hooks.length);
    if (left.length) s.hooks[ev] = left; else delete s.hooks[ev];
  }
  if (s.hooks && !Object.keys(s.hooks).length) delete s.hooks;
  if (s.statusLine && mine(s.statusLine)) delete s.statusLine;
};

const mode = process.argv[2];
if (mode === 'install') {
  const backup = path.join(local, `settings.backup.${Date.now()}.json`);
  fs.writeFileSync(backup, raw);
  strip();
  s.hooks ??= {};
  for (const ev of httpEvents)
    (s.hooks[ev] ??= []).push({ hooks: [{ type: 'http', url: base + ev, headers: { 'X-Probe-Token': token }, timeout: 2 }] });
  for (const ev of commandEvents)
    (s.hooks[ev] ??= []).push({ hooks: [{ type: 'command', command: curl(ev), timeout: 2 }] });
  if (!s.statusLine) s.statusLine = { type: 'command', command: curl('statusLine') };
  console.log('备份：' + backup);
} else if (mode === 'uninstall') strip();
else { console.error('install 或 uninstall'); process.exit(1); }

const tmp = file + '.probe-tmp';
fs.writeFileSync(tmp, JSON.stringify(s, null, 2) + (raw.endsWith('\n') ? '\n' : ''));
fs.renameSync(tmp, file);
console.log(mode + ' 完成');
