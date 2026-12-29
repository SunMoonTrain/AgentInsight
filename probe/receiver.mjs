// 探路用的最小接收程序：只监听 127.0.0.1，校验口令，把收到的事件逐行写进本地文件，永远回空的 200。
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { fileURLToPath } from 'node:url';

const dir = path.join(path.dirname(fileURLToPath(import.meta.url)), '.local');
fs.mkdirSync(dir, { recursive: true });
const tokenFile = path.join(dir, 'token');
if (!fs.existsSync(tokenFile)) fs.writeFileSync(tokenFile, crypto.randomBytes(24).toString('hex'));
const token = fs.readFileSync(tokenFile, 'utf8').trim();
const port = Number(process.env.PROBE_PORT || 47615);
const log = path.join(dir, 'events.jsonl');

// 长字符串截短，日志里只留够判断结构的内容
const trim = (v) =>
  typeof v === 'string' ? (v.length > 300 ? v.slice(0, 300) + `…(${v.length})` : v)
  : Array.isArray(v) ? v.map(trim)
  : v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, trim(x)]))
  : v;

http.createServer((req, res) => {
  const got = Buffer.from(String(req.headers['x-probe-token'] || ''));
  const want = Buffer.from(token);
  if (got.length !== want.length || !crypto.timingSafeEqual(got, want)) {
    res.writeHead(403).end();
    return;
  }
  const chunks = [];
  req.on('data', (c) => chunks.push(c));
  req.on('end', () => {
    res.writeHead(200).end();
    const raw = Buffer.concat(chunks).toString('utf8');
    let body;
    try { body = trim(JSON.parse(raw)); } catch { body = { unparsed: raw.slice(0, 300) }; }
    fs.appendFileSync(log, JSON.stringify({ at: Date.now(), via: req.url, body }) + '\n');
  });
}).listen(port, '127.0.0.1', () => console.log(`listening 127.0.0.1:${port}`));
