//! A reverse index for one host snapshot. Never join by container name,
//! display number, device order, or a PID from an earlier sample.
use fluxterm::{
    monitor::Snapshot,
    ownership::{format_total, usable_key},
};
use std::collections::HashMap;

#[derive(Clone, Default, PartialEq, Debug)]
pub(super) enum Scope {
    #[default]
    Machine,
    Card(String),
    Unlinked,
}

#[derive(Default)]
pub(super) struct Breakdown {
    pub total: Option<String>,
    pub cards: Vec<(usize, String)>,
}

pub(super) struct Card {
    pub label: String,
    pub count: usize,
    pub unique: bool,
    pub delta: Option<String>,
}

#[derive(Default)]
pub(super) struct Index {
    pub scope: Scope,
    pub cards: Vec<Card>,
    pub rows: Vec<usize>,
    pub entries: Vec<Breakdown>,
    pub unlinked: usize,
    /// Missing ownership evidence, independent of missing memory values.
    pub incomplete: bool,
}

fn vendor(key: &str) -> &'static str {
    match key.split('-').next() {
        Some("AMD") => "AMD",
        Some("DCU") => "DCU",
        Some("NPU") => "NPU",
        Some("XPU") => "XPU",
        Some("MLU") => "MLU",
        Some("GPU" | "NV" | "MIG") => "NV",
        _ => "GPU",
    }
}

fn suffix(key: &str) -> &str {
    key.char_indices().rev().nth(5).map_or(key, |(i, _)| &key[i..])
}

impl Index {
    pub fn usage(&self, i: usize) -> Option<&str> {
        self.entries.get(i)?.total.as_deref()
    }

    pub fn sample(&mut self, s: &Snapshot) {
        self.cards.clear();
        self.incomplete = s.devices.is_empty() || !s.unmapped.is_empty() || !s.error.is_empty()
            || s.warnings.iter().any(|w| {
                // A failed stats query only affects CPU/RAM, not the container list.
                !w.starts_with("docker stats ") && !w.starts_with("podman stats ")
            });
        self.entries = (0..s.containers.len()).map(|_| Breakdown::default()).collect();
        let mut identities = HashMap::new();
        let mut labels = HashMap::<String, Vec<usize>>::new();
        let mut totals = vec![(0., 0, 0); s.containers.len()];
        for (i, d) in s.devices.iter().enumerate() {
            let label = format!("{} {}", vendor(&d.key), s.gpus[i][0]);
            *identities.entry(&d.key).or_insert(0usize) += 1;
            labels.entry(label.clone()).or_default().push(i);
            self.cards.push(Card { label, count: 0, unique: false, delta: None });
        }
        // Same vendor and ordinal: shorten UUIDs only for display. If their
        // tails also collide, rank by full key so reordering is harmless.
        for (label, mut indices) in labels {
            if indices.len() < 2 { continue; }
            indices.sort_unstable_by_key(|&i| &s.devices[i].key);
            let mut tails = HashMap::new();
            for &i in &indices {
                *tails.entry(suffix(&s.devices[i].key)).or_insert(0usize) += 1;
            }
            for (rank, i) in indices.into_iter().enumerate() {
                let key = &s.devices[i].key;
                if !usable_key(key) || identities[key] != 1 { continue; }
                let tail = suffix(key);
                self.cards[i].label = if tails[tail] == 1 {
                    format!("{label} · {tail}")
                } else {
                    format!("{label} · {tail}-{}", rank + 1)
                };
            }
        }
        for (i, d) in s.devices.iter().enumerate() {
            let card = &mut self.cards[i];
            card.unique = usable_key(&d.key) && identities[&d.key] == 1;
            if !card.unique {
                self.incomplete = true;
                continue;
            }
            // Include host and unidentified processes in the device balance.
            // Sampling skew or shared pages can also produce a negative delta.
            let mut process_mib = Some(0.);
            for group in &d.owners {
                let mut known = 0;
                let mut mib = 0.;
                for p in &group.processes {
                    if let Some(n) = p.mib { known += 1; mib += n; }
                }
                process_mib = process_mib.filter(|_| known == group.processes.len()).map(|v| v + mib);
                let Some(row) = group.container else {
                    self.incomplete |= !group.host;
                    continue;
                };
                let Some(entry) = self.entries.get_mut(row) else {
                    self.incomplete = true;
                    continue;
                };
                entry.cards.push((i, format_total(mib, known, group.processes.len(), 1)));
                card.count += 1;
                totals[row].0 += mib;
                totals[row].1 += known;
                totals[row].2 += group.processes.len();
            }
            if d.count > 0 && s.unmapped.is_empty()
                && let Some((used, processes)) = d.used_mib.zip(process_mib)
            {
                let diff = used - processes;
                if diff.is_finite() && diff.abs() >= 1. {
                    let sign = if diff > 0. { "+" } else { "−" };
                    card.delta = Some(format!("{sign}{}", format_total(diff.abs(), 1, 1, 2)));
                }
            }
        }
        self.unlinked = 0;
        for (entry, (mib, known, count)) in self.entries.iter_mut().zip(totals) {
            if entry.cards.is_empty() {
                self.unlinked += 1;
            } else {
                entry.total = Some(format_total(mib, known, count, 1));
            }
        }
        self.filter(s, self.scope.clone());
    }

    pub fn filter(&mut self, s: &Snapshot, mut scope: Scope) {
        let card = if let Scope::Card(key) = &scope {
            s.devices.iter().enumerate().position(|(i, d)| self.cards[i].unique && d.key == *key)
        } else { None };
        if matches!(&scope, Scope::Card(_)) && card.is_none() {
            scope = Scope::Machine;
        }
        self.rows.clear();
        for (i, entry) in self.entries.iter().enumerate() {
            let show = match &scope {
                Scope::Machine => true,
                Scope::Unlinked => entry.cards.is_empty(),
                Scope::Card(_) => entry.cards.iter().any(|(id, _)| Some(*id) == card),
            };
            if show { self.rows.push(i); }
        }
        self.scope = scope;
    }
}

#[cfg(test)]
mod tests {
    use super::{Index, Scope, Snapshot};

    fn input() -> String {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let c = "c".repeat(64);
        format!("NODE|node-08\nBOX|docker|{a}|tp2|running\nBOX|podman|{b}|tp2|running\n\
            BOX|docker|{c}|aux|running\nGPU|0|GPU-ab|H100|51|4096|8192|95|300|40\n\
            GPU|0|NPU-0|昇腾|71|4096|8192|95|300|40\n\
            PROC|GPU-ab|10|1024|{a}|prefill|0|smi\nPROC|GPU-ab|11|512|{a}|decode|0|smi\n\
            PROC|GPU-ab|21|256|{b}|inference|0|smi\nPROC|NPU-0|11|512|{a}|decode|0|smi\n\
            PROC|NPU-0|44|256|host|service|0|smi\nPROC|NPU-0|45|128|?|worker|0|smi")
    }
    #[test]
    fn device_balance_uses_all_processes_and_never_charges_a_container() {
        let mut m = Index::default();
        let s = Snapshot::parse(&input());
        m.sample(&s);
        assert_eq!(m.cards[0].delta.as_deref(), Some("+2.25 GiB"));
        // NPU 0 uses 512 MiB in a container, 256 on the host and 128 unknown.
        assert_eq!(m.cards[1].delta.as_deref(), Some("+3.12 GiB"));
        assert_eq!(m.usage(0), Some("2.0 GiB"));
        m.sample(&Snapshot::parse(&input().replace("|4096|8192|", "|768|8192|")));
        assert_eq!(m.cards[1].delta.as_deref(), Some("−128 MiB"));
        for raw in [
            input().replace("|4096|8192|", "|50%|8192|"),
            input().replace("|4096|8192|", "|896|8192|"),
            input().replace("|45|128|", "|45|-|"),
            format!("{}\nPROC|absent|45|128|?|task|0|smi", input()),
        ] {
            m.sample(&Snapshot::parse(&raw));
            assert_eq!(m.cards[1].delta, None);
        }
    }
    #[test]
    fn incomplete_counts_missing_ownership_not_stats_or_host_workloads() {
        let mut m = Index::default();
        let clean = input().replace("|?|", "|host|").replace("|512|", "|-|");
        let mut s = Snapshot::parse(&format!("{clean}\nERR|docker stats\nERR|podman stats"));
        for owner in &mut s.devices[1].owners {
            owner.label = "归属未知".into();
        }
        m.sample(&s);
        assert!(!m.incomplete);
        for raw in [
            input(),
            input().replace("|?|", &format!("|{}|", "d".repeat(64))),
            input().replace("|45|128|?|", "|11|128|host|"),
            format!("{clean}\nERR|nvidia-smi processes"),
            format!("{clean}\nERR|docker timeout"),
            format!("{clean}\nPROC|absent|46|128|host|worker|0|smi"),
            "GPU|0|[N/A]|H100|51|4096|8192|95|300|40".into(),
            "GPU|0|same|A|1|1|1|1|1|1\nGPU|1|same|B|1|1|1|1|1|1".into(),
            "NODE|node-08".into(),
        ] {
            m.sample(&Snapshot::parse(&raw));
            assert!(m.incomplete, "{raw}");
        }
        m.sample(&s);
        assert!(!m.incomplete);
    }

    #[test]
    fn equal_ordinals_get_short_distinct_labels_even_with_identical_tails() {
        let first = "GPU-11111111-0000-1111-aaaa-abcdef123456";
        let second = "GPU-22222222-0000-1111-aaaa-abcdef123456";
        let mut s = Snapshot::parse(&input().replace("GPU-ab", first).replace("NPU-0", second));
        let mut m = Index::default();
        m.sample(&s);
        assert_eq!(m.cards[0].label, "NV #0 · 123456-1");
        assert_eq!(m.cards[1].label, "NV #0 · 123456-2");
        m.filter(&s, Scope::Card(second.into()));
        s.devices.swap(0, 1);
        s.gpus.swap(0, 1);
        m.sample(&s);
        assert_eq!(m.cards[0].label, "NV #0 · 123456-2");
        assert_eq!(m.rows, [0]);
        assert_eq!(m.scope, Scope::Card(second.into()));
        s.devices[1].key = "GPU-本机设备一号".into();
        m.sample(&s);
        assert_eq!(m.cards[0].label, "NV #0 · 123456");
        assert_eq!(m.cards[1].label, "NV #0 · 本机设备一号");
    }

    #[test]
    fn partial_totals_match_the_card_lower_bound() {
        let mut m = Index::default();
        for (amount, expected) in [("0.1", ">0 MiB"), ("1.99", "≥1.9 MiB")] {
            let raw = input().replace("|1024|", &format!("|{amount}|")).replace("|512|", "|-|");
            let s = Snapshot::parse(&raw);
            m.sample(&s);
            assert_eq!(m.usage(0), Some(expected));
            assert_eq!(m.entries[0].cards[0].1, expected);
            let group = s.devices[0].owners.iter().find(|o| o.container == Some(0)).unwrap();
            assert_eq!(group.usage, expected);
        }
    }

    #[test]
    fn shared_card_and_multi_card_containers_keep_their_own_totals() {
        let s = Snapshot::parse(&input());
        let mut m = Index::default();
        m.sample(&s);
        assert_eq!(m.cards[0].label, "NV #0");
        assert_eq!(m.cards[1].label, "NPU #0");
        assert_eq!(m.cards[0].count, 2);
        assert_eq!(m.cards[1].count, 1);
        assert_eq!(m.usage(0), Some("2.0 GiB"));
        assert_eq!(m.entries[0].cards, [(0, "1.5 GiB".into()), (1, "512 MiB".into())]);
        assert_eq!(m.usage(1), Some("256 MiB"));
        assert_eq!(m.usage(2), None);
        m.filter(&s, Scope::Card("GPU-ab".into()));
        assert_eq!(m.rows, [0, 1]);
        m.filter(&s, Scope::Card("NPU-0".into()));
        assert_eq!(m.rows, [0]);
        assert_eq!(m.usage(0), Some("2.0 GiB"));
        m.filter(&s, Scope::Unlinked);
        assert_eq!(m.rows, [2]);
    }
    #[test]
    fn card_filter_survives_reorder_but_not_reused_numbers() {
        let mut m = Index::default();
        let mut s = Snapshot::parse(&input());
        m.sample(&s);
        m.filter(&s, Scope::Card("GPU-ab".into()));
        s.devices.swap(0,1);
        s.gpus.swap(0,1);
        m.sample(&s);
        assert_eq!(m.rows, [0,1]);
        assert_eq!(m.scope, Scope::Card("GPU-ab".into()));
        m.sample(&Snapshot::parse(&input().replace("GPU-ab", "GPU-cd")));
        assert_eq!(m.scope, Scope::Machine);
        assert_eq!(m.rows, [0,1,2]);
    }
    #[test]
    fn unknown_memory_links_the_card_without_claiming_zero() {
        let mut m = Index::default();
        let s = Snapshot::parse(&input().replace("11|512|","11|-|"));
        m.sample(&s);
        assert_eq!(m.usage(0), Some("≥1.0 GiB"));
        assert_eq!(m.entries[0].cards[1].1, "—");
        m.filter(&s, Scope::Card("NPU-0".into()));
        assert_eq!(m.rows, [0]);
        let s = Snapshot::parse("NODE|node-08\nGPU|0|NPU-0|昇腾|5|50|8192|40|300|30");
        m.sample(&s);
        assert!(m.rows.is_empty());
    }
}
