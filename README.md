<div align="center">
  <img src="icons/128x128.png" width="88" alt="AgentInsight 图标" />
  <h1>AgentInsight</h1>
  <p>Windows 桌面悬浮窗，不用点进会话，就知道每个 Claude Code 会话在干什么。</p>
</div>

| 深色 | 浅色 |
|---|---|
| <img src="docs/images/dark.png" width="430" alt="深色界面：六个会话，分别是等待处理、工作中、后台运行中、待回答、已手动中断和已完成" /> | <img src="docs/images/light.png" width="430" alt="浅色界面，内容相同" /> |

<sub>图中是演示数据。</sub>

## 能看到什么

- **三种状态**，要你处理的永远排在最上面。
- **现在在做什么**：正在跑的命令、正在改的文件、后台任务，超过 10 秒的步骤会显示用时。
- **用了多久**：这一轮的总用时，不含等你的时间。
- **上下文用量**：离自动压缩还有多远。
- **额度还剩多少**：5 小时和 7 天的，显示在顶部。
- **是谁派出来的**：由别的对话派出的子对话，标题旁边写「↳ 父对话标题」。

| 状态 | 什么时候 | 第二行显示 |
|---|---|---|
| 🔵 等待处理 | 请求权限、弹窗提问、等你批准计划、因报错停下 | 问题原文、要批准的事，或报错原因 |
| 🟠 工作中 | 正在干活，或主 agent 停了但后台任务还没完 | 当前步骤 |
| 🟢 已完成 | 停下了，也没有后台任务 | 最后一条回复的第一句；有没回答的问题就显示问题 |

上下文到 80% 变橙，95% 变红。刚压缩完只留底圈，读不到上限时是虚线：

<img src="docs/images/context.png" width="596" alt="上下文圆环的五种样子：30%、85%、97%、已压缩、读不到上限" />

窗口始终置顶，可以拖动，拖左右边缘能调整宽度，更新时不抢焦点，跟随系统深浅色。点一行，直接在 Claude 桌面应用里打开那个会话；右键一行可以「标记为已处理」或「标记为已完成」；会话干完或等你处理时各响一种提示音，窗口隐藏时也响，不想要就在托盘菜单里关掉「提示音」；托盘菜单里还可以隐藏、设置开机启动和退出。

## 安装

需要 Windows 10 或 11，以及 Claude 桌面应用里的 Code 会话。在 Claude Code 2.1.358 上测试过；终端里的会话没有专门测试。

从 [Releases](https://github.com/SunMoonTrain/AgentInsight/releases/latest) 下载 `AgentInsight_x.y.z_x64-setup.exe` 并运行。安装包没有代码签名，Windows 可能会提示「未知发布者」。

第一次启动时，它会在 `~/.claude/settings.json` 里加上自己的 hooks，改之前先备份，你原有的设置不动。已经打开的会话几秒内就会开始显示。

### 卸载

在 Windows 设置里卸载即可，会先移除 hooks，再删程序和数据。只想移除 hooks：

```powershell
& "$env:LOCALAPPDATA\AgentInsight\agentinsight.exe" --remove-hooks
```

## 隐私

- 会话内容只留在本机，不上传，也不调用任何 AI。
- 只监听 `127.0.0.1`，请求要带随机口令。
- hooks 只旁观，不会批准、拒绝或修改 agent 的任何操作。悬浮窗没开时，Claude Code 照常工作。
- 不读取登录凭证、令牌和 cookie。

它会读取 `~/.claude` 下的会话记录、设置和会话登记文件，以及桌面应用数据目录里的 `plan-usage-history.json`（只有用量百分比），那个目录里的其他文件一概不读。配置、状态和备份存在 `%APPDATA%\AgentInsight\`。

## 已知限制

- **额度大约 15 分钟更新一次**，也不显示重置时间：数字来自桌面应用自己记的用量文件，它就是这样记的。文件里没有的那项不显示；超过 1 小时没更新就整行隐藏，托盘菜单里写「额度：无法获取」。
- **有些模型的上下文上限显示「--」**：没有单独设置过自动压缩上限时，读不到就不猜。
- **「已完成」会晚几秒**：Claude Code 写完最后一句后，过几秒才发出停下事件。
- **悬浮窗没开时**，每次用工具，会话记录里会多两行 hook 连不上的提示，不影响使用。
- 会话登记文件、用量文件和打开会话的链接都没有公开文档，Claude Code 更新后可能需要跟着调整。
- 目前只支持 Claude Code。

开发服务器这类不会自己结束的后台命令，不算「工作中」。识别名单在 `%APPDATA%\AgentInsight\config.json` 里，可以自己改，重启后生效。

## 开发

先装好 [Rust](https://rustup.rs/)：

```powershell
git clone https://github.com/SunMoonTrain/AgentInsight.git
cd AgentInsight
cargo run    # 运行
cargo test   # 测试
```

打包用 Git Bash 运行 `sh dev/release.sh`，安装包生成在 `target/release/bundle/nsis/`。这一步要用到 [Node.js](https://nodejs.org/)，因为借用了 Tauri 的打包器；程序本身不依赖它。

全部用 Rust 写成，界面用 [GPUI](https://github.com/longbridge/gpui-kit)，常驻约 20 MB 内存。`cargo run -- --demo all` 可以用演示数据看界面。

- [设计方案](docs/设计方案.md)：每种情况该怎么显示
- [技术方案](docs/技术方案.md)：代码结构和实现要点
- [探路结论](docs/探路结论.md)：各种状态实际对应哪些 hooks 事件

## 许可

[MIT](LICENSE)

提示音用 [VCSL](https://github.com/sgossner/VCSL) 的颤音琴录音混成（CC0）。

本项目是个人作品，与 Anthropic 无关。
