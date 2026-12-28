# FluxTerm 0.7.0

面向 GPU 算子开发、推理服务部署和 AI Infra 的 macOS 原生终端。Rust、GPUI、Alacritty、Tokio、系统 OpenSSH。应用不使用浏览器或本机 Web 服务。

## 安装与运行

在 Actions 里下载成功构建的 FluxTerm-0.7.0-macOS，解压，打开 DMG，将 FluxTerm 拖到应用程序。支持 macOS 13+，Intel 与 Apple Silicon 通用。仅本地临时签名，尚未做 Apple Developer ID 签名或公证。请遵守设备安全设置。

## SSH

每个标签都有 ×，关闭最后一个会退出应用。SSH 面板右上角的 × 只取消新建连接。每次打开面板会从 ~/.ssh/config 及常见 Include 路径读取明确的 Host 别名，可搜索后点击主机直接连接。通配符规则、否定模式不会列为主机，条件配置以系统 OpenSSH 的实际解析为准。

按 ⌘T 或点击 + SSH，输入别名、user@host、user@host:2222 或 ssh -p 2222 user@host 后回车。IPv6 带端口时用 user@[::1]:2222。跳板机、私钥等沿用 ~/.ssh/config。请在终端内核验主机指纹和完成登录。不要在地址栏粘贴密码。

监控、同目标分屏和容器入口通过私有 OpenSSH 控制套接字复用已认证连接。登录前面板等待连接，连接中断后按 ⌘R 重试。主连接在最后一条通道关闭后可保留约 10 秒。要求目标允许复用会话、执行 sh -s。仅在标签级别切换监控主机，终端内手动 ssh 不改变侧栏目标。监控不存储密码。

## 操作

| 功能 | 快捷键 |
|---|---|
| 本地 / 远程 | ⌘N / ⌘T |
| 同主机分屏 / 切换单双栏 | ⌘D / ⌘S |
| 聚焦、关闭标签 | ⌘1–9、⌘W |
| 拖选复制、粘贴 | ⌘C、⌘V |
| 监控显示、暂停、重试 | ⌘B、⌘P、⌘R |

窗口宽度超过 780 点时显示数字侧栏。每轮完成后等待约 10 秒，只保留最新快照。窗口失焦、面板隐藏或暂停时取消采集。NVIDIA 依赖目标的 nvidia-smi，AMD 优先用 Linux sysfs。未读到的指标显示为横线。容器入口需要目标用户可访问 Docker 或 Podman，容器中有 sh。容器 CPU 的 100% 约等于一个逻辑核。

## 开发

- macOS SDK、Rust 1.91.1。用 cargo run --locked 启动。bash build-mac.command 构建并校验通用镜像。
- src/main.rs 管理窗口、可见行缓存、侧栏。src/ime.rs 接入系统输入法，组合文本留在界面，确认后发往 PTY。
- src/lib.rs 用后台线程读取和解析 PTY。src/ssh.rs 解析地址并管理控制目录。src/monitor.rs 和内嵌 probe.sh 负责采集和格式化。
- 核心测试用 cargo test --locked --no-default-features --lib。macOS 上 cargo test --locked --bin fluxterm 覆盖输入法组合范围。sh tests/smoke.sh 使用模拟硬件输出。
- Linux 上 sh tests/ssh.sh 需要 Python 3、OpenSSH 和 util-linux。测试只监听回环地址，使用临时密钥，以远端 script 提供交互终端。完成认证后移走测试私钥，再验证监控能通过已有连接读取远端信息。生产代码使用 ssh -tt。

## 容器管理

右栏按容器展示运行状态、CPU、内存用量及占限额比例。运行中的容器排在前面。展开「管理」，运行中的容器可停止、重启、强制终止，已退出或已创建的容器可启动。暂停和其他过渡状态仅显示。每次操作需要点击确认，Esc 取消。强制终止使用 kill，可能丢失未保存的进度。没有删除、提权或自动重试。操作前会按完整 ID 校验名称和状态，完成后刷新。远端操作要求当前 SSH 复用通道有效。登录用户须有相应引擎权限。

Linux 上使用 nvidia-smi 的计算进程显存与 /proc 中的 cgroup 全长容器 ID 匹配，按 GPU 汇总。显示的是可归属的进程显存，不代表 SM 利用率。权限受限、MIG、MPS 或引擎和采集器不在同一主机等情况可能漏计。横线表示没有可归属的数据。容器内存百分比以引擎返回值为准。
