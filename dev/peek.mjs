// 看悬浮窗存下来的状态（只读），每行一个会话
import fs from 'node:fs';
import path from 'node:path';
const f = path.join(process.env.APPDATA, 'AgentInsight', 'state.json');
const t = (x) => (x ? new Date(x).toLocaleTimeString('zh-CN', { hour12: false }) + '.' + String(x % 1000).padStart(3, '0') : '-');
for (const s of Object.values(JSON.parse(fs.readFileSync(f, 'utf8')).sessions)) {
  console.log((s.custom_title || s.registry_name || '').slice(0, 22), '|', s.id.slice(0, 8), 'main', s.main_running, '| tasks', Object.values(s.tasks).map((x) => `${x.kind}:${x.text}`), '| req', s.requests.map((r) => `${r.text}@${t(r.at)}`), '| wait', s.stop_wait && `${s.stop_wait[0]}@${t(s.stop_wait[1])}`, '| elapsed', (s.elapsed / 1000).toFixed(1), '| done', t(s.done_at), '| cut', s.cut, '| used', s.used, s.just_compacted);
  if (process.argv[2] && s.id.startsWith(process.argv[2])) for (const [at, w] of s.trace) console.log('   ', t(at), w);
}
