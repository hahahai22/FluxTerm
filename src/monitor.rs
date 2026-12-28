//! One cancellable sampler per visible host. Keep only its latest values.
use crate::valid_host;
use anyhow::{Result, ensure};
use std::{process::Stdio, time::Duration};
use tokio::{io::AsyncWriteExt, process::Command, sync::mpsc, task::JoinHandle, time};

pub type Wake = mpsc::Sender<()>;
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub gpus: Vec<[String; 5]>,
    pub gpu_info: Vec<String>,
    pub total: String,
    pub cpu: String,
    pub ram: String,
    pub containers: Vec<Container>,
    pub notes: Vec<String>,
    pub error: String,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Container {
    pub engine: String,
    pub name: String,
    pub status: String,
    pub usage: String,
}
pub fn valid_container(engine: &str, name: &str) -> bool {
    matches!(engine, "docker" | "podman")
        && name.len() <= 128
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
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
    pub fn parse(log: &str) -> Self {
        let mut a = Self::default();
        let mut watts = Some(0.);
        let mut cpu = "—".to_string();
        let mut cores = "—";
        let mut load = "";
        let mut used = Some(0.);
        let mut total = Some(0.);
        for l in log.lines() {
            let parts: Vec<_> = l.split('|').map(str::trim).collect();
            match parts.as_slice() {
                ["NODE", _] | ["ENGINE", _] => (),
                ["CPU", x] => cpu = value(number(x), "%", 1),
                ["CORES", x] => cores = x,
                ["LOAD", x] => load = x,
                ["RAM", x, y] => {
                    let (n, d) = (number(x), number(y));
                    a.ram = format!("{}   {}", value(ratio(n, d), "%", 1), memory(n, d));
                }
                ["GPU", idx, _, model, u, m, c, w, cap, temp] => {
                    let n = number(m).map(|v| v / 1024.);
                    let d = number(c).map(|v| v / 1024.);
                    used = used.zip(n).map(|(x, y)| x + y);
                    total = total.zip(d).map(|(x, y)| x + y);
                    watts = watts.zip(number(w)).map(|(x, y)| x + y);
                    a.gpus.push([
                        format!("#{idx}"),
                        value(number(u), "%", 0),
                        value(ratio(n, d), "%", 0),
                        value(number(w), " W", 0),
                        value(number(temp), "°C", 0),
                    ]);
                    a.gpu_info.push(format!(
                        "#{idx} {model}  {}  上限 {}",
                        memory(n, d),
                        value(number(cap), " W", 0)
                    ));
                }
                ["RUN", e, n, status] if valid_container(e, n) => a.containers.push(Container {
                    engine: e.to_string(),
                    name: n.to_string(),
                    status: status.to_string(),
                    usage: "CPU —    RAM —".into(),
                }),
                ["CTR", e, n, cpu, mem, percent] => {
                    if let Some(c) = a
                        .containers
                        .iter_mut()
                        .find(|c| c.engine == *e && c.name == *n)
                    {
                        c.usage = format!(
                            "CPU {}   RAM {}  {}",
                            value(number(cpu), "%", 1),
                            mem.split('/').next().unwrap_or("—").trim(),
                            value(number(percent), "%", 0)
                        );
                    }
                }
                ["ERR", e] => a.notes.push(format!("{e} 无法访问")),
                _ if !l.is_empty() && a.notes.len() < 100 => {
                    a.notes.push(l.chars().take(180).collect())
                }
                _ => (),
            }
        }
        a.cpu = format!("{cpu}   {cores} 核   负载 {load}");
        if !a.gpus.is_empty() {
            a.total = format!("{}   {}", memory(used, total), value(watts, " W", 0))
        }
        a
    }
}
pub async fn sample(host: &str) -> Result<Snapshot> {
    ensure!(valid_host(host), "无效的 SSH 目标");
    let mut cmd = if host == "local" {
        Command::new("/bin/sh")
    } else {
        let mut c = Command::new("ssh");
        c.args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ConnectTimeout=6",
            host,
            "sh",
            "-s",
        ]);
        c
    };
    let mut child = cmd
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    input.write_all(include_bytes!("../probe.sh")).await?;
    drop(input);
    let output = child.wait_with_output().await?;
    let err = String::from_utf8_lossy(&output.stderr);
    ensure!(
        output.status.success(),
        "采集失败 {} {}",
        output.status,
        err.trim()
    );
    let mut a = Snapshot::parse(&String::from_utf8_lossy(&output.stdout));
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
    pub fn start(host: String, wake: Wake, rt: &tokio::runtime::Handle) -> Self {
        let (tx, rx) = mpsc::channel(1);
        let task = rt.spawn(async move {
            loop {
                let s = match time::timeout(Duration::from_secs(20), sample(&host)).await {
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
                let stop = !s.error.is_empty();
                if tx.send(s).await.is_err() {
                    break;
                }
                let _ = wake.try_send(());
                if stop {
                    break;
                }
                time::sleep(Duration::from_secs(10)).await;
            }
        });
        Self { rx, task }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metrics() {
        let s = Snapshot::parse(
            "CPU|0\nRAM|24|64\nGPU|0|u|H100|92|40960|81920|532|700|61\nGPU|1|v|H100|0|0|81920|N/A|N/A|44\nRUN|docker|serve|Up\nCTR|docker|serve|232.1%|24GiB / 32GiB|75%",
        );
        assert_eq!(s.gpus[0][2], "50%");
        assert_eq!(s.gpus[1][3], "—");
        assert!(s.total.ends_with("—"));
        assert!(s.ram.contains("37.5%"));
        assert!(s.cpu.starts_with("0.0%"));
        assert!(s.containers[0].usage.contains("232.1%"));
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
        assert!(!s.ram.is_empty());
    }
}
