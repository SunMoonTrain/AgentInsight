import { defineConfig } from 'vitest/config';
// dev/ 里的假数据页只在开发服务器上能打开，不会打进正式界面
export default defineConfig({ clearScreen: false, server: { port: 1437, strictPort: true }, build: { target: 'es2022' }, test: { include: ['src/**/*.test.ts'] } });
