//! A numeric inspector for the focused terminal. Only re-sort and rebuild
//! process links on a new sample or a change of sort order.
use super::*;
use super::placements::{Index as PlacementIndex, Scope};
use fluxterm::monitor::Container;
use std::{cmp::Ordering, collections::BTreeSet};

// Build at most one page of rows on terminal repaint. Always use absolute
// snapshot indices: process links and memory totals use that same numbering.
pub(super) const PAGE_SIZE: usize = 10;
pub(super) fn container_range(page: usize, total: usize) -> std::ops::Range<usize> {
    let last = total.saturating_sub(1) / PAGE_SIZE;
    let start = page.min(last) * PAGE_SIZE;
    start..start.saturating_add(PAGE_SIZE).min(total)
}

pub(super) struct CardState {
    groups: Vec<Vec<usize>>,
    pub(super) map: PlacementIndex,
    column: usize,
    descending: bool,
    open: BTreeSet<String>,
    full: BTreeSet<String>,
    selected: Option<(String, String)>,
    single_card: bool,
    page: usize,
    initialized: bool,
    pub(super) scroll: ScrollHandle,
    pub(super) browser: inventory::Browser,
}

impl Default for CardState {
    fn default() -> Self {
        Self {
            groups: Vec::new(),
            map: PlacementIndex::default(),
            column: 0,
            descending: false,
            open: BTreeSet::new(),
            full: BTreeSet::new(),
            selected: None,
            single_card: false,
            page: 0,
            initialized: false,
            scroll: ScrollHandle::new(),
            browser: inventory::Browser::default(),
        }
    }
}

fn reading(value: &str) -> Option<f64> {
    value.trim_start_matches('#').trim_end_matches(['%', 'W', 'C', '°'])
        .trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn compare(left: &str, right: &str, descending: bool) -> Ordering {
    match (reading(left), reading(right)) {
        (Some(a), Some(b)) if descending => b.total_cmp(&a),
        (Some(a), Some(b)) => a.total_cmp(&b),
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (None, None) => Ordering::Equal,
    }
}

impl CardState {
    pub(super) fn clear(&mut self) {
        *self = Self::default()
    }

    pub(super) fn linked(&self, c: &Container) -> bool {
        self.selected.as_ref().is_some_and(|(e, id)| c.engine == *e && c.id == *id)
    }

    pub(super) fn usage(&self, i: usize) -> Option<&str> {
        self.map.usage(i)
    }

    fn sort(&mut self, sample: &Snapshot) {
        let (column, descending) = (self.column, self.descending);
        for cards in &mut self.groups {
            cards.sort_by(|&i, &j| compare(&sample.gpus[i][column], &sample.gpus[j][column], descending)
                .then(i.cmp(&j)));
        }
    }

    fn follow(&mut self, sample: &Snapshot, index: usize) {
        self.page = self.map.rows.iter().position(|&i| i == index).unwrap_or(0) / PAGE_SIZE;
        self.open.clear();
        for &(device, _) in &self.map.entries[index].cards {
            let key = &sample.devices[device].key;
            if !self.single_card || matches!(&self.map.scope, Scope::Card(k) if k == key) {
                self.open.insert(key.clone());
            }
        }
    }

    fn inspect(&mut self, sample: &Snapshot, index: usize, key: Option<&str>) {
        let Some(c) = sample.containers.get(index) else { return };
        if self.usage(index).is_none() { return; }
        let was_selected = self.linked(c);
        if let Some(key) = key {
            if !self.map.entries[index].cards.iter().any(|&(i, _)| sample.devices[i].key == key) {
                return;
            }
            self.map.filter(sample, Scope::Card(key.to_owned()));
        } else if was_selected && !self.single_card {
            self.selected = None;
            self.open.clear();
            return;
        } else if !self.map.rows.contains(&index) {
            // An explicit click on a process can leave an existing filter.
            self.map.filter(sample, Scope::Machine);
        }
        self.single_card = key.is_some();
        self.selected = Some((c.engine.clone(), c.id.clone()));
        self.follow(sample, index);
        self.scroll.scroll_to_item(0);
    }

    pub(super) fn sync(&mut self, sample: &Snapshot, pinned: Option<(&str, &str)>) {
        let old_scope = self.map.scope.clone();
        self.map.sample(sample);
        if self.map.scope != old_scope { self.page = 0; }
        self.page = container_range(self.page, self.map.rows.len()).start / PAGE_SIZE;
        self.open.retain(|key| sample.devices.iter().any(|d| d.key == *key));
        self.full.retain(|key| sample.devices.iter().any(|d| d.key == *key));
        self.groups.clear();
        let mut models = std::collections::HashMap::new();
        for (i, model) in sample.models.iter().enumerate() {
            let slot = *models.entry(model).or_insert_with(|| {
                self.groups.push(Vec::new());
                self.groups.len() - 1
            });
            self.groups[slot].push(i);
        }
        self.sort(sample);
        if !self.initialized && !sample.inventory_only && let Some((engine, id)) = pinned && sample.error.is_empty() {
            // A container shell belongs to this exact host workload. Avoid
            // opening an unrelated hot device if no assignment was observed.
            self.initialized = true;
            if let Some(i) = sample.containers.iter().position(|c| c.engine == engine && c.id == id) {
                self.page = i / PAGE_SIZE;
                if self.usage(i).is_some() {
                    self.selected = Some((engine.to_owned(), id.to_owned()));
                    self.single_card = false;
                }
            }
        }
        if self.selected.is_some() {
            // Sampling must never broaden a filter when a process moves.
            if let Some(i) = sample.containers.iter().position(|c| self.linked(c))
                && self.usage(i).is_some() && self.map.rows.contains(&i)
                && (!self.single_card || old_scope == self.map.scope)
            {
                self.follow(sample, i);
            } else {
                self.selected = None;
                self.open.clear();
            }
        }
        if !self.initialized && !sample.devices.is_empty() {
            // Open only once per target. A refresh must never re-open a
            // collapsed card or jump to a different process while reading.
            let hot = sample.gpus.iter().enumerate()
                .filter(|(i, _)| self.map.cards[*i].unique)
                .filter_map(|(i, g)| Some((i, reading(&g[1])?)))
                .max_by(|(i, a), (j, b)| a.total_cmp(b).then(j.cmp(i)));
            if let Some(index) = hot.map(|(i, _)| i).or_else(|| self.map.cards.iter().position(|c| c.unique)) {
                self.open.insert(sample.devices[index].key.clone());
                self.initialized = true;
            }
        }
    }
}

fn title(icon: &'static str, text: &str, count: Option<usize>, meta: String) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .mt(px(12.))
        .mb(px(5.))
        .h(px(24.))
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(div().text_color(rgb(ui().muted)).text_size(px(15.)).child(icon))
        .child(text.to_owned())
        .when_some(count, |d, n| {
            d.child(small(n.to_string()).px_1().rounded_sm().bg(rgb(ui().raised)))
        })
        .child(small(meta).font_weight(FontWeight::NORMAL).flex_1().min_w_0().truncate().text_right())
}

fn grid() -> Div {
    div().flex_none().flex().items_center().px_1().rounded_md()
}

// Fixed numeric proportions keep model headers and every card aligned
// while dragging the inspector boundary. Leave space for scrollbars.
fn column_width(width: f32, i: usize) -> f32 {
    (width - 43.) * [0.16, 0.22, 0.22, 0.22, 0.18][i]
}

fn column(width: f32, i: usize) -> Div {
    div().w(px(column_width(width, i))).flex_none().truncate()
        .when(matches!(i, 1 | 2), |d| d.flex().items_center().justify_center())
        .when(i >= 3, |d| d.text_right())
}

// Only bounded readings have a meaningful full scale. Preserve the source
// text (including fractional digits) and keep a missing sample distinct from 0%.
fn fraction(value: &str) -> Option<f32> {
    let pct = value.strip_suffix('%')?.parse::<f32>().ok()?;
    (0.0..=100.0).contains(&pct).then_some(pct / 100.)
}

pub(super) fn meter(value: &str, width: f32, colors: theme::Meter) -> Div {
    let height = if width < 50. { 17. } else { 20. };
    let cell = div().relative().w(px(width)).h(px(height)).flex_none()
        .flex().items_center().justify_center()
        .text_size(px(if width < 50. { 11. } else { 12. }))
        .line_height(px(height));
    let Some(part) = fraction(value) else {
        return cell.text_color(rgb(ui().muted)).child(value.to_owned());
    };
    cell.rounded_sm().bg(rgb(colors.track))
        .when(part > 0., |d| d.child(div()
            .absolute().left(px(0.)).top(px(0.)).h(px(height))
            .w(px((width * part).max(1.))).rounded_sm().bg(rgb(colors.fill))))
        .child(div().relative().font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(colors.ink)).child(value.to_owned()))
}

fn metric(label: &'static str, description: &str, value: &str, width: f32, colors: theme::Meter) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(29.))
        .child(div().w(px(40.)).child(label))
        .child(small(description.to_owned()).flex_1().min_w_0().truncate().text_right())
        .child(meter(value, width, colors).ml_2())
}

fn rule() -> Div {
    div().mt(px(10.)).flex_none().h(px(1.)).bg(rgb(ui().border))
}

impl Desk {
    fn scope_bar(&self, sample: &Snapshot, cx: &mut Context<Self>) -> Div {
        let map = &self.expanded_cards.map;
        let revision = self.revision;
        let mut bar = div().flex_none().flex().items_center().flex_wrap().gap_1().mt_1().mb_1();
        let item = |name: String, value: Scope| {
            let chosen = map.scope == value;
            div().id(SharedString::from(format!("card-filter-{value:?}"))).cursor_pointer().px_2().h(px(24.))
                .flex().items_center().text_size(px(11.)).rounded_md()
                .text_color(rgb(if chosen { ui().accent } else {ui().muted}))
                .when(chosen, |d| d.bg(rgb(ui().active)))
                .when(!chosen, |d| d.hover(|d| d.bg(rgb(ui().hover)).text_color(rgb(ui().fg))))
                .child(name)
                .on_click(cx.listener(move |s, _, _, cx| {
                    if revision != s.revision { return; }
                    let Some(a) = &s.stats else { return };
                    let state = &mut s.expanded_cards;
                    state.map.filter(a, value.clone());
                    state.selected = None;
                    state.page = 0;
                    s.manage = None;
                    cx.notify();
                }))
        };
        bar = bar.child(item("整机".into(), Scope::Machine));
        for (i, card) in map.cards.iter().enumerate() {
            if !card.unique { continue; }
            let name = format!("{} · {}", card.label, card.count);
            bar = bar.child(item(name, Scope::Card(sample.devices[i].key.clone())));
        }
        if map.unlinked > 0 || map.scope == Scope::Unlinked {
            bar = bar.child(item(format!("未关联 · {}", map.unlinked), Scope::Unlinked));
        }
        bar
    }

    fn container_pager(&self, total: usize, cx: &mut Context<Self>) -> Div {
        let browsing = self.browsing();
        let page = if browsing { self.expanded_cards.browser.page } else { self.expanded_cards.page };
        let range = container_range(page, total);
        let page = range.start / PAGE_SIZE;
        let mut bar = div().flex_none().flex().items_center().gap_2().h(px(28.))
            .child(small(format!("{}–{} / {total}", range.start + 1, range.end)).flex_1());
        for (id, label, enabled, target) in [
            ("containers-prev", "‹ 上一页", page > 0, page.saturating_sub(1)),
            ("containers-next", "下一页 ›", range.end < total, page + 1),
        ] {
            bar = bar.child(div().id(id).px_1().rounded_sm().child(label)
                .text_color(rgb(if enabled { ui().accent } else { ui().muted }))
                .when(enabled, |d| d.cursor_pointer().hover(|d| d.bg(rgb(ui().hover)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let state = &mut s.expanded_cards;
                        if browsing {
                            state.browser.page = container_range(target, state.browser.rows.len()).start / PAGE_SIZE;
                            state.scroll.scroll_to_item(0);
                            s.manage = None;
                            cx.notify();
                            return;
                        }
                        state.page = container_range(target, state.map.rows.len()).start / PAGE_SIZE;
                        // An explicit page change ends owner tracking. Keep
                        // the open cards, and don't snap back on refresh.
                        state.selected = None;
                        s.manage = None;
                        cx.notify()
                    }))));
        }
        bar
    }

    // A sample can reorder the rows between mouse-down and mouse-up. Give
    // the GPUI element and its handler a stable identity, not a row number.
    pub(super) fn owner_link(
        &self, label: Div, kind: &str, c: &Container, device: Option<String>, cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let revision = self.revision;
        let (engine, id) = (c.engine.clone(), c.id.clone());
        label.id(SharedString::from(format!("{kind}-{engine}-{id}")))
            .cursor_pointer().hover(|d| d.text_color(rgb(ui().accent)))
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.revision != revision { return; }
                if s.browsing() {
                    s.show_inventory(false, cx);
                    s.expanded_cards.selected = None;
                }
                let Some(sample) = s.stats.as_ref() else { return; };
                if let Some(index) = sample.containers.iter().position(|c| c.engine == engine && c.id == id) {
                    s.expanded_cards.inspect(sample, index, device.as_deref());
                    s.manage = None;
                    cx.notify();
                }
            }))
    }

    fn process_panel(&self, i: usize, card: &fluxterm::ownership::Device, cx: &mut Context<Self>) -> Div {
        let mut d = div().flex_none().mt_1().mb_1().px_2().py_1().rounded_md()
            .bg(rgb(ui().bg)).text_size(px(11.)).line_height(px(20.));
        if card.owners.is_empty() {
            return d.child(small("暂无进程记录 · 空闲或权限不足"));
        }
        let full = self.expanded_cards.full.contains(&card.key);
        let mut left = if full { usize::MAX } else { 8 };
        // Keep the selected owner visible even if a single larger tenant
        // would otherwise fill the short process list.
        let first = self.expanded_cards.selected.as_ref().and_then(|_| {
            card.owners.iter().position(|group| {
                group.container.and_then(|index| self.stats.as_ref()?.containers.get(index))
                    .is_some_and(|c| self.expanded_cards.linked(c))
            })
        });
        let others = (0..card.owners.len()).filter(|&i| Some(i) != first);
        for group_idx in first.into_iter().chain(others) {
            if left == 0 { break; }
            let group = &card.owners[group_idx];
            let selected = Some(group_idx) == first;
            let mut heading = div().flex().items_center().gap_1().h(px(22.))
                .when(selected, |d| d.rounded_sm().bg(rgb(ui().active)));
            let name = div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(ui().success)).child(group.label.clone());
            heading = if let Some(c) = group.container.and_then(|index| self.stats.as_ref()?.containers.get(index)) {
                heading.child(self.owner_link(name, &format!("owner-{}", card.key), c, None, cx))
            } else {
                heading.child(name)
            };
            d = d.child(heading.child(div().flex_none().child(group.usage.clone())));
            for p in group.processes.iter().take(left) {
                d = d.child(
                    div().flex().items_center().gap_1()
                        .child(small(format!("PID {}", p.pid)).w(px(84.)).flex_none())
                        .child(div().flex_1().min_w_0().truncate().child(p.name.clone()))
                        .child(small(fluxterm::ownership::size(p.mib)).flex_none())
                );
                left -= 1;
            }
        }
        if let Some(delta) = &self.expanded_cards.map.cards[i].delta {
            d = d.child(div().flex().items_center().justify_between().h(px(20.))
                .child(small("设备用量 − 全部进程"))
                .child(small(delta.clone())));
        }
        if card.count > 8 {
            let key = card.key.clone();
            d = d.child(div().id(("all-processes", i)).cursor_pointer().text_color(rgb(ui().accent))
                .child(if full { "收起进程".to_string() } else { format!("展开全部 {} 个进程", card.count) })
                .on_click(cx.listener(move |s, _, _, cx| {
                    if !s.expanded_cards.full.remove(&key) {
                        s.expanded_cards.full.insert(key.clone());
                    }
                    cx.notify()
                })));
        }
        d
    }
    pub(super) fn sidebar(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let host = self.panes[self.active].host.clone();
        let ended = self.panes[self.active].ended;
        let hops = self.stats.as_ref().map_or(&[][..], |a| a.hops.as_slice());
        let label = if ended {
            "会话结束"
        } else if self.paused || !self.visible {
            "已暂停"
        } else if self.stats.is_none() && host != "local" {
            if self.tab_data[self.active].ready || cfg!(windows) { "采集中" } else { "等待登录" }
        } else if self.stats.as_ref().is_some_and(|s| s.inventory_only && s.error.is_empty()) {
            "采集中"
        } else if self.stats.as_ref().is_some_and(|s| !s.error.is_empty()) {
            "重试中"
        } else {
            "10 s"
        };
        let browsing = self.browsing();
        let mut frame = div().flex().flex_col().min_h_0()
            .border_l_1()
            .border_color(rgb(ui().border))
            .w(px(width))
            .flex_none()
            .px(px(15.))
            .bg(rgb(ui().panel))
            .text_size(px(12.))
            .line_height(px(20.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(50.))
                    .child(div().size(px(7.)).flex_none().rounded_full().mr_2()
                        .bg(rgb(if ended || self.paused || !self.visible {
                            ui().muted
                        } else if self.stats.as_ref().is_some_and(|s| s.error.is_empty()) {
                            ui().success
                        } else {
                            ui().warning
                        })))
                    .flex_none()
                    .border_b_1()
                    .border_color(rgb(ui().border))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ui().fg))
                            .child(if let Some(last) = hops.last() {
                                let node = &self.stats.as_ref().unwrap().node;
                                if node.is_empty() || last == node { last.clone() } else { format!("{last} · {node}") }
                            } else if host == "local" {
                                "local · 本机".to_string()
                            } else if let Some(a) = self.stats.as_ref().filter(|a| !a.node.is_empty() && a.node != host) {
                                format!("{host} · {}", a.node)
                            } else {
                                host.clone()
                            }),
                    )
                    .child(
                        div()
                            .id("compact")
                            .cursor_pointer()
                            .px_2()
                            .text_color(rgb(ui().accent))
                            .hover(|d| d.bg(rgb(ui().hover)))
                            .child("精简")
                            .on_click(cx.listener(|s, _, _, cx| s.set_brief(true, cx))),
                    )
                    .child(small(label))
                    .child(
                        div()
                            .id("pause")
                            .cursor_pointer()
                            .px_3()
                            .text_color(rgb(ui().muted))
                            .child(if self.paused { "▶" } else { "Ⅱ" })
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.paused = !s.paused;
                                s.refresh(s.active);
                                cx.notify()
                            })),
                    )
                    .child(
                        div()
                            .id("retry")
                            .cursor_pointer()
                            .text_size(px(16.))
                            .text_color(rgb(ui().muted))
                            .child("↻")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.retry();
                                cx.notify()
                            })),
                    ),
            ).child(self.inventory_tabs(cx));
        if browsing && !ended {
            frame = frame.child(self.inventory_search(cx));
        }
        let mut side = div().id("stats").track_scroll(&self.expanded_cards.scroll)
            .flex_1().min_h_0().overflow_y_scroll().pb_4();
        if ended {
            return frame.child(side.child("会话已结束 · 点击 ↻ 重连"));
        }
        let Some(a) = &self.stats else {
            return frame.child(side.child(
                small(if self.paused || !self.visible {
                    "监控已暂停"
                } else if host == "local" || self.tab_data[self.active].ready || cfg!(windows) {
                    "正在采集…"
                } else {
                    "请在终端完成登录和主机指纹确认。"
                })
                .mt_3(),
            ));
        };
        if !hops.is_empty() {
            let route = std::iter::once(host.as_str()).chain(hops.iter().map(String::as_str))
                .collect::<Vec<_>>().join("  ›  ");
            side = side.child(div().mt_2().text_size(px(11.)).text_color(rgb(ui().info)).child(route));
        }
        if !a.error.is_empty() {
            side = side.child(div().mt_3().text_color(rgb(ui().warning))
                .child(a.error.clone()));
            if a.node.is_empty() {
                return frame.child(side.child(small("将自动重试，也可点 ↻ 刷新")));
            }
            side = side.child(small("以下是上次成功的数据 · 暂停容器操作"));
        }
        if a.session_docker {
            side = side.child(small("Docker · 当前终端的本地套接字 · 只读").mt_2());
        }
        for warning in &a.warnings {
            if browsing && !warning.starts_with("docker") && !warning.starts_with("podman") { continue; }
            side = side.child(div().mt_2().text_color(rgb(ui().warning)).child(warning.clone()));
        }
        let state = &self.expanded_cards;
        let (rows, page) = if browsing {
            if a.inventory_only && a.error.is_empty() {
                side = side.child(small("已读取列表 · 正在采集资源用量…").mt_2());
            }
            if a.inventory_failed() || a.engines.is_empty() || a.containers.is_empty() {
                side = side.child(self.inventory_help(a, cx));
            }
            (&state.browser.rows, state.browser.page)
        } else {
            if a.inventory_only {
                return frame.child(side.child(small("正在读取加速卡与主机用量…").mt_2()));
            }
            if host == "local" && hops.is_empty() && a.gpus.is_empty() && a.engines.is_empty() {
                side = side.child(div().id("monitor-ssh").cursor_pointer().mt_2()
                    .text_color(rgb(ui().accent)).child("正在监控本机 · 新建 SSH 监控会话 ↗")
                    .on_click(cx.listener(|s, _, _, cx| s.open_ssh(cx))));
            }
            let family = |name: &str| {
                if name.starts_with("昇腾") {
                    "NPU"
                } else if name.starts_with("海光") {
                    "DCU"
                } else if name.starts_with("昆仑芯") {
                    "XPU"
                } else if name.starts_with("寒武纪") {
                    "MLU"
                } else {
                    "GPU"
                }
            };
            let category =
                if a.models.is_empty() || a.models.iter().any(|m| family(m) != family(&a.models[0])) {
                    "加速卡"
                } else {
                    family(&a.models[0])
                };
            side = side.child(title("▤", category, Some(a.gpus.len()), a.power.clone()));
            if !a.gpus.is_empty() {
                for (group_idx, group) in state.groups.iter().enumerate() {
                    let model = &a.models[group[0]];
                    let labels = ["卡号", if family(model) == "NPU" { "AICore" } else { "利用率" },
                        "显存", "功耗", "温度"];
                    let mut header = grid().h(px(25.)).text_size(px(11.)).text_color(rgb(ui().muted));
                    for (j, label) in labels.iter().enumerate() {
                        let arrow = if j != state.column { "" } else if state.descending { "↓" } else { "↑" };
                        header = header.child(
                            column(width, j).id(("metric-sort", group_idx * 5 + j))
                                .cursor_pointer().hover(|d| d.text_color(rgb(ui().accent)))
                                .child(format!("{label}{arrow}"))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    let state = &mut s.expanded_cards;
                                    state.descending = if state.column == j { !state.descending } else { j != 0 };
                                    state.column = j;
                                    if let Some(a) = &s.stats {
                                        state.sort(a);
                                    }
                                    cx.notify()
                                }))
                        );
                    }
                    side = side.child(small(model.clone()).mt_1()).child(header);
                    for &i in group {
                        let card = &a.devices[i];
                        let key = card.key.clone();
                        let valid = state.map.cards[i].unique;
                        let open = valid && state.open.contains(&key);
                        let values = &a.gpus[i];
                        let mut row = grid().h(px(33.));
                        for (j, text) in values.iter().enumerate() {
                            if matches!(j, 1 | 2) {
                                let colors = if j == 1 { ui().compute } else { ui().memory };
                                row = row.child(column(width, j)
                                    .child(meter(text, column_width(width, j) - 6., colors)));
                                continue;
                            }
                            let color = match j {
                                0 => if open { ui().accent } else { ui().muted },
                                4 if reading(text).is_some_and(|n| n >= 80.) => ui().warning,
                                _ => ui().fg,
                            };
                            let label = if j == 0 {
                                format!("{} {text}", if !valid { "?" } else if open { "▾" } else { "▸" })
                            } else {
                                text.clone()
                            };
                            row = row.child(column(width, j).text_color(rgb(color)).child(label));
                        }
                        side = side.child(
                            row.id(("gpu", i)).when(valid, |d| d.cursor_pointer())
                                .when(open, |d| d.bg(rgb(ui().active)))
                                .hover(|d| d.bg(rgb(ui().hover)))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if !valid { return; }
                                    let state = &mut s.expanded_cards;
                                    state.selected = None;
                                    if !state.open.remove(&key) {
                                        state.open.insert(key.clone());
                                    }
                                    cx.notify()
                                })),
                        );
                        if open {
                            side = side.child(self.process_panel(i, card, cx))
                        }
                    }
                }
                side = side.child(rule()).child(
                    div().flex().items_center().justify_between().h(px(32.))
                        .child(small("显存合计"))
                        .child(a.total.clone()),
                );
            } else {
                side = side.child(small("未读到加速卡指标 · 检查驱动及命令路径"))
            }
            if state.map.cards.iter().any(|c| !c.unique) {
                side = side.child(small("? 设备标识缺失或重复，已暂停对应的进程关联").mt_2());
            }
            if !a.unmapped.is_empty() {
                side = side.child(small(format!("卡号待核对 · {} 条记录", a.unmapped.len())).mt_2());
                for line in &a.unmapped { side = side.child(small(line.clone())) }
            }
            let node = if a.node.is_empty() { hops.last().unwrap_or(&host) } else { &a.node };
            let total = state.map.rows.len();
            let caption = if state.map.scope == Scope::Machine { node.clone() }
                else { format!("{} · {total}/{}",node, a.containers.len()) };
            let host_meter = (width * 0.28).round();
            side = side.child(rule())
                .child(title("▣", "主机", None, a.cores.clone()))
                .child(metric("CPU", &a.load, &a.cpu, host_meter, ui().compute))
                .child(metric("内存", &a.capacity, &a.ram, host_meter, ui().memory))
                .child(rule())
                .child(title("⬡", "容器", Some(total), caption));
            if !a.containers.is_empty() && (!a.devices.is_empty() || state.map.scope != Scope::Machine) {
                side = side.child(self.scope_bar(a, cx))
            }
            (&state.map.rows, state.page)
        };
        let total = rows.len();
        let control = &self.tab_data[self.active].control;
        if !control.message.is_empty() {
            side = side.child(
                div()
                    .flex_none()
                    .text_color(rgb(ui().fg))
                    .bg(rgb(ui().raised))
                    .rounded_md()
                    .p_2()
                    .child(control.message.clone())
                    .when(!control.busy, |d| {
                        d.child(
                            div()
                                .id("clear-result")
                                .cursor_pointer()
                                .text_color(rgb(ui().accent))
                                .child("关闭")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.tab_data[s.active].control.message.clear();
                                    cx.notify()
                                })),
                        )
                    }),
            );
        }
        if !hops.is_empty() && !a.containers.is_empty() {
            side = side.child(small("跟随 SSH · 只读监控"));
        }
        if total > PAGE_SIZE {
            side = side.child(self.container_pager(total, cx))
        }
        for pos in container_range(page, total) {
            let i = rows[pos];
            side = side.child(self.container_row(i, &a.containers[i], width, cx))
        }
        if browsing {
            if total == 0 && !a.containers.is_empty() {
                side = side.child(small("没有匹配的容器 · 请调整关键词或状态").mt_3());
            }
            return frame.child(side);
        }
        if !a.containers.is_empty() && total == 0 {
            side = side.child(small(if state.map.scope == Scope::Unlinked {
                "本轮所有容器均已关联到卡"
            } else { "本轮未匹配到该卡的容器" }));
        }
        if a.containers.is_empty() {
            side = side.child(small(if a.inventory_failed() {
                "容器列表暂不可用"
            } else if a.engines.is_empty() {
                "未找到 Docker / Podman，请检查命令路径"
            } else {
                "暂无容器"
            }))
        }
        side = side.child(
            div()
                .id("details")
                .mt_4()
                .cursor_pointer()
                .text_color(rgb(ui().muted))
                .child(if self.details {
                    "收起详情"
                } else {
                    "设备与采集详情 ›"
                })
                .on_click(cx.listener(|s, _, _, cx| {
                    s.details = !s.details;
                    cx.notify()
                })),
        );
        if self.details {
            for item in a.gpu_info.iter().chain(a.notes.iter()) {
                side = side.child(item.clone())
            }
        }
        frame.child(side)
    }
}

#[cfg(test)]
mod tests {
    use super::{CardState, Snapshot, PAGE_SIZE, container_range};
    #[test]
    fn meter_preserves_zero_and_rejects_non_percent_and_overflow() {
        assert_eq!(super::fraction("0%"), Some(0.));
        assert_eq!(super::fraction("100.0%"), Some(1.));
        assert_eq!(super::fraction("12.5%"), Some(0.125));
        for invalid in ["—", "", "42", "60 W", "75°C", "-1%", "NaN%", "inf%", "213.9%"] {
            assert_eq!(super::fraction(invalid), None);
        }
    }
    #[test]
    fn utilization_and_memory_share_a_scale_at_every_inspector_width() {
        for width in [320., 350., 500.] {
            let w = |i| super::column_width(width, i);
            assert_eq!(w(1), w(2));
            assert!(w(1) - 6. >= 50.);
            assert!(((0..5).map(w).sum::<f32>() - (width - 43.)).abs() < 0.01);
        }
    }
    #[test]
    fn container_pages_bound_repaint_and_cover_the_sample_once() {
        for count in [0, 1, 2, PAGE_SIZE, PAGE_SIZE + 1, 2 * PAGE_SIZE, 1003] {
            let pages = count.div_ceil(PAGE_SIZE);
            let mut seen = Vec::new();
            for page in 0..pages {
                let range = container_range(page, count);
                assert!(range.len() <= PAGE_SIZE);
                seen.extend(range);
            }
            assert_eq!(seen, (0..count).collect::<Vec<_>>());
        }
        assert_eq!(container_range(99, 0), 0..0);
        assert_eq!(container_range(99, PAGE_SIZE), 0..PAGE_SIZE);
        assert_eq!(container_range(99, PAGE_SIZE + 1), PAGE_SIZE..PAGE_SIZE + 1);
    }
    #[test]
    fn pinned_session_uses_its_cards_and_respects_manual_collapse() {
        let id = "b".repeat(64);
        let log = format!("BOX|docker|{id}|active|running\nGPU|0|a|H100|98|2048|4096|100|200|50\n\
            GPU|1|b|H100|20|2048|4096|100|200|50\nPROC|b|1|512|{id}|task|0|smi");
        let s = Snapshot::parse(&log);
        let mut view = CardState::default();
        let pinned = Some(("docker", id.as_str()));
        view.sync(&s, pinned);
        assert!(view.linked(&s.containers[0]));
        assert_eq!(view.open, std::collections::BTreeSet::from(["b".to_owned()]));
        view.open.clear();
        view.selected = None;
        view.sync(&s, pinned);
        assert!(view.open.is_empty());
        view.clear();
        view.sync(&s, Some(("podman", id.as_str())));
        assert!(view.selected.is_none() && view.open.is_empty());
    }
    #[test]
    fn card_click_tracks_one_device_without_broadening_on_migration() {
        use super::Scope;
        let id = "c".repeat(64);
        let log = format!("BOX|docker|{id}|serve|running\nGPU|0|a|H100|98|2048|4096|100|200|50\n\
            GPU|1|b|H100|20|2048|4096|100|200|50\nPROC|a|1|512|{id}|task|0|smi");
        let s = Snapshot::parse(&format!("{log}\nPROC|b|1|256|{id}|task|0|smi"));
        let mut view = CardState::default();
        view.sync(&s, None);
        view.inspect(&s, 0, Some("b"));
        assert_eq!(view.open, std::collections::BTreeSet::from(["b".to_owned()]));
        view.inspect(&s, 0, Some("a"));
        assert_eq!(view.open, std::collections::BTreeSet::from(["a".to_owned()]));
        view.inspect(&s, 0, None);
        assert_eq!(view.open.len(), 2);
        view.inspect(&s, 0, Some("b"));
        view.sync(&Snapshot::parse(&log), None);
        assert_eq!(view.map.scope, Scope::Card("b".into()));
        assert!(view.selected.is_none() && view.map.rows.is_empty() && view.open.is_empty());
    }
    #[test]
    fn selected_owner_follows_reordering_between_pages() {
        let id = "b".repeat(64);
        let mut log = String::new();
        for i in 0..PAGE_SIZE {
            log.push_str(&format!("BOX|docker|{i:064x}|worker-{i}|running\n"));
        }
        log.push_str(&format!("BOX|docker|{id}|active|running\nGPU|0|aa|H100|10|2048|4096|100|200|50\nPROC|aa|1|1024|{id}|task|0|smi"));
        let mut sample = Snapshot::parse(&log);
        let mut view = CardState::default();
        view.selected = Some(("docker".to_owned(), id));
        view.sync(&sample, None);
        assert_eq!(view.page, 1);
        assert_eq!(view.usage(PAGE_SIZE), Some("1.0 GiB"));
        assert!(view.usage(0).is_none());
        sample.containers.swap(0, PAGE_SIZE);
        sample.devices[0].owners[0].container = Some(0);
        view.sync(&sample, None);
        assert_eq!(view.page, 0);
        assert_eq!(view.usage(0), Some("1.0 GiB"));
        assert!(view.usage(PAGE_SIZE).is_none());
        view.page = 8;
        view.sync(&Snapshot::default(), None);
        assert_eq!(view.page, 0);
        assert!(view.selected.is_none());
    }
    #[test]
    fn hot_card_sort_and_manual_collapse_survive_samples() {
        let sample = Snapshot::parse(
            "GPU|2|a|H100|9|128|1024|83|100|47\nGPU|10|b|H100|92|256|1024|120|200|49\nGPU|3|c|H100||||||",
        );
        let mut view = CardState::default();
        view.sync(&sample, None);
        assert_eq!(view.groups[0], [0, 2, 1]);
        assert!(view.open.contains("b"));
        view.open.clear();
        view.column = 3;
        view.descending = true;
        view.sync(&sample, None);
        assert_eq!(view.groups[0], [1, 0, 2]);
        assert!(view.open.is_empty());
    }
    #[test]
    fn link_matches_identity_and_partial_sums_only() {
        let id = "a".repeat(64);
        let log = format!("BOX|docker|{id}|worker|running\nGPU|0|aa|H100|10|2048|4096|100|200|50\n\
            GPU|1|ab|H100|20|2048|4096|100|200|50\nPROC|aa|1|1024|{id}|task|0|smi\n\
            PROC|ab|1|-|{id}|task|0|smi");
        let mut view = CardState::default();
        view.selected = Some(("docker".to_string(), id.clone()));
        view.initialized = true;
        view.sync(&Snapshot::parse(&log), None);
        assert_eq!(view.usage(0), Some("≥1.0 GiB"));
        assert_eq!(view.open.len(), 2);
        view.sync(&Snapshot::parse(&log.replace("docker", "podman")), None);
        assert!(view.selected.is_none());
        assert!(view.open.is_empty());
    }
}
