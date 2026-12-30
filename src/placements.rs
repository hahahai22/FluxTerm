//! A reverse index for one host snapshot. Never join by container name,
//! display number, device order, or a PID from an earlier sample.
use fluxterm::{monitor::Snapshot, ownership::{size, usable_key}};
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
}

#[derive(Default)]
pub(super) struct Index {
    pub scope: Scope,
    pub cards: Vec<Card>,
    pub rows: Vec<usize>,
    pub entries: Vec<Breakdown>,
    pub unlinked: usize,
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

fn amount(mib: f64, known: usize, count: usize) -> String {
    if known == 0 { return "—".into(); }
    let prefix = if known < count { "≥" } else { "" };
    let value = if mib >= 1024. {
        // For a lower bound do not round *up* beyond the known bytes.
        let gib = if known < count {
            (mib / 1024. * 10.).floor() / 10.
        } else { mib / 1024. };
        format!("{gib:.1} GiB")
    } else { size(Some(mib)) };
    format!("{prefix}{value}")
}

impl Index {
    pub fn usage(&self, i: usize) -> Option<&str> {
        self.entries.get(i)?.total.as_deref()
    }

    pub fn sample(&mut self, s: &Snapshot) {
        self.cards.clear();
        self.entries = (0..s.containers.len()).map(|_| Breakdown::default()).collect();
        let mut identities = HashMap::new();
        let mut labels = HashMap::new();
        let mut totals = vec![(0., 0, 0); s.containers.len()];
        for (i, d) in s.devices.iter().enumerate() {
            let label = format!("{} {}", vendor(&d.key), s.gpus[i][0]);
            *identities.entry(&d.key).or_insert(0usize) += 1;
            *labels.entry(label.clone()).or_insert(0usize) += 1;
            self.cards.push(Card { label, count: 0, unique: false });
        }
        for (i, d) in s.devices.iter().enumerate() {
            let card = &mut self.cards[i];
            card.unique = usable_key(&d.key) && identities[&d.key] == 1;
            if !card.unique { continue; }
            // Distinct UUIDs may share an ordinal. Show the resolved device
            // identity, never persist a filter on the display number alone.
            if labels[&card.label] > 1 {
                card.label = format!("{} · {}", card.label, d.key);
            }
            for group in &d.owners {
                let Some(row) = group.container else { continue; };
                let Some(entry) = self.entries.get_mut(row) else { continue; };
                let mut known = 0;
                let mut mib = 0.;
                for p in &group.processes {
                    if let Some(n) = p.mib { known += 1; mib += n; }
                }
                entry.cards.push((i, amount(mib, known, group.processes.len())));
                card.count += 1;
                totals[row].0 += mib;
                totals[row].1 += known;
                totals[row].2 += group.processes.len();
            }
        }
        self.unlinked = 0;
        for (entry, (mib, known, count)) in self.entries.iter_mut().zip(totals) {
            if entry.cards.is_empty() {
                self.unlinked += 1;
            } else {
                entry.total = Some(amount(mib, known, count));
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
