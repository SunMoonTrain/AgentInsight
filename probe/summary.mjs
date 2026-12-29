// 把事件日志压成一行一条，方便看时间线。用法：node probe/summary.mjs [会话前缀] [从第几条开始]
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
const dir = path.join(path.dirname(fileURLToPath(import.meta.url)), '.local');
const [sid = '', from = 0] = process.argv.slice(2);
const skip = new Set(['session_id', 'transcript_path', 'cwd', 'scratchpad_dir', 'hook_event_name', 'effort', 'tool_response', 'agent_transcript_path', 'mcp_server', 'permission_suggestions']);
fs.readFileSync(path.join(dir, 'events.jsonl'), 'utf8').trim().split('\n').forEach((l, i) => {
  if (i < Number(from)) return;
  const { at, via, body: b } = JSON.parse(l);
  if (!(b.session_id ?? '').startsWith(sid)) return;
  const rest = Object.entries(b).filter(([k]) => !skip.has(k)).map(([k, v]) => {
    const s = typeof v === 'string' ? v : JSON.stringify(v);
    return `${k}=${s.replace(/\s+/g, ' ').slice(0, 160)}`;
  });
  console.log(i, new Date(at).toLocaleTimeString('zh-CN', { hour12: false }) + '.' + String(at % 1000).padStart(3, '0'), (b.session_id ?? '').slice(0, 8), via.split('/').pop(), rest.join(' | '));
});
