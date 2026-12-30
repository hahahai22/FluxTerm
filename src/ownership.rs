//! Join only exact device keys and complete cgroup IDs. Never divide a PID-wide
//! memory number among GPUs. KFD supersedes CLI data for the same card and PID.
use crate::monitor::Snapshot;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub mib: Option<f64>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Owner {
    /// Index in this snapshot's final container list, only for an exact,
    /// unambiguous full-ID match. Never identify containers by display name.
    pub container: Option<usize>,
    /// True only for an explicit host cgroup, never inferred from a missing ID.
    pub host: bool,
    pub label: String,
    pub usage: String,
    pub processes: Vec<Process>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub key: String,
    /// Direct device reading. A utilization percentage cannot be reconciled
    /// with process byte counts, even when total capacity is available.
    pub used_mib: Option<f64>,
    pub owners: Vec<Owner>,
    pub count: usize,
}
#[derive(Default)]
struct Parts<'a> {
    kfd: bool,
    name: &'a str,
    has_owner: bool,
    values: BTreeMap<&'a str, Option<f64>>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Origin<'a> {
    Unknown,
    Host,
    Container(&'a str),
    Conflict,
}

impl<'a> Origin<'a> {
    fn observed(cgroup: &'a str) -> Option<Self> {
        match cgroup {
            "host" => Some(Self::Host),
            id if id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()) => {
                Some(Self::Container(id))
            }
            _ => None,
        }
    }
}

/// A single placeholder still isn't a device identity. Preserve the original
/// key for exact joins; this predicate only rejects unusable identifiers.
pub fn usable_key(key: &str) -> bool {
    let value = key.trim().trim_matches(['[', ']']).trim();
    !value.is_empty() && !key.chars().any(char::is_control)
        && !["-", "—", "?", "n/a", "na", "none", "null", "unknown", "not supported"]
            .iter().any(|s| value.eq_ignore_ascii_case(s))
}

pub fn size(mib: Option<f64>) -> String {
    match mib {
        None => "—".into(),
        Some(n) if n > 0. && n < 1. => "<1 MiB".into(),
        Some(n) if n.fract() != 0. => format!("{n:.1} MiB"),
        Some(n) => format!("{n:.0} MiB"),
    }
}
/// Round complete totals normally, but never round a lower bound upwards.
pub fn format_total(mib: f64, known: usize, count: usize, decimals: usize) -> String {
    let partial = known < count;
    if known == 0 || !mib.is_finite() || mib < 0. || (partial && mib == 0.) {
        return "—".into();
    }
    if partial && mib < 1. {
        return ">0 MiB".into();
    }
    let prefix = if partial { "≥" } else { "" };
    let value = if mib >= 1024. {
        let decimals = decimals.min(2);
        let scale = 10_f64.powi(decimals as i32);
        let gib = mib / 1024.;
        let gib = if partial { (gib * scale).floor() / scale } else { gib };
        format!("{gib:.decimals$} GiB")
    } else {
        size(Some(if partial { (mib * 10.).floor() / 10. } else { mib }))
    };
    format!("{prefix}{value}")
}

fn sum(rows: &[Process]) -> String {
    let mut known = 0;
    let mut total = 0.;
    for mib in rows.iter().filter_map(|p| p.mib) {
        known += 1;
        total += mib;
    }
    format_total(total, known, rows.len(), 2)
}
pub(crate) fn attach(s: &mut Snapshot, log: &str) {
    let mut raw = BTreeMap::<(&str, u32), Parts>::new();
    // PIDs are host-local and may be reused. Never carry this map into
    // another sample, and never infer ownership for an unobserved card.
    let mut origins = HashMap::<u32, Origin>::new();
    let mut fields = Vec::<&str>::with_capacity(9);
    for line in log.lines().filter(|l| l.starts_with("PROC|")) {
        fields.clear();
        fields.extend(line.split('|').take(9));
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
        let entry = raw.entry((*key, pid)).or_default();
        // Source priority applies to memory readings, not to identity.
        // If observations disagree, exclude this PID from all container
        // totals while retaining its per-card memory and process rows.
        if let Some(origin) = Origin::observed(*cg) {
            entry.has_owner = true;
            origins.entry(pid).and_modify(|current| {
                if *current != origin {
                    *current = Origin::Conflict;
                }
            }).or_insert(origin);
        }
        if *src == "kfd" && !entry.kfd {
            entry.kfd = true;
            entry.values.clear()
        }
        if entry.kfd && *src != "kfd" {
            continue;
        }
        entry.name = (*name).trim();
        let value = mem
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.);
        entry
            .values
            .entry(*part)
            .and_modify(|v| {
                if *v != value {
                    *v = None
                }
            })
            .or_insert(value);
    }
    if raw.is_empty() {
        return;
    }
    let mut lookup = BTreeMap::new();
    for (i, d) in s.devices.iter().enumerate() {
        if !usable_key(&d.key) {
            continue;
        }
        lookup
            .entry(d.key.as_str())
            .and_modify(|id| *id = None)
            .or_insert(Some(i));
    }
    let mut grouped = BTreeMap::<(usize, Origin), Vec<Process>>::new();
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
        let origin = if p.has_owner { origins[&pid] } else { Origin::Unknown };
        grouped
            .entry((i, origin))
            .or_default()
            .push(Process { pid, name, mib });
    }
    drop(lookup);
    // Borrow the full IDs from the sample. Count active matches once across
    // all cards so a shared ID can never be assigned to the wrong engine.
    let mut matches = HashMap::<&str, (usize, usize)>::new();
    for &(_, owner) in grouped.keys() {
        if let Origin::Container(id) = owner {
            matches.entry(id).or_default();
        }
    }
    for (i, c) in s.containers.iter().enumerate() {
        if matches!(c.status.as_str(), "running" | "paused")
            && let Some((index, count)) = matches.get_mut(c.id.as_str())
        {
            *index = i;
            *count += 1;
        }
    }
    if matches.values().any(|&(_, count)| count > 1) {
        s.warnings.push("容器 ID 匹配多条运行记录，相关显存未分配到容器".into());
    }
    for ((i, owner), mut rows) in grouped {
        rows.sort_by(|a, b| {
            b.mib
                .partial_cmp(&a.mib)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let usage = sum(&rows);
        let container = match owner {
            Origin::Container(id) => matches.get(id).and_then(|&(i, n)| (n == 1).then_some(i)),
            _ => None,
        };
        let label = if let Some(index) = container {
            let c = &mut s.containers[index];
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
        } else {
            match owner {
                Origin::Host => "宿主机".into(),
                Origin::Unknown => "归属未知".into(),
                Origin::Conflict => "归属冲突".into(),
                Origin::Container(id) if matches[id].1 == 0 => {
                    format!("容器 {}… · 未匹配", &id[..12])
                }
                Origin::Container(id) => format!("容器 {}…", &id[..12]),
            }
        };
        let card = &mut s.devices[i];
        card.count += rows.len();
        card.owners.push(Owner {
            container,
            host: owner == Origin::Host,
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
    fn partial_totals_never_overstate_known_memory() {
        assert_eq!(format_total(0., 0, 2, 2), "—");
        assert_eq!(format_total(0., 1, 2, 2), "—");
        assert_eq!(format_total(0., 2, 2, 2), "0 MiB");
        assert_eq!(format_total(0.5, 1, 2, 2), ">0 MiB");
        assert_eq!(format_total(0.5, 2, 2, 2), "<1 MiB");
        assert_eq!(format_total(1.99, 1, 2, 2), "≥1.9 MiB");
        assert_eq!(format_total(1023.99, 1, 2, 2), "≥1023.9 MiB");
        assert_eq!(format_total(2047.99, 1, 2, 2), "≥1.99 GiB");
        assert_eq!(format_total(2047.99, 1, 2, 1), "≥1.9 GiB");
        assert_eq!(format_total(2047.99, 2, 2, 2), "2.00 GiB");
    }

    #[test]
    fn placeholders_and_duplicate_keys_keep_processes_unmapped() {
        let id = "c".repeat(64);
        for key in ["", "  ", "-", "—", "?", "N/A", "[n/a]", " Unknown ", "[Not Supported]"] {
            assert!(!usable_key(key));
            let s = Snapshot::parse(&format!(
                "BOX|docker|{id}|train|running\nGPU|0|{key}|H100|40|512|8192|50|80|33\n\
                 PROC|{key}|12|256|{id}|worker|0|smi"
            ));
            assert!(s.devices[0].owners.is_empty());
            assert_eq!(s.unmapped.len(), 1);
            assert_eq!(s.containers[0].vram, "—");
        }
        let s = Snapshot::parse("GPU|0|same|H100|40|512|8192|50|80|33\n\
            GPU|1|same|H100|40|512|8192|50|80|33\nPROC|same|12|256|host|task|0|smi");
        assert_eq!(s.unmapped.len(), 1);
        assert!(s.devices.iter().all(|d| d.count == 0));
    }

    #[test]
    fn conflicting_pid_never_credits_a_container_in_either_order() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let setup = format!("BOX|docker|{a}|train|running\nBOX|podman|{b}|dev|running\n\
            GPU|0|AMD-0|MI|30|1024|8192|90|100|45\nGPU|1|AMD-1|MI|30|1024|8192|90|100|45\n");
        let rows = [
            format!("PROC|AMD-0|12|16|{a}|worker|0|smi"),
            format!("PROC|AMD-0|12|32|{b}|worker|0|kfd"),
            format!("PROC|AMD-1|12|64|{a}|worker|0|smi"),
        ];
        let s = Snapshot::parse(&format!("{setup}{}", rows.join("\n")));
        let mut reversed = rows;
        reversed.reverse();
        assert_eq!(s, Snapshot::parse(&format!("{setup}{}", reversed.join("\n"))));
        assert!(s.containers.iter().all(|c| c.vram == "—"));
        for (card, mib) in s.devices.iter().zip([32., 64.]) {
            assert_eq!(card.count, 1);
            assert_eq!(card.owners[0].processes[0].mib, Some(mib));
            assert_eq!(card.owners[0].label, "归属冲突");
            assert_eq!(card.owners[0].container, None);
        }
        let s = Snapshot::parse(&format!("{setup}{}\nPROC|AMD-1|12|64|host|worker|0|smi", reversed[2]));
        assert!(s.devices.iter().all(|d| d.owners[0].label == "归属冲突"));
    }

    #[test]
    fn missing_evidence_is_never_copied_from_another_card() {
        let id = "a".repeat(64);
        let other = "c".repeat(64);
        let s = Snapshot::parse(&format!(
            "BOX|docker|{id}|train|running\nGPU|0|a|H100|40|512|8192|50|80|33\n\
             GPU|1|b|H100|40|512|8192|50|80|33\nPROC|a|19|256|{id}|worker|0|smi\n\
             PROC|b|19|128|?|worker|0|smi\nPROC|b|20|64|host|task|0|smi\n\
             PROC|b|21|32|{other}|task|0|smi"
        ));
        assert_eq!(s.containers[0].vram, "NV #0 256 MiB");
        let owners = &s.devices[1].owners;
        assert_eq!(owners[0].label, "归属未知");
        assert_eq!(owners[1].label, "宿主机");
        assert_eq!(owners[2].label, "容器 cccccccccccc… · 未匹配");
        assert_eq!(owners.iter().map(|o| o.host).collect::<Vec<_>>(), [false, true, false]);
        assert!(owners.iter().all(|o| o.container.is_none()));
    }

    #[test]
    fn ambiguous_active_ids_do_not_receive_vram() {
        let id = "a".repeat(64);
        let log = format!(
            "GPU|0|gpu-0|H100|50|4096|8192|80|150|45\n\
             PROC|gpu-0|12|256|{id}|worker|0|smi\n\
             BOX|docker|{id}|first|running\n\
             BOX|podman|{id}|second|paused"
        );
        let s = Snapshot::parse(&log);
        assert!(s.containers.iter().all(|c| c.vram == "—"));
        assert_eq!(s.devices[0].owners[0].label, "容器 aaaaaaaaaaaa…");
        assert_eq!(s.devices[0].owners[0].container, None);
        let s = Snapshot::parse(&log.replace("first|running", "first|exited"));
        assert_eq!(s.devices[0].owners[0].label, "second · podman");
        assert_eq!(s.devices[0].owners[0].container, Some(1));
        assert_eq!(s.containers[1].vram, "NV #0 256 MiB");
    }
    #[test]
    fn owner_indices_follow_final_order_and_distinguish_engines() {
        let podman = "a".repeat(64);
        let docker = "b".repeat(64);
        let stopped = "c".repeat(64);
        let s = Snapshot::parse(&format!(
            "BOX|docker|{stopped}|old|exited\nBOX|podman|{podman}|serve|running\n\
             BOX|docker|{docker}|serve|running\nGPU|0|gpu-0|H100|50|4096|8192|80|150|45\n\
             PROC|gpu-0|12|256|{docker}|worker|0|smi\nPROC|gpu-0|13|128|{podman}|worker|0|smi"
        ));
        let owners = &s.devices[0].owners;
        assert_eq!(s.containers[owners[0].container.unwrap()].engine, "docker");
        assert_eq!(s.containers[owners[1].container.unwrap()].engine, "podman");
        assert_eq!(s.containers[2].name, "old");
    }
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
