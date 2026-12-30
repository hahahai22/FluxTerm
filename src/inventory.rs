//! Host-wide inventory. Never inherit a device filter or renumber the
//! snapshot, as the cards, process owners and controls share row identities.
use super::{Desk, Overlay, Snapshot, small, ui};
use gpui::{prelude::*, *};
use super::sidebar::{PAGE_SIZE, container_range};

#[derive(Default)]
pub(super) struct Browser {
    query: String,
    filter: usize,
    counts: [usize; 3],
    pub(super) rows: Vec<usize>,
    pub(super) page: usize,
}

impl Browser {
    pub(super) fn rebuild(&mut self, sample: &Snapshot) {
        self.rows.clear();
        self.counts = [0; 3];
        let q = self.query.trim().to_lowercase();
        for (i, c) in sample.containers.iter().enumerate() {
            if !q.is_empty() && !c.name.to_lowercase().contains(&q)
                && !c.id.contains(&q) && !c.engine.contains(&q) {
                continue;
            }
            let group = if c.status == "running" { 1 } else { 2 };
            self.counts[0] += 1;
            self.counts[group] += 1;
            if self.filter == 0 || self.filter == group {
                self.rows.push(i);
            }
        }
        self.page = container_range(self.page, self.rows.len()).start / PAGE_SIZE;
    }
}

impl Desk {
    pub(super) fn browsing(&self) -> bool {
        self.tab_data[self.active].boxes && !self.layout.hidden && !self.layout.brief
    }
    pub(super) fn end_inventory_edit(&mut self) {
        if self.overlay == Overlay::Boxes {
            self.entry = None;
            self.ime.clear();
            self.replace_name = false;
            self.overlay = Overlay::Plain;
        }
    }
    pub(super) fn show_inventory(&mut self, open: bool, cx: &mut Context<Self>) {
        self.end_inventory_edit();
        let change = self.browsing() != open;
        let reload = self.layout.hidden || self.layout.brief || (self.layout.narrow && change);
        self.tab_data[self.active].boxes = open;
        self.layout.hidden = false;
        self.layout.brief = false;
        self.manage = None;
        self.hover_line = None;
        if reload {
            self.clear_sample();
        }
        self.expanded_cards.scroll.scroll_to_item(0);
        if open && let Some(a) = &self.stats {
            self.expanded_cards.browser.rebuild(a);
        }
        if reload || (open && change && self.stats.is_none()) {
            self.refresh(self.active);
        }
        cx.notify()
    }
    pub(super) fn filter_containers(&mut self, text: String) {
        let b = &mut self.expanded_cards.browser;
        b.query = text.chars().filter(|c| !c.is_control()).take(160).collect();
        if self.overlay == Overlay::Boxes {
            self.entry = Some(b.query.clone());
        }
        b.page = 0;
        if let Some(a) = &self.stats { b.rebuild(a); }
        self.expanded_cards.scroll.scroll_to_item(0);
        self.manage = None;
    }
    pub(super) fn inventory_tabs(&self, cx: &mut Context<Self>) -> Div {
        let count = match self.stats.as_ref() {
            None => "…".to_owned(),
            Some(a) if a.containers.is_empty() &&
                (a.inventory_failed() || a.engines.is_empty() || !a.error.is_empty()) => "!".to_owned(),
            Some(a) if a.inventory_failed() => format!("{}+", a.containers.len()),
            Some(a) => a.containers.len().to_string(),
        };
        let mut tabs = div().flex().flex_none().h(px(32.));
        let overview = if self.layout.narrow { "收起面板" } else { "资源概览" };
        for (open, label) in [(false, overview.to_owned()), (true, format!("容器  {count}"))] {
            let active = self.browsing() == open;
            tabs = tabs.child(div().id(if open { "all-containers" } else { "overview" })
                .flex().flex_1().justify_center().items_center().border_b_2()
                .cursor_pointer().hover(|d| d.bg(rgb(ui().hover)))
                .border_color(rgb(if active { ui().accent } else { ui().border }))
                .text_color(rgb(if active { ui().accent } else { ui().muted }))
                .font_weight(FontWeight::SEMIBOLD).child(label)
                .on_click(cx.listener(move |s,_,_,cx| s.show_inventory(open, cx))));
        }
        tabs
    }
    pub(super) fn inventory_search(&self, cx: &mut Context<Self>) -> Div {
        let b = &self.expanded_cards.browser;
        let focused = self.overlay == Overlay::Boxes;
        let text = if b.query.is_empty() {
            if focused { "▎输入容器名、ID 或引擎".into() } else { "搜索容器名、ID 或引擎".into() }
        } else if focused {
            let n = b.query.chars().count().saturating_sub(27);
            format!("{}▎", b.query.chars().skip(n).collect::<String>())
        } else {
            b.query.clone()
        };
        let search = div().flex().items_center().mt_3().h(px(32.)).px_2().rounded_md()
            .bg(rgb(ui().bg)).border_1()
            .border_color(rgb(if focused { ui().accent } else { ui().border }))
            .child(div().id("search-boxes").flex_1().min_w_0().truncate().cursor_pointer()
                .text_color(rgb(if b.query.is_empty() { ui().muted } else { ui().fg }))
                .child(text)
                .on_click(cx.listener(|s,_,_,cx| {
                    if s.entry.is_some() && s.overlay != Overlay::Boxes { return; }
                    s.overlay = Overlay::Boxes;
                    s.entry = Some(s.expanded_cards.browser.query.clone());
                    s.ime.clear();
                    s.replace_name = false;
                    s.manage = None;
                    cx.notify();
                })))
            .when(!b.query.is_empty(), |d| d.child(div().id("clear-boxes").cursor_pointer()
                .px_1().text_color(rgb(ui().accent)).child("×")
                .on_click(cx.listener(|s,_,_,cx| {
                    s.filter_containers(String::new());
                    s.end_inventory_edit();
                    cx.notify()
                }))));
        let mut filters = div().flex().items_center().gap_1().h(px(42.)).border_b_1()
            .border_color(rgb(ui().border));
        for (i, status) in ["全部", "运行中", "未运行"].iter().enumerate() {
            let active = i == b.filter;
            filters = filters.child(div().id(("inventory-filter", i)).flex_1()
                .flex().items_center().justify_center().h(px(25.)).rounded_md()
                .cursor_pointer().hover(|d| d.bg(rgb(ui().hover)))
                .when(active, |d| d.bg(rgb(ui().active)))
                .text_color(rgb(if active { ui().accent } else { ui().muted }))
                .child(format!("{status} {}", b.counts[i]))
                .on_click(cx.listener(move |s,_,_,cx| {
                    s.end_inventory_edit();
                    s.expanded_cards.browser.filter = i;
                    s.filter_containers(s.expanded_cards.browser.query.clone());
                    cx.notify()
                })));
        }
        div().flex_none().child(search).child(filters)
    }
    pub(super) fn inventory_help(&self, a: &Snapshot, cx: &mut Context<Self>) -> Div {
        let mut help = div().mt_2().p_2().bg(rgb(ui().bg)).rounded_md();
        let heading = if !a.containers.is_empty() {
            "仅显示已返回的容器"
        } else if a.inventory_failed() {
            "未能读取完整列表"
        } else if a.engines.is_empty() {
            "采集环境中未找到 Docker 或 Podman"
        } else {
            "当前引擎没有返回容器"
        };
        help = help.child(div().font_weight(FontWeight::SEMIBOLD).child(heading));
        if !a.engines.is_empty() {
            help = help.child(small(format!("已连接  {}", a.engines.join(" · "))));
        }
        help.child(small("如果终端中有容器，请核对主机、用户、命令路径和 Docker 上下文。").mt_1())
            .child(div().flex().gap_3().mt_2().text_color(rgb(ui().accent))
                .child(div().id("box-check").cursor_pointer().child("复制检查命令")
                    .on_click(cx.listener(|s,_,_,cx| {
                        s.end_inventory_edit();
                        let cmd = if cfg!(windows) && s.panes[s.active].host == "local" {
                            "hostname; whoami; Get-Command docker; docker context show; docker ps -a"
                        } else {
                            "hostname; id -un; command -v docker; docker context show; docker ps -a"
                        };
                        cx.write_to_clipboard(ClipboardItem::new_string(cmd.to_owned()));
                        let control = &mut s.tab_data[s.active].control;
                        if !control.busy { control.message = "已复制检查命令，可在当前终端粘贴执行".into(); }
                        cx.notify()
                    })))
                .child(div().id("retry-boxes").cursor_pointer().child("重新读取")
                    .on_click(cx.listener(|s,_,_,cx| {
                        s.end_inventory_edit();
                        s.retry();
                        cx.notify()
                    }))))
    }
}

#[cfg(test)]
mod tests {
    use super::{Browser, Snapshot};
    #[test]
    fn host_wide_search_preserves_indices_across_status_and_engine_filters() {
        let id = "a".repeat(64);
        let sample = Snapshot::parse(&format!("BOX|docker|{id}|main|running\nRUN|podman|aux|exited\nRUN|docker|Aux-two|running"));
        let mut b = Browser { query: " AUX ".into(), page: 40, ..Browser::default() };
        b.rebuild(&sample);
        assert_eq!(b.page, 0);
        assert_eq!(b.counts, [2, 1, 1]);
        assert_eq!(b.rows, [1, 2]);
        b.filter = 2;
        b.rebuild(&sample);
        assert_eq!(b.rows, [2]);
        b.filter = 0;
        b.query = "AAA".into();
        b.rebuild(&sample);
        assert_eq!(b.rows, [0]);
        b.query = "podman".into();
        b.rebuild(&sample);
        assert_eq!(b.rows, [2]);
        b.rebuild(&Snapshot::default());
        assert!(b.rows.is_empty());
    }
}
