//! Convert read-only vendor CLI tables to the same protocol as NVIDIA and DRM.
//! Unsupported fields remain empty; percentages are never used as capacities.
use std::collections::BTreeMap;
use std::fmt::Write;

fn field(s: &str) -> &str {
    let v = s.trim().trim_end_matches(['%', 'C', 'c', 'W']);
    if v.parse::<f64>().is_ok_and(|n| n.is_finite() && n >= 0.) {
        v
    } else {
        ""
    }
}
fn pair(s: &str) -> Option<(&str, &str)> {
    let (a, b) = s.split_once('/')?;
    let a = field(a);
    let b = field(b);
    (!a.is_empty() && !b.is_empty()).then_some((a, b))
}
fn index(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}
#[derive(Default)]
struct Card {
    id: String,
    model: String,
    util: String,
    mem: String,
    total: String,
    watts: String,
    cap: String,
    temp: String,
}
impl Card {
    fn emit(&self, out: &mut String, kind: &str) {
        if self.id.is_empty() {
            return;
        }
        let _ = writeln!(
            out,
            "GPU|{}|{}-{}|{}|{}|{}|{}|{}|{}|{}",
            self.id,
            kind,
            self.id,
            self.model,
            self.util,
            self.mem,
            self.total,
            self.watts,
            self.cap,
            self.temp
        );
    }
}
pub(crate) fn normalize(raw: &str) -> String {
    let mut out = String::new();
    let mut table = "";
    let mut npu = None::<Card>;
    let mut board = None::<Card>;
    let mut headers = Vec::new();
    let mut amd_current = None;
    let mut amd = BTreeMap::<&str, Card>::new();
    let mut xpu_header = false;
    let mut dual_memory = false;
    let mut detected = std::collections::BTreeSet::new();
    let mut parsed = std::collections::BTreeSet::new();
    for line in raw.lines() {
        let Some((kind, row)) = line.strip_prefix("ACC|").and_then(|s| s.split_once('|')) else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        // probe.sh streams one vendor table at a time. A truncated table
        // must not supply a pending board or column layout to the next CLI.
        if kind != table {
            table = kind;
            npu = None;
            board = None;
            headers.clear();
            amd_current = None;
            xpu_header = false;
            dual_memory = false;
        }
        detected.insert(kind);
        let cols: Vec<_> = row
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        let first: Vec<_> = cols[0].split_whitespace().collect();
        if first.is_empty() {
            continue;
        }
        match kind {
            "DCU" => {
                if first.contains(&"VRAM%") && (first.contains(&"DCU%") || first.contains(&"GPU%"))
                {
                    headers = first;
                    continue;
                }
                if !index(first[0]) || headers.is_empty() {
                    continue;
                }
                let get = |labels: &[&str]| {
                    headers
                        .iter()
                        .position(|k| labels.contains(k))
                        .and_then(|i| first.get(i))
                        .map(|s| field(s))
                        .unwrap_or("")
                };
                let mem = get(&["VRAM%"]);
                let c = Card {
                    id: first[0].into(),
                    model: "海光 DCU".into(),
                    util: get(&["DCU%", "GPU%"]).into(),
                    mem: if mem.is_empty() {
                        String::new()
                    } else {
                        format!("{mem}%")
                    },
                    watts: get(&["AvgPwr", "Power", "Pwr"]).into(),
                    cap: get(&["PwrCap"]).into(),
                    temp: get(&["Temp"]).into(),
                    ..Default::default()
                };
                c.emit(&mut out, kind);
                parsed.insert(kind);
            }
            "NPU" if cols.len() >= 3 => {
                if cols[2].contains("AICore") {
                    npu = None;
                    dual_memory = cols[2].contains("HBM") && cols[2].contains("Memory-Usage");
                    continue;
                }
                if !index(first[0]) {
                    continue;
                }
                let values: Vec<_> = cols[2].split_whitespace().collect();
                if first.len() > 1
                    && (!index(first[1]) || first[1].len() >= 3)
                    && !cols[1].contains(':')
                    && values.len() >= 2
                {
                    npu = Some(Card {
                        id: first[0].into(),
                        model: format!("昇腾 {}", first[1..].join(" ")),
                        watts: field(values[0]).into(),
                        temp: field(values[1]).into(),
                        ..Default::default()
                    });
                } else if let Some(mut c) = npu.take()
                    && values.len() >= 2
                {
                    c.util = field(values[0]).into();
                    let data = values[1..].join(" ");
                    let mut it = data.split('/').rev();
                    if let (Some(b), Some(a)) = (it.next(), it.next()) {
                        let (m, t) = (field(a.split_whitespace().last().unwrap_or("")), field(b));
                        if !dual_memory || data.matches('/').count() > 1 || data.starts_with("NA ")
                        {
                            c.mem = m.into();
                            c.total = t.into();
                        }
                    }
                    c.emit(&mut out, kind);
                    parsed.insert(kind);
                }
            }
            "XPU" | "MLU" if cols.len() >= 3 => {
                if cols[1].contains("Memory-Usage") {
                    board = None;
                }
                if row.contains("XPU-Util") || row.contains("KUNLUNXIN") {
                    xpu_header = true
                }
                if kind == "XPU" && !xpu_header {
                    continue;
                }
                if index(first[0])
                    && first.len() >= 2
                    && (kind == "XPU" || first.iter().any(|s| s.starts_with("MLU")))
                {
                    let model = if kind == "XPU" {
                        format!(
                            "昆仑芯 {}",
                            first[1..]
                                .iter()
                                .copied()
                                .take_while(|s| !matches!(*s, "N/A" | "On" | "Off"))
                                .collect::<Vec<_>>()
                                .join(" ")
                        )
                    } else {
                        format!(
                            "寒武纪 {}",
                            first.iter().find(|s| s.starts_with("MLU")).unwrap()
                        )
                    };
                    let util = if kind == "MLU" {
                        field(cols[2].split_whitespace().next().unwrap_or(""))
                    } else {
                        ""
                    };
                    board = Some(Card {
                        id: first[0].into(),
                        model,
                        util: util.into(),
                        ..Default::default()
                    });
                } else if cols[1].contains("MiB")
                    && let Some(mut c) = board.take()
                {
                    let mem = cols[1].replace("MiB", "").replace(' ', "");
                    if let Some((m, t)) = pair(&mem) {
                        c.mem = m.into();
                        c.total = t.into()
                    }
                    if kind == "XPU" {
                        c.util = field(cols[2].split_whitespace().next().unwrap_or("")).into()
                    }
                    c.temp = first
                        .iter()
                        .find(|t| t.ends_with('C'))
                        .map(|t| field(t))
                        .unwrap_or("")
                        .into();
                    let power = cols[0].replace(" W", "W");
                    if let Some((a, b)) = power.split_once("W/").or_else(|| power.split_once("W /"))
                    {
                        c.watts = field(a.split_whitespace().last().unwrap_or("")).into();
                        c.cap = field(b).into();
                    }
                    c.emit(&mut out, kind);
                    parsed.insert(kind);
                }
            }
            "AMD" => {
                if let Some((k, raw)) = row.trim().split_once(':')
                    && !k.starts_with("GPU[")
                {
                    let v = raw.split_whitespace().next().unwrap_or("");
                    if k == "GPU" {
                        amd_current = index(v).then_some(v);
                        continue;
                    }
                    if let Some(id) = amd_current
                        && !field(v).is_empty()
                    {
                        let c = amd.entry(id).or_insert_with(|| Card {
                            id: id.into(),
                            model: "AMD".into(),
                            ..Default::default()
                        });
                        let val = field(v).to_string();
                        match k {
                            "GFX_ACTIVITY" => c.util = val,
                            "CURRENT_SOCKET_POWER" | "AVERAGE_SOCKET_POWER" | "SOCKET_POWER" => {
                                c.watts = val
                            }
                            "EDGE" | "EDGE_TEMPERATURE" => c.temp = val,
                            "HOTSPOT" if c.temp.is_empty() => c.temp = val,
                            "TOTAL_VRAM" | "VRAM_TOTAL"
                                if raw.contains("MB") || raw.contains("MiB") =>
                            {
                                c.total = val
                            }
                            "USED_VRAM" | "VRAM_USED"
                                if raw.contains("MB") || raw.contains("MiB") =>
                            {
                                c.mem = val
                            }
                            _ => (),
                        }
                    }
                    continue;
                }
                if let Some((id, rest)) = row
                    .trim()
                    .strip_prefix("GPU[")
                    .and_then(|s| s.split_once(']'))
                    && index(id)
                {
                    let Some((label, v)) = rest.rsplit_once(':') else {
                        continue;
                    };
                    let v = field(v);
                    if v.is_empty() {
                        continue;
                    }
                    let c = amd.entry(id).or_insert_with(|| Card {
                        id: id.into(),
                        model: "AMD ROCm".into(),
                        ..Default::default()
                    });
                    let label = label.to_ascii_lowercase();
                    if label.contains("gpu use") {
                        c.util = v.into()
                    } else if label.contains("temperature") && c.temp.is_empty() {
                        c.temp = v.into()
                    } else if label.contains("power") && !label.contains("cap") {
                        c.watts = v.into()
                    } else if label.contains("vram") && label.contains("total memory (b)") {
                        c.total = (v.parse::<f64>().unwrap() / 1048576.).to_string()
                    } else if label.contains("vram") && label.contains("used memory (b)") {
                        c.mem = (v.parse::<f64>().unwrap() / 1048576.).to_string()
                    }
                }
            }
            _ => (),
        }
    }
    for c in amd.values() {
        c.emit(&mut out, "AMD");
        parsed.insert("AMD");
    }
    for k in detected.difference(&parsed) {
        let _ = writeln!(out, "{k} 未解析到设备，请检查驱动、权限和工具版本");
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::monitor::Snapshot;
    #[test]
    fn amd_smi() {
        let s = Snapshot::parse(
            "ACC|AMD|GPU: 2\nACC|AMD|  GFX_ACTIVITY: 49 %\nACC|AMD|  CURRENT_SOCKET_POWER: 235 W\nACC|AMD|  TOTAL_VRAM: 65536 MB\nACC|AMD|  USED_VRAM: 32768 MB\n",
        );
        assert_eq!(s.gpus[0], ["#2", "49%", "50%", "235 W", "—"]);
    }
    #[test]
    fn truncated_xpu_cannot_create_an_mlu_owner() {
        let s = Snapshot::parse(concat!(
            "ACC|XPU|| Fan Temp | Memory-Usage | XPU-Util |\n",
            "ACC|XPU|| 0 P800 OAM N/A | 0000:02:00.0 | 0 |\n",
            "ACC|MLU|| 0% 44C 111 W/ 250 W | 8192 MiB/ 16384 MiB | FULL Default |\n",
            "PROC|MLU-0|42|256|host|worker|0|smi\n",
            "ACC|MLU|| 1 / MLU370-X8 v1.0 | 0000:09:00.0 | 43% N/A |\n",
            "ACC|MLU|| 0% 42C 111 W/ 250 W | 4096 MiB/ 16384 MiB | FULL Default |\n",
        ));
        assert_eq!(s.models, ["寒武纪 MLU370-X8"]);
        assert_eq!(s.devices[0].key, "MLU-1");
        assert_eq!(s.devices[0].count, 0);
        assert_eq!(s.unmapped.len(), 1);
        assert!(s.unmapped[0].contains("MLU-0"));
    }
    #[test]
    fn new_headers_discard_incomplete_boards() {
        let s = Snapshot::parse(concat!(
            "ACC|NPU|| 0 910B2 | OK | 260.3 58  1 / 2 |\n",
            "ACC|NPU|| Chip | Bus-Id | AICore(%) HBM-Usage(MB) |\n",
            "ACC|NPU|| 0 | 0000:51:00.0 | 89 32768 / 65536 |\n",
            "ACC|MLU|| 0 / MLU370-X8 v1.0 | 0000:09:00.0 | 43% N/A |\n",
            "ACC|MLU|| Fan Temp | Memory-Usage | MLU-Util |\n",
            "ACC|MLU|| 0% 44C 111 W/ 250 W | 8192 MiB/ 16384 MiB | FULL Default |\n",
        ));
        assert!(s.devices.is_empty());
    }
    #[test]
    fn mixed_devices() {
        let s = Snapshot::parse(concat!(
            "GPU|0|uuid|NVIDIA H100|60|1024|81920|305|700|42\n",
            "ACC|AMD|GPU[0] : GPU use (%): 86\n",
            "ACC|AMD|GPU[0] : VRAM Total Memory (B): 1073741824\n",
            "ACC|AMD|GPU[0] : VRAM Total Used Memory (B): 536870912\n",
            "ACC|DCU|DCU Temp AvgPwr Perf PwrCap VRAM% DCU% Mode\n",
            "ACC|DCU|0 42.0c 188.0W auto 400.0W 41% 71% auto\n",
            "ACC|NPU|| Chip | Bus-Id | AICore(%) Memory-Usage(MB) HBM-Usage(MB) |\n",
            "ACC|NPU|| 0 910B2 | OK | 260.3 58  1 / 2 |\n",
            "ACC|NPU|| 0 | 0000:51:00.0 | 89 123 / 900 32768/ 65536 |\n",
            "ACC|XPU|| Fan Temp | Memory-Usage | XPU-Util |\n",
            "ACC|XPU|| 0 P800 OAM N/A | 0000:02:00.0 | 0 |\n",
            "ACC|XPU|| N/A 48C N/A 152W / 400W | 24576MiB / 98304MiB | 57% Default |\n",
            "ACC|XPU|| | 1MiB / 96MiB | Disabled |\n",
            "ACC|MLU|| 0 / MLU370-X8 v1.0 | 0000:09:00.0 | 43% N/A |\n",
            "ACC|MLU|| 0% 44C 111 W/ 250 W | 8192 MiB/ 16384 MiB | FULL Default |\n"
        ));
        assert_eq!(s.models.len(), 6);
        assert_eq!(s.gpus[1], ["#0", "71%", "41%", "188 W", "42°C"]);
        assert_eq!(s.gpus[2], ["#0", "89%", "50%", "260 W", "58°C"]);
        assert_eq!(s.gpus[3], ["#0", "57%", "25%", "152 W", "48°C"]);
        assert_eq!(s.gpus[4], ["#0", "43%", "50%", "111 W", "44°C"]);
        assert_eq!(s.gpus[5][2], "50%");
        assert_eq!(s.total, "—");
    }
    #[test]
    fn ascend_memory_only_and_unknown() {
        let a = Snapshot::parse(
            "ACC|NPU|| 2 310P | OK | NA 50 NA |\nACC|NPU|| 0 0 | NA | 8 1024 / 4096 |\nACC|XPU|Intel XPU Manager",
        );
        assert_eq!(a.gpus[0], ["#2", "8%", "25%", "—", "50°C"]);
        assert_eq!(a.gpus.len(), 1);
        assert!(a.notes.iter().any(|n| n.contains("XPU")));
    }
}
