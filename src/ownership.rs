//! Join only exact device keys and complete cgroup IDs. Never divide a PID-wide
//! memory number among GPUs. KFD supersedes CLI data for the same card and PID.
use crate::monitor::Snapshot;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub mib: Option<f64>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Owner {
    pub label: String,
    pub usage: String,
    pub processes: Vec<Process>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub key: String,
    pub owners: Vec<Owner>,
    pub count: usize,
}
#[derive(Default)]
struct Parts<'a> {
    kfd: bool,
    name: &'a str,
    owner: &'a str,
    values: BTreeMap<&'a str, Option<f64>>,
}
pub fn size(mib: Option<f64>) -> String {
    match mib {
        None => "—".into(),
        Some(n) if n > 0. && n < 1. => "<1 MiB".into(),
        Some(n) if n.fract() != 0. => format!("{n:.1} MiB"),
        Some(n) => format!("{n:.0} MiB"),
    }
}
fn sum(rows: &[Process]) -> String {
    let known = rows.iter().filter_map(|p| p.mib).collect::<Vec<_>>();
    if known.is_empty() {
        return "—".into();
    }
    let partial = if known.len() != rows.len() { "≥" } else { "" };
    let total = known.iter().sum::<f64>();
    let text = if total >= 1024. {
        format!("{:.2} GiB", total / 1024.)
    } else {
        size(Some(total))
    };
    format!("{partial}{text}")
}
pub(crate) fn attach(s: &mut Snapshot, log: &str) {
    let mut raw = BTreeMap::<(&str, u32), Parts>::new();
    for line in log.lines().filter(|l| l.starts_with("PROC|")) {
        let fields = line.split('|').collect::<Vec<_>>();
        let ["PROC", key, pid, mem, cg, name, part, src] = fields.as_slice() else {
            continue;
        };
        let Ok(pid) = pid.parse::<u32>() else {
            continue;
        };
        if pid == 0
            || !matches!(*src, "smi" | "kfd")
            || part.len() > 32
            || !part.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        {
            continue;
        }
        let entry = raw.entry((key, pid)).or_default();
        if *src == "kfd" && !entry.kfd {
            entry.kfd = true;
            entry.values.clear()
        }
        if entry.kfd && *src != "kfd" {
            continue;
        }
        entry.name = name.trim();
        entry.owner = cg;
        let value = mem
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.);
        entry
            .values
            .entry(part)
            .and_modify(|v| {
                if *v != value {
                    *v = None
                }
            })
            .or_insert(value);
    }
    let mut lookup = BTreeMap::new();
    for (i, d) in s.devices.iter().enumerate() {
        lookup
            .entry(d.key.as_str())
            .and_modify(|id| *id = None)
            .or_insert(Some(i));
    }
    let mut grouped = BTreeMap::<(usize, &str), Vec<Process>>::new();
    for ((key, pid), p) in raw {
        let name = if p.name.is_empty() {
            "—".into()
        } else {
            p.name
                .chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect::<String>()
        };
        let mib = p.values.into_values().sum::<Option<f64>>();
        let Some(&Some(i)) = lookup.get(key) else {
            s.unmapped
                .push(format!("{key} · PID {pid} {name} · {}", size(mib)));
            continue;
        };
        grouped
            .entry((i, p.owner))
            .or_default()
            .push(Process { pid, name, mib });
    }
    drop(lookup);
    for ((i, owner), mut rows) in grouped {
        rows.sort_by(|a, b| {
            b.mib
                .partial_cmp(&a.mib)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let usage = sum(&rows);
        let mut matches = s.containers.iter_mut().filter(|c| {
            c.id == owner && !owner.is_empty() && matches!(c.status.as_str(), "running" | "paused")
        });
        let label = if let (Some(c), None) = (matches.next(), matches.next()) {
            let vendor = match s.devices[i].key.split('-').next().unwrap_or("") {
                "AMD" => "AMD",
                "DCU" => "DCU",
                "NPU" => "NPU",
                "XPU" => "XPU",
                "MLU" => "MLU",
                _ => "NV",
            };
            let text = format!("{vendor} {} {usage}", s.gpus[i][0]);
            if c.vram == "—" {
                c.vram = text
            } else {
                c.vram.push_str(&format!("  ·  {text}"))
            }
            format!("{} · {}", c.name, c.engine)
        } else if owner == "host" {
            "宿主机".into()
        } else if owner.len() == 64 && owner.bytes().all(|b| b.is_ascii_hexdigit()) {
            format!("容器 {}…", &owner[..12])
        } else {
            "归属未知".into()
        };
        let card = &mut s.devices[i];
        card.count += rows.len();
        card.owners.push(Owner {
            label,
            usage,
            processes: rows,
        });
    }
    for d in &mut s.devices {
        d.owners.sort_by_key(|g| {
            std::cmp::Reverse(g.processes.iter().filter_map(|p| p.mib).sum::<f64>() as u64)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_index_distinct_cards_and_pids() {
        let id = "f".repeat(64);
        let mut log = format!("BOX|docker|{id}|train|running\n");
        for (i, kind) in ["GPU", "AMD", "DCU", "NPU", "XPU", "MLU"]
            .into_iter()
            .enumerate()
        {
            log += &format!(
                "GPU|0|{kind}-0|{kind}|40|4096|8192|40|80|35\nPROC|{kind}-0|19|{}|{id}|python|0|smi\n",
                i + 1
            );
        }
        log += &format!(
            "PROC|AMD-0|19|1024|{id}|python|0|kfd\nPROC|AMD-0|19|2|{id}|python|0|smi\nPROC|NPU-0|19|20|{id}|python|1|smi\nPROC|NPU-0|19|20|{id}|python|1|smi\nPROC|NPU-0|22|36|{id}|worker|0|smi\nPROC|NPU-0|24|-|?|other|0|smi\nPROC|KFD-123|23|1|?|other|0|kfd\n"
        );
        let s = Snapshot::parse(&log);
        assert_eq!(s.devices.len(), 6);
        for (i, n) in [1., 1024., 3., 36., 5., 6.].into_iter().enumerate() {
            assert_eq!(s.devices[i].owners[0].processes[0].mib, Some(n))
        }
        assert_eq!(s.devices[3].count, 3);
        assert_eq!(s.devices[3].owners[0].usage, "60 MiB");
        assert_eq!(s.devices[3].owners[1].usage, "—");
        assert!(s.containers[0].vram.contains("NPU #0 60 MiB"));
        assert_eq!(s.unmapped.len(), 1);
    }
}
