## FluxTerm · 原生终端

双击标签重命名，回车保存，清空恢复默认。拖到另一个标签上可排序。右键可新建同主机或同容器会话、分屏、复制 SSH 地址、重连已断开的会话或关闭其他标签。

从侧栏进入容器时，标签显示「主机 / 容器」，重命名后保留容器名。重复会话自动编号。别名仅限当前标签，重连保留，关闭后不保存。窗口标题跟随当前标签。

绿点表示本机运行中或检测到 SSH 控制套接字，黄点表示等待登录，灰点表示会话已结束，蓝点表示 SSH 进程运行中但无法核验登录。右键菜单可查看文字状态及原始目标。

| 平台 | 选择 |
| --- | --- |
| macOS 13+ | universal.dmg，支持 Apple Silicon 和 Intel，拖入应用程序 |
| Windows 10 22H2 / 11 x64 | 直接下载 exe，或解压 zip 后运行 FluxTerm.exe |
| Linux x86_64 | Ubuntu 22.04 或更新版本用 deb，其他兼容桌面系统用 tar.gz |

- 点击卡号，按容器查看宿主机 PID、进程名和显存。支持 Linux 上的 NVIDIA、AMD、海光、昇腾、昆仑芯、寒武纪常见接口。需要驱动提供逐卡、逐进程读数和可读的 cgroup 信息。
- 显示每个容器的状态、CPU、内存及可归属的加速卡进程显存。启动、停止、重启和强制终止操作需要确认。
- 按型号显示 NVIDIA、AMD、海光 DCU、昇腾 NPU、昆仑芯 XPU 和寒武纪 MLU。多厂商解析基于常见驱动输出，未在全部硬件上验证。
- 新建 SSH 连接用 macOS 的 ⌘T 或 Windows / Linux 的 Ctrl+Shift+T。Windows 使用系统 OpenSSH，远端监控和容器操作需要可非交互登录的密钥或代理。推荐连接 Linux 主机。
- Linux 图形界面需要 Vulkan 驱动和 X11 或 Wayland。Windows 本机采集使用 PowerShell，支持 CPU、内存、NVIDIA 和容器。
- macOS 仅临时签名，未通过 Apple 公证。Windows 未做代码签名。下载后可对照 SHA256SUMS.txt 检查文件完整性。
