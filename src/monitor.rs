//! One cancellable sampler per visible host. Keep only its latest values.
use crate::ssh::{Endpoint, Link};
use anyhow::{Result, ensure};
use std::{collections::HashMap, process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, sync::mpsc, task::JoinHandle, time};

pub type Wake = mpsc::Sender<()>;
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// A first list while device and usage sampling is still in progress.
    pub inventory_only: bool,
    /// The login shell selected a local Docker socket unavailable to exec/control.
    pub session_docker: bool,
    pub devices: Vec<crate::ownership::Device>,
    pub unmapped: Vec<String>,
    pub gpus: Vec<[String; 5]>,
    pub models: Vec<String>,
    pub gpu_info: Vec<String>,
    pub total: String,
    pub power: String,
    pub model: String,
    pub node: String,
    pub hops: Vec<String>,
    pub engines: Vec<String>,
    pub cores: String,
    pub load: String,
    pub capacity: String,
    pub cpu: String,
    pub ram: String,
    pub containers: Vec<Container>,
    pub notes: Vec<String>,
    pub error: String,
    pub warnings: Vec<String>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Container {
    pub id: String,
    pub vram: String,
    pub engine: String,
    pub name: String,
    pub status: String,
    pub usage: String,
    pub mem: String,
    pub percent: String,
}
fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Start,
    Stop,
    Restart,
    Kill,
}
impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "启动",
            Self::Stop => "停止",
            Self::Restart => "重启",
            Self::Kill => "强制终止",
        }
    }
    fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
            Self::Kill => "kill",
        }
    }
}
impl Container {
    pub fn actions(&self) -> &'static [Action] {
        use Action::*;
        if !valid_id(&self.id) || !valid_container(&self.engine, &self.name) {
            return &[];
        }
        match self.status.as_str() {
            "running" => &[Stop, Restart, Kill],
            "created" | "exited" | "configured" | "stopped" => &[Start],
            _ => &[],
        }
    }
    pub fn state(&self) -> &str {
        match self.status.as_str() {
            "running" => "运行中",
            "exited" | "stopped" => "已停止",
            "configured" | "created" => "未启动",
            "paused" => "已暂停",
            "restarting" => "重启中",
            "unknown" => "状态未知",
            other => other,
        }
    }
}
pub async fn control(host: &str, link: Option<&Link>, c: &Container, action: Action) -> Result<()> {
    #[cfg(windows)]
    let _ = link;
    ensure!(c.actions().contains(&action), "不支持此状态或容器");
    #[cfg(windows)]
    if host == "local" {
        return crate::windows::control(c, action.verb()).await;
    }
    let mut cmd = if host == "local" {
        Command::new("/bin/sh")
    } else {
        let mut ssh = Command::new("ssh");
        #[cfg(windows)]
        ssh.creation_flags(0x08000000);
        #[cfg(unix)]
        {
            let socket = link.ok_or_else(|| anyhow::anyhow!("未连接"))?.socket();
            ensure!(socket.exists(), "SSH 已断开");
            ssh.arg("-S")
                .arg(socket)
                .args(["-o", "ControlMaster=no", "-o", "ProxyCommand=/usr/bin/false"]);
        }
        ssh.args([
            "-T", "-o", "RemoteCommand=none", "-o", "ClearAllForwardings=yes",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=8",
            "-o",
            "StrictHostKeyChecking=yes",
        ])
        .args(Endpoint::parse(host)?.args())
        .arg("sh");
        ssh
    };
    cmd.args(["-s", "--", &c.engine, &c.id, &c.name, action.verb()]);
    let output = time::timeout(Duration::from_secs(60), async {
        let mut child = cmd
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(include_bytes!("control.sh")).await?;
        drop(stdin);
        child.wait_with_output().await
    })
    .await
    .map_err(|_| anyhow::anyhow!("操作超时，结果未知，请刷新查看"))??;
    ensure!(
        output.status.success(),
        "{} {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
            .trim()
            .chars()
            .take(180)
            .collect::<String>()
    );
    Ok(())
}
pub fn valid_container(engine: &str, name: &str) -> bool {
    matches!(engine, "docker" | "podman")
        && name.len() <= 1024
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

// Docker can append comma-separated link aliases, Podman can print a Go
// slice or a JSON array. Never pass the raw field to an exec command.
fn inventory_name(raw: &str) -> &str {
    let first = if let Some(list) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        list.trim().split([',', ' ', '\t']).next().unwrap_or_default()
    } else {
        raw.split(',').next().unwrap_or_default().trim()
    };
    let name = first.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(first);
    name.strip_prefix('/').unwrap_or(name)
}

fn inventory_state(raw: &str) -> String {
    let state = raw.to_ascii_lowercase();
    match state.split_ascii_whitespace().next() {
        Some("up") if state.contains("(paused)") => "paused".into(),
        Some("up") => "running".into(),
        Some(s @ ("exited" | "stopped" | "restarting" | "created" | "configured" | "paused")) =>
            s.into(),
        _ if !state.is_empty() && state.len() <= 32 && state.bytes().all(|b| b.is_ascii_alphabetic()) => state,
        _ => "unknown".into(),
    }
}

fn engine_warning(engine: &str, kind: &str) -> String {
    let hint = match kind {
        "denied" => "没有权限读取容器列表，请检查当前用户的引擎访问权限",
        "offline" => "无法连接引擎，请检查服务状态和当前连接地址",
        "format" => "无法解析容器列表，请检查客户端版本和 ps 输出",
        "partial" => "容器列表不完整，请刷新重试",
        "timeout" => "列表查询超时",
        "stats" => "stats 未返回资源用量",
        _ => "无法访问，请检查服务和权限",
    };
    format!("{engine} {hint}")
}

fn number(s: &str) -> Option<f64> {
    s.trim()
        .trim_end_matches('%')
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && *n >= 0.)
}
fn value(n: Option<f64>, unit: &str, prec: usize) -> String {
    n.map_or_else(|| "—".into(), |v| format!("{v:.prec$}{unit}"))
}
fn ratio(n: Option<f64>, d: Option<f64>) -> Option<f64> {
    Some(100. * n? / d.filter(|v| *v > 0.)?)
}
fn memory(n: Option<f64>, d: Option<f64>) -> String {
    format!("{} / {}", value(n, "", 1), value(d, " GiB", 1))
}
impl Snapshot {
    // Engine warnings keep a stable prefix. Failed stats never invalidate ps.
    pub fn inventory_errors(&self) -> impl Iterator<Item = &str> {
        self.warnings.iter().map(String::as_str).filter(|w| {
            w.split_once(' ').is_some_and(|(engine, detail)| {
                matches!(engine, "docker" | "podman") && !detail.starts_with("stats ")
            })
        })
    }
    pub fn inventory_failed(&self) -> bool {
        self.inventory_errors().next().is_some()
    }
    fn warn_engine(&mut self, engine: &str, kind: &str) {
        let warning = engine_warning(engine, kind);
        if !self.warnings.contains(&warning) {
            self.warnings.push(warning);
        }
    }
    pub fn peak_utilization(&self) -> String {
        let peak = self.gpus.iter().filter_map(|row| number(&row[1])).reduce(f64::max);
        value(peak, "%", 0)
    }
    pub fn running_containers(&self) -> usize {
        self.containers.iter().filter(|c| c.status == "running").count()
    }
    pub fn summary(&self) -> String {
        let mut text = format!("CPU {}    内存 {}", self.cpu, self.ram);
        if !self.gpus.is_empty() {
            text.push_str(&format!("    {} 卡峰值 {}    显存 {}", self.gpus.len(), self.peak_utilization(), self.total));
        }
        if !self.engines.is_empty() {
            let running = self.running_containers();
            text.push_str(&format!("    容器 {running}/{}", self.containers.len()));
        }
        if !self.warnings.is_empty() {
            text.push_str("    部分缺失");
        }
        text
    }
    pub fn parse(log: &str) -> Self {
        // Native GPU/proc records can be read directly, without copying the
        // whole sample. Only vendor text records need conversion.
        let normalized = log.contains("ACC|").then(|| crate::accelerators::normalize(log));
        let log = normalized.as_deref().unwrap_or(log);
        let mut a = Self::default();
        let mut watts = Some(0.);
        let mut cpu = "—".to_string();
        let mut cores = "—";
        let mut load = "";
        let mut used = Some(0.);
        let mut total = Some(0.);

        let mut by_name = HashMap::<(&str, &str), usize>::new();
        let mut seen = HashMap::<(&str, bool, &str), usize>::new();
        let mut parts = Vec::<&str>::with_capacity(11);
        for l in log.lines() {
            // The ownership pass handles these once the device list is known.
            if l.starts_with("PROC|") {
                continue;
            }
            parts.clear();
            // The longest valid record has ten fields. Keep one extra to
            // reject malformed records without growing the scratch buffer.
            parts.extend(l.split('|').take(11).map(str::trim));
            match parts.as_slice() {
                ["NODE", v] => a.node = v.chars().filter(|c| !c.is_control()).take(160).collect(),
                ["HOP", v] if a.hops.len() < 16 && v.len() <= 255 && !v.is_empty()
                    && v.bytes().all(|b| b.is_ascii_alphanumeric() || b"_@.:%+-".contains(&b)) => {
                    a.hops.push(v.to_string());
                }
                ["ENGINE", v] if matches!(*v, "docker" | "podman") => {
                    if !a.engines.iter().any(|e| e == *v) { a.engines.push(v.to_string()); }
                }
                ["ENV", "docker"] => a.session_docker = true,
                ["CPU", x] => cpu = value(number(x), "%", 1),
                ["CORES", x] => cores = *x,
                ["LOAD", x] => load = *x,
                ["RAM", x, y] => {
                    let (n, d) = (number(x), number(y));
                    a.capacity = memory(n, d);
                    a.ram = value(ratio(n, d), "%", 1);
                }
                ["GPU", idx, uuid, model, u, m, c, w, cap, temp] => {
                    let used_mib = number(m).filter(|_| !m.ends_with('%'));
                    a.devices.push(crate::ownership::Device {
                        key: uuid.to_string(),
                        used_mib,
                        ..Default::default()
                    });
                    a.models.push(model.to_string());
                    let n = used_mib.map(|v| v / 1024.);
                    let d = number(c).map(|v| v / 1024.);
                    used = used.zip(n).map(|(x, y)| x + y);
                    total = total.zip(d).map(|(x, y)| x + y);
                    watts = watts.zip(number(w)).map(|(x, y)| x + y);
                    if a.gpus.is_empty() {
                        a.model = model.to_string()
                    } else if a.model != *model {
                        a.model = "多种型号 · 展开详情".into()
                    }
                    a.gpus.push([
                        format!("#{idx}"),
                        value(number(u), "%", 0),
                        value(
                            if m.ends_with('%') {
                                number(m)
                            } else {
                                ratio(n, d)
                            },
                            "%",
                            0,
                        ),
                        value(number(w), " W", 0),
                        value(number(temp), "°C", 0),
                    ]);
                    a.gpu_info.push(format!(
                        "#{idx} {model}  {}  上限 {}",
                        memory(n, d),
                        value(number(cap), " W", 0)
                    ));
                }
                ["PROC", ..] => {}
                [tag @ ("BOX" | "RUN"), e @ ("docker" | "podman"), fields @ ..] => {
                    let (id, raw, status) = match (*tag, fields) {
                        ("BOX", [id, n, state]) => (*id, *n, *state),
                        ("RUN", [n, state]) => ("", *n, *state),
                        _ => { a.warn_engine(e, "format"); continue; }
                    };
                    let name = inventory_name(raw);
                    if !valid_container(e, name) {
                        a.warn_engine(e, "format");
                        continue;
                    }
                    // Missing and short IDs permit display and name-based
                    // stats, but never actions or process ownership.
                    let id = if valid_id(id) { id } else { "" };
                    let status = inventory_state(status);
                    let key = (*e, !id.is_empty(), if id.is_empty() { name } else { id });
                    if let Some(&i) = seen.get(&key) {
                        let old = &mut a.containers[i];
                        if old.name != name || old.status != status {
                            old.id.clear();
                            old.status = "unknown".into();
                            a.warn_engine(e, "partial");
                        }
                        continue;
                    }
                    seen.insert(key, a.containers.len());
                    by_name.entry((*e, name)).or_insert(a.containers.len());
                    a.containers.push(Container {
                        id: id.to_string(),
                        vram: "—".into(),
                        engine: e.to_string(),
                        name: name.to_string(),
                        status,
                        usage: "CPU —".into(),
                        mem: "内存 —".into(),
                        percent: "—".into(),
                    })
                }
                ["CTR", e, n, cpu, mem, percent] => {
                    if let Some(&index) = by_name.get(&(*e, inventory_name(n))) {
                        let c = &mut a.containers[index];
                        c.usage = format!("CPU {}", value(number(cpu), "%", 1));
                        c.mem = format!("内存 {}", mem.split('/').next().unwrap_or("—").trim());
                        c.percent = value(number(percent), "%", 0);
                    }
                }
                ["ERR", e] if matches!(e.split_ascii_whitespace().next(), Some("docker" | "podman")) => {
                    let (engine, kind) = e.split_once(' ').unwrap_or((*e, ""));
                    a.warn_engine(engine, kind);
                }
                ["ERR", e] => a.warnings.push(match *e {
                    "nvidia-smi" => "NVIDIA 指标不可用，请检查驱动与权限".into(),
                    "nvidia-smi timeout" => "NVIDIA 查询超时，本轮跳过后续 NVIDIA 查询".into(),
                    "nvidia-smi processes" => "NVIDIA 进程显存查询失败，归属信息可能不完整".into(),
                    _ => format!("{e} 无法访问，请检查服务和权限"),
                }),
                _ if !l.is_empty() && a.notes.len() < 100 => {
                    a.notes.push(l.chars().take(180).collect())
                }
                _ => (),
            }
        }
        drop(by_name);
        drop(seen);
        // Control/exec use a separate non-interactive channel. Do not
        // transfer identity between two different daemon environments.
        if a.session_docker {
            for c in &mut a.containers {
                if c.engine == "docker" { c.id.clear(); }
            }
        }
        // Owner links use snapshot-local indices, so finalize the list first.
        a.containers.sort_by_key(|c| c.status != "running");
        crate::ownership::attach(&mut a, log);
        a.cpu = cpu;
        a.cores = format!("{cores} 逻辑核");
        a.load = format!("负载 {load}");
        if !a.gpus.is_empty() {
            a.total = if total.is_some() && used.is_some() {
                memory(used, total)
            } else {
                "—".into()
            };
            a.power = format!("总功耗 {}", value(watts, " W", 0))
        }
        a
    }
}
pub async fn sample(host: &str) -> Result<Snapshot> {
    sample_via(host, None).await
}
pub async fn sample_via(host: &str, link: Option<&Link>) -> Result<Snapshot> {
    sample_tracked(host, link, None).await
}
pub async fn sample_tracked(host: &str, link: Option<&Link>, tracking: Option<&str>) -> Result<Snapshot> {
    sample_mode(host, link, tracking, SampleMode::Full).await
}
#[derive(Clone, Copy, PartialEq)]
enum SampleMode {
    Full,
    Brief,
    Inventory,
}
impl SampleMode {
    // route.sh forwards its full script. Set both flags in that script so
    // neither the transport nor an inherited environment can change them.
    fn flags(self) -> &'static [u8] {
        match self {
            Self::Full => b"FT_BRIEF=0\nFT_INVENTORY=0\n",
            Self::Brief => b"FT_BRIEF=1\nFT_INVENTORY=0\n",
            Self::Inventory => b"FT_BRIEF=0\nFT_INVENTORY=1\n",
        }
    }
}
async fn sample_mode(
    host: &str, link: Option<&Link>, tracking: Option<&str>, mode: SampleMode,
) -> Result<Snapshot> {
    #[cfg(windows)]
    if host == "local" {
        return crate::windows::probe(mode == SampleMode::Brief).await;
    }
    let dest = Endpoint::parse(host)?;
    if let Some(key) = tracking {
        ensure!(key.len() == 20 && key.bytes().all(|b| b.is_ascii_alphanumeric()), "无效会话标识");
    }
    let start = tracking.map(|key|
        format!(r#"body=$(cat); exec sh -c "$body" ft {key} "$body" 0"#)
    );
    let mut cmd = if host == "local" {
        Command::new("/bin/sh")
    } else {
        let mut c = Command::new("ssh");
        #[cfg(windows)]
        c.creation_flags(0x08000000);
        if let Some(l) = link {
            ensure!(l.socket().exists(), "SSH 复用通道已断开，请重连标签");
            c.arg("-S").arg(l.socket())
                .args(["-o", "ControlMaster=no", "-o", "ProxyCommand=/usr/bin/false"]);
        }
        c.args([
            "-T", "-o", "RemoteCommand=none", "-o", "ClearAllForwardings=yes",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ConnectTimeout=6",
        ]);
        c.args(dest.args());
        if let Some(script) = &start {
            c.arg(format!("sh -c '{script}'"));
        } else {
            c.args(["sh", "-s"]);
        }
        c
    };
    if host == "local" && let Some(script) = &start {
        cmd.arg("-c").arg(script);
    }
    let mut child = cmd
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    // Drain stdout/stderr concurrently. An SSH refusal can close stdin
    // before the script is written; retain the original diagnostic.
    let write = async move {
        if tracking.is_some() {
            input.write_all(include_bytes!("route.sh")).await?;
        }
        input.write_all(mode.flags()).await?;
        input.write_all(include_bytes!("../probe.sh")).await
    };
    let (sent, result) = tokio::join!(write, child.wait_with_output());
    let output = result?;
    let err = String::from_utf8_lossy(&output.stderr);
    ensure!(
        output.status.success(),
        "采集失败 {} {}",
        output.status,
        err.trim().chars().take(240).collect::<String>()
    );
    sent?;
    let mut a = Snapshot::parse(&String::from_utf8_lossy(&output.stdout));
    a.inventory_only = mode == SampleMode::Inventory;
    ensure!(
        !a.node.is_empty(),
        "远端未返回主机信息。请确认可执行 sh -s。{}",
        err.trim()
    );
    if !err.is_empty() {
        a.notes.push(err.chars().take(320).collect());
    }
    Ok(a)
}
pub struct Feed {
    pub rx: mpsc::Receiver<Snapshot>,
    task: JoinHandle<()>,
}
impl Drop for Feed {
    fn drop(&mut self) {
        self.task.abort()
    }
}
impl Feed {
    pub fn start(
        host: String,
        link: Option<Link>,
        tracking: Option<String>,
        brief: bool,
        wake: Wake,
        rt: &tokio::runtime::Handle,
    ) -> Self {
        Self::start_with_priority(host, link, tracking, brief, wake, rt, false)
    }
    pub fn start_with_priority(
        host: String,
        link: Option<Link>,
        tracking: Option<String>,
        brief: bool,
        wake: Wake,
        rt: &tokio::runtime::Handle,
        prioritize: bool,
    ) -> Self {
        let (tx, rx) = mpsc::channel(1);
        let task = rt.spawn(async move {
            // A tab or SSH route switch drops the old feed immediately.
            // Let rapid changes settle before spawning the first probe.
            time::sleep(Duration::from_millis(100)).await;
            let mut misses = 0u32;
            let mode = if brief { SampleMode::Brief } else { SampleMode::Full };
            let mut inventory_first = prioritize && !brief && !(cfg!(windows) && host == "local");
            loop {
                if let Some(l) = &link {
                    let mut waited = 0;
                    while !l.socket().exists() {
                        if waited == 30 {
                            let s = Snapshot {
                                error: "未检测到 SSH 复用通道。请完成登录，若已登录请重新打开 SSH 标签。".into(),
                                ..Default::default()
                            };
                            if tx.send(s).await.is_err() { return; }
                            let _ = wake.try_send(());
                        }
                        time::sleep(Duration::from_millis(400)).await;
                        waited += 1;
                    }
                }
                if inventory_first {
                    inventory_first = false;
                    // Best effort only. A failed first look must not delay
                    // the regular sample through the retry/backoff path.
                    let first = sample_mode(&host, link.as_ref(), tracking.as_deref(), SampleMode::Inventory);
                    if let Ok(Ok(list)) = time::timeout(Duration::from_secs(3), first).await
                        && (!list.containers.is_empty() || !list.engines.is_empty() || list.inventory_failed())
                        && tx.try_send(list).is_ok()
                    {
                        let _ = wake.try_send(());
                    }
                }
                let s =
                    match time::timeout(Duration::from_secs(20), sample_mode(&host, link.as_ref(), tracking.as_deref(), mode))
                        .await
                    {
                        Ok(Ok(s)) => s,
                        Ok(Err(e)) => Snapshot {
                            error: e.to_string(),
                            ..Default::default()
                        },
                        Err(_) => Snapshot {
                            error: "采集超时".into(),
                            ..Default::default()
                        },
                    };

                misses = if s.error.is_empty() { 0 } else { misses.saturating_add(1) };
                if tx.send(s).await.is_err() {
                    break;
                }
                let _ = wake.try_send(());

                time::sleep(Duration::from_secs(match misses { 1 => 2, 2 => 5, _ => 10 })).await;
            }
        });
        Self { rx, task }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alternate_socket_never_enables_control_of_a_different_daemon() {
        let id = "a".repeat(64);
        let s = Snapshot::parse(&format!("BOX|docker|{id}|one|running\nENV|docker\nBOX|podman|{id}|two|running"));
        assert!(s.session_docker);
        assert!(s.containers[0].id.is_empty() && s.containers[0].actions().is_empty());
        assert!(!s.containers[1].actions().is_empty());
    }
    #[test]
    fn names_and_legacy_status_survive_inventory_and_stats() {
        let id = "e".repeat(64);
        let long = "x".repeat(220);
        let sample = Snapshot::parse(&format!(
            "ENGINE|docker\nENGINE|podman\n\
             BOX|docker|{id}|/{long},parent/linked|Running\n\
             RUN|podman|[\"/train\",\"other\"]|Up About an hour (healthy)\n\
             RUN|podman|[dev alias]|Up 5 minutes (Paused)\n\
             RUN|docker|old|Exited (0) 5 hours ago\n\
             RUN|docker|new|Created\n\
             CTR|docker|/{long}|250%|2GiB / 5GiB|40%\n\
             CTR|podman|[train]|123%|1GiB / 4GiB|25%"
        ));
        assert_eq!(sample.running_containers(), 2);
        let list = &sample.containers;
        assert_eq!(list.len(), 5);
        assert_eq!(list[0].name, long);
        assert_eq!(list[0].usage, "CPU 250.0%");
        assert_eq!(list[0].id, id);
        assert_eq!(list[1].name, "train");
        assert_eq!(list[1].percent, "25%");
        assert_eq!(list[2].name, "dev");
        assert_eq!(list[2].status, "paused");
        assert_eq!(list[3].status, "exited");
        assert_eq!(list[4].status, "created");
        assert!(!sample.inventory_failed());
    }
    #[test]
    fn incomplete_ids_are_visible_but_cannot_receive_actions_or_memory() {
        let id = "b".repeat(64);
        let s = Snapshot::parse(&format!(
            "ENGINE|docker\nBOX|docker|bbbbbbbbbbbb|serve|running\n\
             BOX|docker||compile|exited\nRUN|docker|/serve|Up 1 hour\n\
             GPU|0|GPU-0|H100|88|1024|8192|240|300|60\n\
             PROC|GPU-0|7|1024|{id}|task|0|smi"
        ));
        assert_eq!(s.containers.len(), 2);
        assert_eq!(s.running_containers(), 1);
        assert!(s.containers.iter().all(|c| c.id.is_empty() && c.actions().is_empty() && c.vram == "—"));
        assert_eq!(s.devices[0].owners[0].container, None);
    }
    #[test]
    fn malformed_names_and_conflicting_rows_do_not_enable_actions() {
        let id = "3".repeat(64);
        let s = Snapshot::parse(&format!(
            "BOX|docker|{id}|train|running\nBOX|docker|{id}|/train|running\n\
             BOX|docker|{id}|replaced|running\nBOX|docker|{id}|unsafe;name|running\n\
             RUN|docker|--help|running\nRUN|podman|[invalid|running"
        ));
        assert_eq!(s.containers.len(), 1);
        assert!(s.containers[0].id.is_empty());
        assert!(s.containers[0].actions().is_empty());
        assert!(s.inventory_failed());
    }
    #[test]
    fn inventory_errors_exclude_usage_or_driver_failures() {
        for engine in ["docker", "podman"] {
            for (kind, label) in [
                ("denied", "权限"), ("offline", "连接"), ("format", "解析"),
                ("partial", "不完整"), ("timeout", "超时"),
            ] {
                let sample = Snapshot::parse(&format!(
                    "ERR|{engine} {kind}\nERR|{engine} stats\nERR|nvidia-smi timeout"
                ));
                let issues = sample.inventory_errors().collect::<Vec<_>>();
                assert_eq!(issues.len(), 1);
                assert!(issues[0].starts_with(engine) && issues[0].contains(label));
            }
        }
        let sample = Snapshot::parse("ERR|docker stats\nERR|podman stats\nERR|nvidia-smi");
        assert!(!sample.inventory_failed());
    }
    #[test]
    fn stats_are_scoped_by_engine_and_preserve_first_match() {
        let id = "a".repeat(64);
        let s = Snapshot::parse(&format!(
            "BOX|docker|{id}|serve|running\n\
             RUN|podman|serve|running\n\
             RUN|docker|serve|running\n\
             CTR|podman|serve|81%|5GiB / 6GiB|83%\n\
             CTR|docker|serve|23%|2GiB / 8GiB|25%\n\
             CTR|docker|missing|90%|3GiB / 6GiB|50%"
        ));
        assert_eq!(s.containers.len(), 3);
        assert_eq!(s.containers[0].usage, "CPU 23.0%");
        assert_eq!(s.containers[1].mem, "内存 5GiB");
        assert_eq!(s.containers[2].usage, "CPU —");
    }
    #[test]
    fn partial_results() {
        let s = Snapshot::parse("NODE|gpu-02\nERR|docker timeout\nGPU|0|gpu-0|H100|21|256|4096|||");
        assert_eq!(s.gpus.len(), 1);
        assert_eq!(s.warnings, ["docker 列表查询超时"]);
        let s = Snapshot::parse("NODE|gpu-02\nERR|nvidia-smi\nENGINE|docker\nRUN|docker|test|running");
        assert_eq!(s.containers.len(), 1);
        assert!(!s.warnings.is_empty());
        let s = Snapshot::parse(concat!(
            "ERR|nvidia-smi timeout\n",
            "ACC|NPU|| 0 910B2 | OK | 267.4 53 0 / 0 |\n",
            "ACC|NPU|| 0 | 0000:41:00.0 | 82 1024 / 16000 50176 / 65536 |\n",
            "ENGINE|docker\nRUN|docker|inference|running\n",
        ));
        assert_eq!(s.models, ["昇腾 910B2"]);
        assert_eq!(s.containers[0].name, "inference");
        assert!(s.warnings[0].contains("超时"));
        let s = Snapshot::parse("GPU|0|gpu-0|H100|21|256|4096|||\nERR|nvidia-smi processes");
        assert_eq!(s.models, ["H100"]);
        assert!(s.warnings[0].contains("进程显存"));
    }
    #[test]
    fn metrics() {
        let s = Snapshot::parse(
            "CPU|0\nRAM|24|64\nGPU|0|u|H100|92|40960|81920|532|700|61\nGPU|1|v|H100|0|0|81920|N/A|N/A|44\nRUN|docker|serve|Up\nCTR|docker|serve|232.1%|24GiB / 32GiB|75%",
        );
        assert!(s.summary().contains("2 卡峰值 92%"));
        assert_eq!(s.gpus[0][2], "50%");
        assert_eq!(s.gpus[1][3], "—");
        assert!(s.power.ends_with("—"));
        assert!(s.ram.contains("37.5%"));
        assert!(s.cpu.starts_with("0.0%"));
        assert!(s.containers[0].usage.contains("232.1%"));
    }
    #[test]
    fn ownership_and_actions() {
        let id = "a".repeat(64);
        let id2 = "b".repeat(64);
        let a = Snapshot::parse(&format!(
            "GPU|2|gpu-a|H100|50|44000|81920|20|700|40\nPROC|gpu-a|1|1024|{id}|test|0|smi\nPROC|gpu-a|2|512|{id}|test|0|smi\nBOX|docker|{id2}|dev|exited\nBOX|podman|{id}|serve|running\nCTR|podman|serve|123%|12GiB / 32GiB|37%"
        ));
        assert_eq!(a.containers[0].vram, "NV #2 1.50 GiB");
        assert_eq!(
            a.containers[0].actions(),
            [Action::Stop, Action::Restart, Action::Kill]
        );
        assert_eq!(a.containers[1].actions(), [Action::Start]);
        assert_eq!(a.containers[1].vram, "—");
        assert!(!valid_id("a;touch"));
    }
    #[test]
    fn containers() {
        for n in ["", "-x", "x;id", "x y"] {
            assert!(!valid_container("docker", n))
        }
        assert!(!valid_container("x", "foo"));
        assert!(valid_container("podman", "foo-1"));
    }
    #[test]
    fn local_probe() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let s = rt.block_on(sample("local")).unwrap();
        assert!(!s.inventory_only);
        assert!(!s.ram.is_empty());
    }
    #[cfg(unix)]
    #[test]
    fn tracked_inventory_skips_full_metrics() {
        let scope = tempfile::Builder::new()
            .prefix("ft-hop.")
            .rand_bytes(20)
            .tempdir_in("/tmp")
            .unwrap();
        let key = scope.path().file_name().unwrap().to_str().unwrap().strip_prefix("ft-hop.").unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let s = rt.block_on(sample_mode("local", None, Some(key), SampleMode::Inventory)).unwrap();
        assert!(s.inventory_only);
        assert!(!s.node.is_empty());
        assert_eq!(s.cpu, "—");
        assert!(s.ram.is_empty() && s.devices.is_empty());
    }
}
