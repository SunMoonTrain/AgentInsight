import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Board, type View } from './view';

const root = document.getElementById('app')!;
const board = new Board(root, (id) => void invoke('row_menu', { id }));
const show = (json: string) => board.update(JSON.parse(json) as View);

// 高度跟着内容走；超过 8 行由样式里的最大高度截住，出现滚动
let height = 0;
new ResizeObserver(() => {
  const h = Math.ceil(root.getBoundingClientRect().height);
  // 拖左右边缘时只有宽度在变，不用重设窗口
  if (h !== height) void invoke('fit', { height: (height = h) });
}).observe(root);

root.addEventListener('mousedown', (e) => {
  const main = root.querySelector('main')!;
  const onScrollbar = main.contains(e.target as Node) && e.clientX >= main.clientWidth && main.scrollHeight > main.clientHeight;
  if (e.button === 0 && !onScrollbar) void getCurrentWindow().startDragging();
});

const beat = () => {
  board.tick();
  setTimeout(beat, 1000 - (Date.now() % 1000) + 5);
};

await listen<string>('view', (e) => show(e.payload));
show(await invoke<string>('view'));
beat();
