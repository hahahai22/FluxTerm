//! Preformat once per sample. The footer can omit low priority readings in
//! a tiny viewport, but never cuts a number in half or drops its unit.
use super::*;

#[derive(Default)]
pub(super) struct Summary {
    host: SharedString,
    endpoint: SharedString,
    fields: Vec<Field>,
    incomplete: bool,
}

struct Field {
    label: SharedString,
    value: SharedString,
    width: f32,
}

impl Summary {
    fn push(&mut self, label: impl Into<SharedString>, value: String) {
        let label = label.into();
        let cells: usize = label.chars().chain(value.chars())
            .map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
        // 12 px monospace, with a gap inside the pair and between pairs.
        let width = cells as f32 * 7.6 + 16.;
        self.fields.push(Field { label, value: value.into(), width });
    }

    pub(super) fn new(host: &str, info: &Snapshot) -> Self {
        let endpoint = if info.node.is_empty() || info.node == host {
            host.to_owned()
        } else {
            format!("{host} · {}", info.node)
        };
        let mut s = Self {
            host: host.to_owned().into(),
            endpoint: endpoint.into(),
            incomplete: !info.warnings.is_empty(),
            fields: Vec::with_capacity(5),
        };
        if !info.gpus.is_empty() {
            s.push(format!("{}卡峰值", info.gpus.len()), info.peak_utilization());
            let memory = info.total.strip_suffix(" GiB").map(|pair| {
                let number = |n: &str| n.trim().strip_suffix(".0").unwrap_or(n.trim()).to_owned();
                let parts = pair.split('/').map(number).collect::<Vec<_>>();
                format!("{} GiB", parts.join("/"))
            }).unwrap_or_else(|| info.total.clone());
            s.push("显存", memory);
        }
        s.push("CPU", info.cpu.clone());
        s.push("内存", info.ram.clone());
        if !info.engines.is_empty() {
            s.push("容器", format!("{}/{}", info.running_containers(), info.containers.len()));
        }
        s
    }

    fn count(&self, width: f32) -> usize {
        // Reserve the outer padding, monitor button, and a short host label.
        let mut remaining = width - if width <= 640. { 132. } else { 160. };
        if self.incomplete { remaining -= 60.; }
        self.fields.iter().take_while(|f| {
            remaining -= f.width;
            remaining >= 0.
        }).count()
    }

    pub(super) fn render(&self, width: f32) -> Div {
        let host = if width >= 820. { &self.endpoint } else { &self.host };
        let mut strip = div().flex_1().min_w_0().flex().gap_3().items_center().overflow_hidden()
            .child(div().min_w_0().truncate().child(host.clone()));
        if self.incomplete {
            strip = strip.child(small("部分缺失").flex_none().text_color(rgb(ui().warning)));
        }
        for f in self.fields.iter().take(self.count(width)) {
            let value: &str = &f.value;
            let label: &str = &f.label;
            strip = strip.child(div().flex().flex_none().items_center().gap_1()
                .child(small(f.label.clone()))
                .child(div().text_color(rgb(if value == "—" { ui().muted }
                    else if label == "显存" { ui().accent } else { ui().success }))
                    .child(f.value.clone())));
        }
        strip
    }
}

#[cfg(test)]
mod tests {
    use super::{Snapshot, Summary};
    #[test]
    fn compact_footer_keeps_complete_memory_and_container_values() {
        let sample = Snapshot::parse(concat!(
            "NODE|ft-compute\nCPU|10.25\nRAM|1.1|16\n",
            "GPU|0|a|H100|80|50176|65536|210|700|55\n",
            "GPU|1|b|H100|62|20480|65536|200|700|49\n",
            "ENGINE|docker\nRUN|docker|serve|running\n",
        ));
        let s = Summary::new("compute", &sample);
        assert_eq!(s.count(615.), 5);
        assert_eq!(s.fields[1].value.to_string(), "69/128 GiB");
        assert_eq!(s.fields[4].value.to_string(), "1/1");
        assert!(s.count(400.) >= 2 && s.count(400.) < 5);
        assert_eq!(s.count(115.), 0);
    }
}
