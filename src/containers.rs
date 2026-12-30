use super::{sidebar::meter, theme::ui};
use super::{Desk, small};
use fluxterm::monitor::{Action, Container, Snapshot, control};
use gpui::{prelude::*, *};

fn still_running(a: &Snapshot, id: &str, target: &(String, String)) -> bool {
    id.len() == 64 && !a.inventory_only && a.error.is_empty() && a.hops.is_empty() && a.containers.iter().any(|item| {
        item.engine == target.0 && item.name == target.1 && item.id == id && item.status == "running"
    })
}

impl Desk {
    pub(super) fn container_row(&self, index: usize, c: &Container, width: f32, cx: &mut Context<Self>) -> Div {
        let revision = self.revision;
        let running = c.status == "running";
        let browsing = self.browsing();
        let key = if c.id.is_empty() {
            format!("{}-name-{}", c.engine, c.name)
        } else {
            format!("{}-{}", c.engine, c.id)
        };
        let expanded = self.manage.as_ref() == Some(&key);
        let available =
            !self.panes[self.active].ended && !self.paused && self.visible && !self.tab_data[self.active].control.busy
                && self.stats.as_ref().is_some_and(|a| !a.inventory_only && a.error.is_empty() && a.hops.is_empty());
        let pane = &self.panes[self.active];
        let current = !pane.ended && pane.target.as_ref().is_some_and(|(engine, _)| *engine == c.engine)
            && pane.container_id.as_deref() == Some(c.id.as_str());
        let linked = self.expanded_cards.linked(c);
        let usage = self.expanded_cards.usage(index);
        let name = div()
            .flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD)
            .child(c.name.clone());
        let mut line = div().flex().gap_2().items_center().h(px(23.))
            .child(div().size(px(6.)).flex_none().rounded_full()
                .bg(rgb(if running { ui().success } else { ui().muted })));
        line = if usage.is_some() {
            line.child(self.owner_link(name, "inspect", c, None, cx))
        } else {
            line.child(name)
        };
        let mut row = div()
            .flex_none()
            .py_2()
            .px_1()
            .border_b_1()
            .border_color(rgb(ui().border))
            .when(linked, |d| d.bg(rgb(ui().active)).rounded_md())
            .child(
                line.child(small(if browsing { c.state().to_owned() } else if running { c.engine.clone() } else {
                        format!("{} · {}", c.engine, c.state())
                    }))
                    .when(current, |d| d.child(small("当前").text_color(rgb(ui().success))))
                    .when(!current && running && available && !c.actions().is_empty(), |d| {
                        let id = c.id.clone();
                        let target = (c.engine.clone(), c.name.clone());
                        d.child(
                            div()
                                .id(SharedString::from(format!("enter-{key}")))
                                .cursor_pointer()
                                .text_color(rgb(ui().accent))
                                .child("进入 ↗")
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if s.revision != revision || s.paused || s.tab_data[s.active].control.busy || !s.visible
                                        || s.panes[s.active].ended
                                        || !s.stats.as_ref().is_some_and(|a| still_running(a, &id, &target))
                                    {
                                        return;
                                    }
                                    s.enter_container(target.clone(), id.clone());
                                    cx.notify()
                                })),
                        )
                    })
                    .when(available && !c.actions().is_empty(), |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("manage-{key}")))
                                .cursor_pointer()
                                .rounded_sm()
                                .px_1()
                                .text_color(rgb(ui().muted))
                                .hover(|d| d.bg(rgb(ui().hover)))
                                .child(if expanded { "收起" } else { "···" })
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if revision != s.revision { return; }
                                    s.end_inventory_edit();
                                    s.manage = (!expanded).then(|| key.clone());
                                    cx.notify()
                                })),
                        )
                    }),
            );
        if browsing {
            let identity = c.id.get(..12).unwrap_or("只读");
            row = row.child(small(format!("{}  ·  {identity}", c.engine)));
        }
        if self.stats.as_ref().is_some_and(|s| s.inventory_only) { return row; }
        if running || usage.is_some() {
            // Container CPU is reported per logical core and can exceed 100%.
            // Use the bounded memory-limit reading for the adjacent bar.
            let mut memory = div().flex().items_center().min_w_0().gap_1()
                .child(small(c.mem.clone()).truncate());
            if usage.is_none() || (width >= 344. && c.percent.ends_with('%')) {
                let bar_width = if usage.is_none() { 62. } else { 42. };
                memory = memory.child(meter(&c.percent, bar_width, ui().memory));
            }
            let mut info = div().flex().items_center().justify_between().mt_1().gap_1()
                .child(small(c.usage.clone()).flex_none())
                .child(memory);
            if let Some(value) = usage {
                let label = small(format!("总显存 {value}")).text_color(rgb(ui().accent));
                info = info.child(self.owner_link(label.flex_none(), "vram", c, None, cx));
            }
            row = row.child(info);
            let map = &self.expanded_cards.map;
            let footprint = &map.entries[index];
            if !footprint.cards.is_empty() {
                let mut cards = div().flex().flex_wrap().gap_1().mt_1();
                for (device, value) in &footprint.cards {
                    let card = &map.cards[*device];
                    let focused = matches!(&map.scope, super::placements::Scope::Card(key)
                        if self.stats.as_ref().is_some_and(|s| s.devices[*device].key == *key));
                    let label = small(format!("{}  {}", card.label, value))
                        .flex_none().px_1().rounded_sm().bg(rgb(ui().raised))
                        .text_color(rgb(if focused { ui().accent } else { ui().fg }));
                    if let Some(sample) = self.stats.as_ref() {
                        let key = &sample.devices[*device].key;
                        cards = cards.child(self.owner_link(label, &format!("card-{key}"), c, Some(key.clone()), cx));
                    }
                }
                row = row.child(cards);
            } else if running && !c.id.is_empty() {
                let hint = if map.incomplete { "用卡归属信息不足" } else { "未观测到用卡" };
                row = row.child(small(hint).mt_1());
            }
        }
        if expanded && available {
            let mut buttons = div().mt_1().flex().gap_2();
            for &action in c.actions() {
                let item = c.clone();
                let color = if action == Action::Kill {
                    ui().danger
                } else {
                    ui().fg
                };
                buttons = buttons.child(
                    div()
                        .id(SharedString::from(format!(
                            "{}-{}-{}",
                            c.engine,
                            c.id,
                            action.label()
                        )))
                        .cursor_pointer()
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .bg(rgb(ui().raised))
                        .hover(|d| d.bg(rgb(ui().hover)))
                        .text_color(rgb(color))
                        .child(action.label())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if revision != s.revision || s.tab_data[s.active].control.busy { return; }
                            s.end_inventory_edit();
                            s.ime.clear();
                            s.pending = Some((item.clone(), action));
                            cx.notify()
                        })),
                );
            }
            row = row.child(buttons)
        }
        row
    }
    pub(super) fn confirm_box(
        &self,
        c: &Container,
        action: Action,
        x: f32,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let host = &self.panes[self.active].host;
        let node = self.stats.as_ref().map(|a| a.node.as_str()).unwrap_or_default();
        let machine = if node.is_empty() || node == host.as_str() {
            host.clone()
        } else {
            format!("{node} ({host})")
        };
        let impact = self.stats.as_ref().and_then(|a| {
            let i = a.containers.iter().position(|item| item.engine == c.engine && item.id == c.id)?;
            let map = &self.expanded_cards.map;
            let devices = &map.entries.get(i)?.cards;
            if devices.is_empty() { return None; }
            let labels = devices.iter().map(|(d, _)| map.cards[*d].label.as_str())
                .collect::<Vec<_>>().join("、");
            Some(format!("操作影响整个容器，当前关联 {labels}"))
        });
        let warning = match action {
            Action::Kill => "立即发送 SIGKILL，未保存的训练进度可能丢失。",
            Action::Stop => "容器内任务将中断，超时后可能被强制终止。",
            Action::Restart => "运行中的任务将中断，服务会短暂不可用。",
            Action::Start => "将运行容器原有的启动命令，并占用主机资源。",
        };
        div()
            .absolute()
            .inset_0()
            .bg(rgba(0x030710aa))
            .occlude()
            .child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(90.))
                    .w(px(width))
                    .p(px(18.))
                    .rounded_lg()
                    .bg(rgb(ui().popup))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                        "{}容器 {}？",
                        action.label(),
                        c.name
                    )))
                    .child(div().mt_2().child(small(format!(
                        "{} · {} · {}",
                        machine,
                        c.engine,
                        &c.id[..12]
                    ))))
                    .when_some(impact, |d, text| d.child(small(text).mt_2()))
                    .child(div().mt_2().text_color(rgb(ui().warning)).child(warning))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_3()
                            .mt_4()
                            .child(
                                div()
                                    .id("dismiss-control")
                                    .cursor_pointer()
                                    .px_3()
                                    .py_1()
                                    .child("取消")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.pending = None;
                                        cx.notify()
                                    })),
                            )
                            .child(
                                div()
                                    .id("confirm-control")
                                    .cursor_pointer()
                                    .rounded_md()
                                    .px_3()
                                    .py_1()
                                    .bg(rgb(if action == Action::Start {
                                        ui().accent
                                    } else {
                                        ui().danger
                                    }))
                                    .text_color(rgb(super::theme::contrast(
                                        if action == Action::Start {
                                            ui().accent
                                        } else {
                                            ui().danger
                                        },
                                    )))
                                    .child(format!("确认{}", action.label()))
                                    .on_click(cx.listener(|s, _, _, cx| s.run_control(cx))),
                            ),
                    ),
            )
    }
    fn run_control(&mut self, cx: &mut Context<Self>) {
        let Some((item, action)) = self.pending.take() else {
            return;
        };
        cx.notify();
        let p = &self.panes[self.active];
        if self.tab_data[self.active].control.busy
            || self.paused
            || p.ended
            || !self.visible
            || !self.stats.as_ref().is_some_and(|snap| {
                !snap.inventory_only && snap.error.is_empty() && snap.hops.is_empty() && snap.containers.iter().any(|c| {
                    c.engine == item.engine
                        && c.id == item.id
                        && c.name == item.name
                        && c.status == item.status
                        && c.actions().contains(&action)
                })
            })
        {
            self.tab_data[self.active].control.message = "状态已变，请刷新后重试".into();
            return;
        }
        let host = p.host.clone();
        let link = p.link.clone();
        let label = format!(
            "{} · {} · {} {}",
            host,
            item.engine,
            action.label(),
            item.name
        );
        self.tab_data[self.active].control.busy = true;
        self.tab_data[self.active].control.message = format!("{label} …");
        self.manage = None;
        let source = self.tab_data[self.active].id;
        let epoch = self.tab_data[self.active].control.epoch;
        let job = self
            .rt
            .spawn(async move { control(&host, link.as_ref(), &item, action).await });
        cx.spawn(async move |weak, cx| {
            let result = match job.await {
                Ok(Ok(())) => format!("{label} · 命令完成"),
                Ok(Err(e)) => format!("{label} · {e}"),
                Err(_) => format!("{label} · 结果未知，请刷新"),
            };
            let _ = weak.update(cx, |s, cx| {
                let Some(i) = s.tab_data.iter().position(|tab| tab.id == source) else { return; };
                if s.tab_data[i].control.finish(epoch, result) && i == s.active {
                    s.refresh(i);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Snapshot, still_running};
    #[test]
    fn enter_rechecks_identity_after_refresh() {
        let id = "a".repeat(64);
        let target = ("docker".to_owned(), "serve".to_owned());
        let mut sample = Snapshot::parse(&format!("BOX|docker|{id}|serve|running"));
        assert!(still_running(&sample, &id, &target));
        assert!(!still_running(&sample, &"b".repeat(64), &target));
        sample.inventory_only = true;
        assert!(!still_running(&sample, &id, &target));
        sample.inventory_only = false;
        sample.hops.push("other".to_owned());
        assert!(!still_running(&sample, &id, &target));
        sample.hops.clear();
        sample.containers[0].status = "exited".to_owned();
        assert!(!still_running(&sample, &id, &target));
    }
}
