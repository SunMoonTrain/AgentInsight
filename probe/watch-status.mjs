// 每 200 毫秒看一次会话登记文件和 call-started 记录，只在变化时记一行。运行 15 分钟自动退出。
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
const out = path.join(path.dirname(fileURLToPath(import.meta.url)), '.local', 'status.jsonl');
const dir = path.join(os.homedir(), '.claude', 'sessions');
const last = new Map();
const pick = ['sessionId', 'name', 'status', 'waitingFor', 'statusUpdatedAt', 'promptedAt'];
const tick = () => {
  const files = fs.readdirSync(dir).filter((f) => f.endsWith('.json'));
  for (const f of files) {
    try {
      const d = JSON.parse(fs.readFileSync(path.join(dir, f), 'utf8'));
      const extra = Object.keys(d).filter((k) => !/pid|cwd|started|proc|version|peer|kind|entry|host|asks|messaging|name|session|updated/i.test(k));
      const s = JSON.stringify(Object.fromEntries([...new Set([...pick, ...extra])].filter((k) => k in d).map((k) => [k, d[k]])));
      if (last.get(f) !== s) { last.set(f, s); fs.appendFileSync(out, JSON.stringify({ at: Date.now(), file: f, ...JSON.parse(s) }) + '\n'); }
    } catch { /* 正在写入，下次再读 */ }
  }
  for (const f of last.keys()) if (!files.includes(f)) { last.delete(f); fs.appendFileSync(out, JSON.stringify({ at: Date.now(), file: f, gone: true }) + '\n'); }
};
setInterval(tick, 200);
setTimeout(() => process.exit(0), 15 * 60e3);
