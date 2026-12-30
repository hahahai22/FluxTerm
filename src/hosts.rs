//! Match config aliases when the text changes, not for every PTY redraw.
//! An unselected Enter always preserves the user's literal destination.
use super::*;

#[derive(Default)]
pub(super) struct HostMatches {
    indices: Vec<usize>,
    selected: Option<usize>,
    first: usize,
}

impl HostMatches {
    pub(super) fn filter(&mut self, names: &[String], input: &str) {
        self.selected = None;
        self.first = 0;
        self.indices.clear();
        let q = input.trim().as_bytes();
        self.indices.extend(names.iter().enumerate().filter_map(|(i, name)| {
            (q.is_empty() || name.as_bytes().windows(q.len()).any(|s| s.eq_ignore_ascii_case(q)))
                .then_some(i)
        }));
    }

    fn index(&self) -> Option<usize> {
        self.indices.get(self.selected?).copied()
    }

    fn advance(&mut self, reverse: bool) {
        let len = self.indices.len();
        if len == 0 {
            return;
        }
        let i = match (self.selected, reverse) {
            (None, false) => self.first,
            (None, true) | (Some(0), true) => len - 1,
            (Some(i), true) => i - 1,
            (Some(i), false) => (i + 1) % len,
        };
        self.selected = Some(i.min(len - 1));
    }

    fn window(&self, rows: usize) -> std::ops::Range<usize> {
        let first = match self.selected {
            Some(i) => self.first.min(i).max((i + 1).saturating_sub(rows)),
            None => self.first,
        }.min(self.indices.len().saturating_sub(rows));
        first..(first + rows).min(self.indices.len())
    }
}

impl Desk {
    pub(super) fn filter_hosts(&mut self) {
        if let Some(hosts) = &self.hosts {
            self.host_matches.filter(&hosts.names, self.entry.as_deref().unwrap_or(""));
        }
    }

    pub(super) fn selected_host(&self) -> Option<&str> {
        let i = self.host_matches.index()?;
        self.hosts.as_ref()?.names.get(i).map(String::as_str)
    }

    pub(super) fn host_key(&mut self, key: &str) {
        self.error.clear();
        if key != "tab" || self.host_matches.selected.is_none() {
            self.host_matches.advance(key == "up");
        }
        if key == "tab" && let Some(name) = self.selected_host().map(str::to_owned) {
            self.entry = Some(name);
            self.replace_name = false;
            self.filter_hosts();
        }
    }

    pub(super) fn host_list(&mut self, height: f32, cx: &mut Context<Self>) -> Div {
        let mut section = div().mt_3();
        let Some(h) = self.hosts.as_ref() else {
            return section.child(small("正在读取 ~/.ssh/config…"));
        };
        let rows = ((height - 312.) / 33.).clamp(1., 9.) as usize;
        let view = self.host_matches.window(rows);
        self.host_matches.first = view.start;
        let count = self.host_matches.indices.len();
        let hint = if count == 0 {
            "无匹配主机，可直接输入地址".to_owned()
        } else {
            format!("{}–{} / {count}", view.start+1, view.end)
        };
        section = section.child(div().flex().justify_between().mb_1()
            .child(small("~/.ssh/config"))
            .child(small(hint)));
        if !h.warning.is_empty() {
            section = section.child(small(h.warning.clone()));
        }
        let mut list = div()
            .on_scroll_wheel(cx.listener(move |s, e: &ScrollWheelEvent, _, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                let matches = &mut s.host_matches;
                let start = if dy > 0. {
                    matches.first.saturating_sub(1)
                } else if dy < 0. {
                    (matches.first+1).min(matches.indices.len().saturating_sub(rows))
                } else { return };
                if matches.first != start {
                    matches.first = start;
                    // A wheel event alone must never select an SSH destination.
                    matches.selected = None;
                    cx.notify();
                }
            }));
        for pos in view {
            let i = self.host_matches.indices[pos];
            let name = h.names[i].clone();
            let selected = self.host_matches.selected == Some(pos);
            list = list.child(div()
                .id(("alias", i)).h(px(33.)).cursor_pointer().rounded_md().px_2()
                .flex().items_center().gap_2()
                .when(selected, |d| d.bg(rgb(ui().active)).text_color(rgb(ui().accent)))
                .hover(|d| d.bg(rgb(ui().hover)))
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .child(small(if selected { "Enter 连接" } else { "连接 ↗" })
                    .flex_none().text_color(rgb(ui().accent)))
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.ime.clear();
                    s.host_matches.selected = None;
                    s.entry = Some(name.clone());
                    s.filter_hosts();
                    s.submit_entry();
                    cx.notify()
                })));
        }
        section.child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::HostMatches;

    #[test]
    fn choosing_a_config_host_requires_explicit_navigation() {
        let names = ["build", "gpu-01", "gpu-02", "xpu"].map(str::to_string);
        let mut m = HostMatches::default();
        m.filter(&names, " GPU ");
        assert_eq!(m.index(), None);
        m.advance(false);
        assert_eq!(m.index(), Some(1));
        m.advance(false);
        assert_eq!(m.index(), Some(2));
        m.advance(false);
        assert_eq!(m.index(), Some(1));
        m.filter(&names, "user@gpu-02:2122");
        m.advance(false);
        assert_eq!(m.index(), None);
        m.filter(&names, "");
        m.advance(true);
        assert_eq!(m.index(), Some(3));
    }

    #[test]
    fn long_configs_keep_the_selected_host_visible() {
        let names = (0..500).map(|n|format!("gpu-{n}")).collect::<Vec<_>>();
        let mut m = HostMatches::default();
        m.filter(&names, "gpu");
        for i in 0..500 {
            m.advance(false);
            let view = m.window(7);
            assert!(view.contains(&i));
            assert_eq!(view.len(), 7);
            m.first = view.start;
        }
        m.advance(false);
        assert_eq!(m.window(7), 0..7);
    }
}
