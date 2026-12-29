## FluxTerm 0.12.0 · 终端性能与 SSH 监控

- 点击侧栏「精简」可以把主机、CPU、内存、卡利用率最高值、总显存用量和容器数量移到底栏。精简时跳过逐进程显存归属和容器用量查询，点击「监控 ↗」恢复详情。
- 高频日志减少行尾空白复制与重复配色计算。后台标签合并通知。主机、加速卡与容器并行采集，容器统计失败时仍可查看状态。
- 在 macOS / Linux 的 Bash 或 Zsh 中，直接输入 `ssh lab` 再输入 `ssh compute`，侧栏、默认标签名和窗口标题会随当前目标更新。`exit` 逐层返回。每个标签独立跟踪，支持最多 16 层。
- 手动跳转的监控为只读。需要管理容器时，请用「＋ SSH」直接连接目标主机。跟随功能需要每层允许 OpenSSH 连接复用和远程命令。自定义 ssh 函数、tmux 内部及 Windows 客户端暂不保证跟随。可在启动前设置 `FLUXTERM_NO_SHELL_INTEGRATION=1` 关闭集成。
- 双击选词、三击选行、Option / Alt 拖动框选。用 ⌘ 加等号、减号或 0 调整和还原字号，Windows / Linux 使用 Ctrl。修复多行粘贴、隐藏字符及容器操作结果跨标签显示。

## 性能对比

[同机基准记录](https://github.com/hahahai22/FluxTerm/actions/runs/52497480554) 对比本轮优化前的开发提交 `a456577` 与 `07ca7c5`。以下为 Linux 上相同 Rust release 配置、同一组合成输入、7 轮的单次耗时中位数。

| 测试内容 | 优化前 | 优化后 | 耗时降低 |
| --- | ---: | ---: | ---: |
| 连续 60 行日志解析与屏幕数据提取 | 149.81 μs | 84.64 μs | 43.5% |
| 220 列 × 60 行的屏幕数据提取 | 92.88 μs | 26.93 μs | 71.0% |
| 8 卡、512 容器、4,096 条进程记录的解析与归属 | 15.83 ms | 6.66 ms | 57.9% |

测试覆盖终端和监控的核心处理逻辑，未计入图形显示、SSH 网络和设备驱动耗时。

## 安装和设备支持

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
