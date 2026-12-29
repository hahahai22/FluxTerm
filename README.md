# FluxTerm 0.12.0

面向 GPU 算子开发、推理服务部署和 AI Infra 的跨平台原生终端。Rust、GPUI、Alacritty、Tokio、系统 OpenSSH。应用不使用浏览器或本机 Web 服务。

## 主题与配色

点击右上角的「主题」，或按 ⌘Y（Windows / Linux 使用 Ctrl+Shift+Y）。内置深海、暮紫、松林、琥珀、纸白和晨雾。使用左右方向键预览，Esc 取消，回车保存。

点击颜色字段，输入或粘贴 #RRGGBB，也可点击快捷色。可修改背景、正文、强调色、光标和 8 个 ANSI 基础色。跨深浅模式更换背景会同步切换基础配色，建议先选背景。应用程序输出的真彩色保持原样。

主题应用于全部标签和分屏，保存在本机 ~/.fluxterm/theme，切换内置方案会保留最近一套自定义配色。配置无效时恢复深海。无需安装插件。

## 安装与运行

从 [GitHub Releases](https://github.com/hahahai22/FluxTerm/releases/latest) 的 Assets 下载对应系统文件。无需安装 Rust。校验文件为 SHA256SUMS.txt。

- macOS 13+ 使用通用 DMG，拖到应用程序。支持 Intel 和 Apple Silicon。仅临时签名，尚未通过 Apple 公证。
- Windows 10 22H2 或 11 x64 使用 EXE 或解压 ZIP，运行 FluxTerm.exe。未签名。使用系统 PowerShell、ConPTY 和 OpenSSH 客户端。本机监控支持 CPU、内存、NVIDIA 和容器。SSH 服务器可使用完整的 Linux 采集脚本。
- Linux x86_64 支持 X11 和 Wayland。Ubuntu 22.04 及以上用 deb 安装，其他兼容桌面系统解压 tar.gz 后运行 fluxterm。需要图形环境和 Vulkan 驱动。

Linux、Windows 下将本文快捷键的 ⌘ 替换为 Ctrl+Shift。

## SSH

双击标签重命名，回车保存，清空恢复默认。拖到另一个标签上可排序。右键可新建同主机或同容器会话、分屏、复制 SSH 地址、重连已断开的会话或关闭其他标签。

从侧栏进入容器时，标签显示「主机 / 容器」，重命名后保留容器名。重复会话自动编号。别名仅限当前标签，重连保留，关闭后不保存。窗口标题跟随当前标签。

绿点表示本机运行中或检测到 SSH 控制套接字，黄点表示等待登录，灰点表示会话已结束，蓝点表示 SSH 进程运行中但无法核验登录。右键菜单可查看文字状态及原始目标。

每个标签都有 ×，关闭最后一个会退出应用。SSH 面板右上角的 × 只取消新建连接。每次打开面板会从 ~/.ssh/config 及常见 Include 路径读取明确的 Host 别名，可搜索后点击主机直接连接。通配符规则、否定模式不会列为主机，条件配置以系统 OpenSSH 的实际解析为准。

按 ⌘T 或点击 + SSH，输入别名、user@host、user@host:2222 或 ssh -p 2222 user@host 后回车。IPv6 带端口时用 user@[::1]:2222。跳板机、私钥等沿用 ~/.ssh/config。请在终端内核验主机指纹和完成登录。不要在地址栏粘贴密码。

在 macOS 和 Linux 上，监控、同目标分屏和容器入口通过私有 OpenSSH 控制套接字复用已认证连接。登录前面板等待连接，连接中断后按 ⌘R 重试。主连接在最后一条通道关闭后可保留约 10 秒。要求目标允许复用会话、执行 sh -s。监控不存储密码。Windows 远端监控与控制通过独立的 OpenSSH 会话进行，需要已信任的主机和可非交互登录的密钥或代理。仅密码登录仍可使用交互终端。

## 0.12.0 更新

### 监控精简模式

- 看训练日志或做算子调优时，点击右栏「精简」让终端铺满窗口。底栏保留主机、CPU、内存、各卡中最高的当前利用率、显存合计、运行中及全部容器数。缺少读数时会省略对应项或显示横线。
- 精简模式保留容器列表采集，跳过容器用量和进程显存归属。点击底栏「监控 ↗」或顶部「展开监控」恢复详情。隐藏监控、暂停或窗口失焦时停止轮询。
- 并行读取主机、加速卡和容器数据。容器按引擎与名称查找，进程归属只匹配唯一的完整容器 ID。连续切换标签时，等待 100 毫秒再启动采集。
- 终端空闲时跳过重复的屏幕检查，输出时减少行尾空白复制，连续同色文字复用样式。基准脚本位于 `tests/compare.sh`，在同一台 Linux 构建机上比较优化前后的 release 构建。

### SSH 监控排查

- macOS / Linux 的 Bash 和 Zsh 可直接运行 `ssh lab`，再运行 `ssh compute`。每个标签单独跟踪，右栏显示当前主机和跳转路径，退出 SSH 后回到上一层。监控采样成功后，默认标签和窗口标题同步更新，手动别名保持不变。分屏和新建同主机会话仍指向初始主机。支持从「＋ SSH」打开的会话继续跳转，最多 16 层。按需使用每层自己的 SSH 配置和身份验证，无需转发私钥或启用 AgentForwarding。
- 仅接管交互式 ssh。支持常用别名、user@host、-p、-i、-J 等。一次性远端命令及非交互管道沿用系统 SSH。绝对路径、用户已有的 ssh 别名或函数、另开的子 shell、tmux、sudo、容器内的 ssh、Windows 客户端暂不保证跟随。以右栏显示的目标为准。手动进入的 SSH 层只读，容器操作请用「＋ SSH」直接连接最终主机。
- 集成在临时私有目录中加载一个 ssh 函数，不改动 .ssh/config 或用户启动文件。每一层需要 OpenSSH 的 ControlMaster、可用的 /tmp、允许远程命令及额外会话通道。集成会使用启动命令，依赖 RemoteCommand 的环境请在启动 FluxTerm 前设置 `FLUXTERM_NO_SHELL_INTEGRATION=1` 禁用。SSH 目标不从终端提示符或键盘历史提取。
- 仅有 CPU 和内存时，展开「设备与采集详情」。远端非交互 SSH 的 PATH 和权限可能不同于登录终端。可用 `ssh -T lab 'hostname; command -v nvidia-smi docker podman; docker ps'` 对照（将 lab 换成别名）。其他厂商换成相应的驱动工具。
- 设备与容器分开查询，Docker / Podman 的状态列表和用量分开处理。整轮采集失败时显示上次结果并禁用容器操作，首次失败约 2 秒后重试，连续失败退避到 5、10 秒。

### 终端操作

- 修复 CRLF 粘贴重复换行、隐藏字符渲染、Ctrl 数字键误触发流控和容器操作结果跨标签显示。支持 Insert 和 F1–F12。
- 双击选词，三击选中逻辑行，按住 Option / Alt 拖动可按列框选。Linux 桌面占用 Alt 拖动时也可以按住 Ctrl 拖动。用 ⌘C 或 Ctrl+Shift+C 复制。
- ⌘ 加上等号、减号、数字 0 分别放大、缩小和还原。Windows / Linux 使用 Ctrl 加对应按键。字号范围 9–32 px，默认 13 px，仅在本次运行中生效，所有分屏共享字号。
- 后台标签继续解析输出，合并未显示的数据通知，退出状态仍及时更新。前台连续输出的通知处理间隔调整为 16 ms。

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

右栏按容器展示运行状态、CPU、内存用量及占限额比例。运行中的容器排在前面。展开「管理」，运行中的容器可停止、重启、强制终止，已退出或已创建的容器可启动。暂停和其他过渡状态仅显示。每次操作需要点击确认，Esc 取消。强制终止使用 kill，可能丢失未保存的进度。没有删除、提权或自动重试。操作前会按完整 ID 校验名称和状态，完成后刷新。在 macOS 和 Linux 上，远端操作要求当前 SSH 复用通道有效。登录用户须有相应引擎权限。

## 每张卡的显存归属

在本地 Linux 或通过「＋ SSH」连接 Linux 宿主机后，点击右栏的 ▸ 卡号，可以同时展开多张卡。每组显示容器名、引擎和显存小计。组内按用量列出宿主机 PID、进程短名和显存（MiB）。下方的容器行反向列出该容器使用的卡。按卡独立计算，同一 PID 横跨多卡时分别显示。

| 设备 | 进程记录来源 |
|---|---|
| NVIDIA | nvidia-smi 计算进程，用 GPU UUID 关联 |
| AMD、海光 | KFD vram_ 文件通过 render minor 或 PCI 地址匹配；另支持 amd-smi process 及带明确设备号的 SMI details 表。GPU(s) 或 DCU(s) 数量列不用于分摊 |
| 昇腾 | npu-smi info 进程表，按板卡和 PID 汇总不同芯片 |
| 昆仑芯 | xpu_smi 或 xpu-smi 进程表，识别 XI / CI |
| 寒武纪 | cnmon 进程表，识别 VF / MI |

采集端只对驱动报告的 PID 读取 /proc 中的 comm 和 cgroup，使用完整容器 ID 关联同一宿主机的 Docker 或 Podman。未解析到名称时显示短 ID。宿主机进程和归属未知的进程单列。无法确认卡号的记录不计入卡内小计。横线表示无读数，≥ 表示部分进程缺失数值。进程名可能受内核长度限制。不会发送完整命令行。

驱动缓存、共享内存、MPS/MIG、进程退出、权限及命名空间差异均会影响结果，进程小计不保证等于整卡用量。没有逐卡数据时不会按比例猜测。Windows 本机仅尝试 NVIDIA 进程显示，无法直接映射 Docker Desktop 虚拟机内的 PID。三端连到 Linux 服务器均使用同一套采集逻辑。用 cargo test --locked --no-default-features --test ownership 运行 Linux 模拟驱动端到端测试。

## 多厂商加速卡

在目标主机上自动查找已有驱动接口。无需给 Mac 另装采集服务。不同型号分组，设备号按驱动显示。没有可靠读数显示为「—」，容量或功耗不全时不计算对应总数。

| 设备 | 采集接口 |
|---|---|
| NVIDIA GPU | nvidia-smi 与 Linux 进程 cgroup |
| AMD GPU | Linux DRM sysfs，未读到时尝试 rocm-smi 或 amd-smi |
| 海光 DCU | hy-smi 表头中的 DCU%、VRAM%、温度和功耗。仅有百分比时不推算容量 |
| 华为昇腾 NPU | npu-smi info 的 AICore、温度、功耗、HBM 或单列设备内存 |
| 昆仑芯 XPU | xpu_smi 或 xpu-smi 的 XPU-Util 和全局显存，不累计 L3 |
| 寒武纪 MLU | cnmon 双行表格 |

多厂商适配使用示例输出验证，驱动版本和多芯片板卡可能有格式差异。
