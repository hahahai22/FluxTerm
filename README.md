# FluxTerm 0.5 · macOS 原生终端

当前主线使用 Rust 2024、GPUI 0.2.2、alacritty_terminal 0.25.1、portable-pty、Tokio 和系统 OpenSSH。GPUI 在 macOS 上使用 Metal。窗口直接连接 PTY，应用不启动 HTTP 或 WebSocket 服务。Codex、Claude Code、OpenCode 等作为普通 CLI 在现有环境运行。

## 构建与安装

本仓库是源代码。项目目标为 macOS 13 及以上。构建机需要 Apple 开发工具及 macOS SDK、rustup 和 Rust 1.91.1。首次构建下载锁定的依赖。GPUI 启用 runtime_shaders。构建用的 Rust 和 Apple 开发工具不属于安装后运行依赖。

- 开发运行用 `cargo run --locked`，或用 `cargo run --locked -- gpu01` 连接已有 SSH 别名。
- 在 Mac 上运行 `bash build-mac.command` 会构建两种架构，用 lipo 合并、临时签名并校验镜像。产物为 dist/FluxTerm-0.5.dmg。重复运行会覆盖同名产物。
- 也可将此目录的内容作为仓库根目录，保留 .github/workflows/macos.yml。在 GitHub Actions 运行 FluxTerm macOS，成功后从构建产物中取得 DMG。工作流只上传至该仓库的 Actions 构建产物，没有发布步骤。
- 打开生成的 DMG 后，将 FluxTerm 拖入 Applications。使用本地临时签名，未做 Developer ID 签名和 Apple 公证，系统可能拦截。请遵守设备安全设置。

## 操作

| 操作 | 快捷键 |
|---|---|
| 新开本地 Shell | ⌘N |
| 新 SSH 会话 | ⌘T，输入别名或 user@host 后按回车，Esc 取消 |
| 同主机独立分屏、切换单双栏 | ⌘D、⌘S |
| 切换标签、关闭非最后一个标签 | ⌘1 到 ⌘9、⌘W |
| 鼠标拖选后复制、粘贴 | ⌘C、⌘V |
| 显示监控、暂停采集、刷新或重连已结束的会话 | ⌘B、⌘P、⌘R |
| 退出 | ⌘Q |

点击容器旁的“进入”会打开独立 PTY，调用 docker 或 podman exec -it 启动 sh。容器需含有 sh。关闭标签直接结束会话，长任务请使用远端 tmux。终端不会自动恢复已断开的进程。

## 监控与性能

仅保留当前快照。前台窗口宽度超过 780 像素且面板可见时，采集结束后等待 10 秒再采集。窗口失焦、面板收起或暂停时取消采集。终端接收数据时通过有界通知唤醒 GPUI，空闲时无需固定帧率轮询。GPU 行展示利用率、显存百分比、功耗和温度。展开设备详情查看型号、容量、功耗上限、CPU 亲和性等。

监控目标为当前标签建立的本机或 SSH 主机。手动在 Shell 内二次 SSH 或进入容器不会改变监控主机。单独的 SSH 采集连接使用 BatchMode 和严格的主机密钥检查。首次交互登录核对主机指纹后，可用密钥或 SSH Agent 登录并刷新。端口、密钥与跳板机沿用 ~/.ssh/config。

Linux NVIDIA 需要 nvidia-smi，AMD 优先读取驱动 sysfs。部分其他工具输出在设备详情中。Mac 本机不提供 Apple GPU 专用统计。未读到的数值显示为横线。容器依赖目标机器已有的运行时与权限，CPU 百分比可以超过 100%。

## 代码和测试

- src/main.rs 包含 GPUI 窗口、标签、分屏、键盘、鼠标和侧栏。
- src/lib.rs 包含 PTY、终端状态、字符属性和选区。
- src/monitor.rs 包含 Tokio 采集任务、超时、取消和数据解析。
- probe.sh 随构建嵌入程序，远端无需另装采集服务。flux 是可选的独立命令行工具。
- macos 和 build-mac.command 用于包装 macOS 应用。

```sh
cargo fmt --check
cargo check --locked
cargo test --locked --no-default-features --lib
sh tests/smoke.sh
sh tests/ssh.sh
```

桌面目标为 macOS。Linux 可做源码检查和核心测试。最后一项是 Linux 回环 SSH 集成测试，依赖 sshd、ssh-keygen、Python 3 和 util-linux script，使用临时密钥与独立配置。该环境的 sshd 受限，测试包装器使用 ssh -T 和远端 script，发布代码使用 ssh -tt。GPU 与容器冒烟测试使用模拟命令。尚未完成 macOS 真机启动、实际加速卡和容器测试、中文输入法合成及复杂字符宽度适配。未提供实测性能对比。

## 免开发环境安装的发行检查

推送到专用分支 fluxterm-native-build 也会触发 macOS 构建。在打包前，macos/check-links.sh 用 otool 分别检查两个架构直接链接的动态库，只接受 /usr/lib 和 /System/Library。检查不涉及运行时启动的外部命令。应用内嵌监控脚本，使用系统 Shell 和 SSH。GPU 和容器信息来自被监控节点已有的驱动与运行时。构建成功后只需分发 DMG。
