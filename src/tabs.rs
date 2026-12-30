//! Stable tab identities survive drag, close and reconnect. The title is never
//! used as an SSH destination or container identifier.
use super::theme::ui;
use super::{CachedRow, Desk};
use gpui::{prelude::*, *};

// Keep command feedback with its originating tab, even during a drag.
// A tab can reconnect or follow an SSH hop while an action is in flight.
#[derive(Default)]
pub(super) struct ControlState {
    pub busy: bool,
    pub message: String,
    pub epoch: u64,
    node: String,
    hops: Vec<String>,
}
impl ControlState {
    pub fn reset(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.busy = false;
        self.message.clear();
        self.node.clear();
        self.hops.clear();
    }
    pub fn observe(&mut self, node: &str, hops: &[String]) {
        if self.node != node || self.hops != hops {
            self.reset();
            self.node.push_str(node);
            self.hops.extend_from_slice(hops);
        }
    }
    pub fn finish(&mut self, epoch: u64, message: String) -> bool {
        if self.epoch != epoch || !self.busy { return false; }
        self.busy = false;
        self.message = message;
        true
    }
}

pub(super) struct Tab {
    pub boxes: bool,
    pub control: ControlState,
    pub id: usize,
    pub alias: String,
    pub followed: Option<String>,
    pub rows: Vec<CachedRow>,
    pub ready: bool,
    pub wheel: f32,
    serial: usize,
}
impl Tab {
    pub fn new(id: usize) -> Self {
        Self {
            id,
            boxes: false,
            control: ControlState::default(),
            alias: String::new(),
            followed: None,
            rows: Vec::new(),
            ready: false,
            wheel: 0.,
            serial: 1,
        }
    }
    // Each split receives wheel events independently of keyboard focus.
    // Preserve sub-line trackpad motion with the pane, including during drags.
    pub fn wheel_lines(&mut self, delta: f32) -> i32 {
        self.wheel += delta;
        let lines = self.wheel.trunc() as i32;
        self.wheel -= lines as f32;
        lines
    }
}
#[derive(Clone, Copy)]
pub(super) struct Menu {
    pub id: usize,
    x: f32,
    y: f32,
    confirm: bool,
    selected: Option<Action>,
}
#[derive(Clone)]
struct Drag {
    id: usize,
    label: String,
}
impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .px_3()
            .py_1()
            .border_1()
            .border_color(rgb(ui().accent))
            .bg(rgb(ui().popup))
            .shadow_lg()
            .text_color(rgb(ui().accent))
            .text_size(px(13.))
            .child(self.label.clone())
    }
}
fn remap(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}
fn relocate<T>(items: &mut Vec<T>, from: usize, to: usize) {
    let item = items.remove(from);
    items.insert(to, item);
}
fn display(host: &str, target: Option<&str>, alias: &str, serial: usize) -> String {
    let mut name = if alias.is_empty() {
        host.to_owned()
    } else {
        alias.to_owned()
    };
    if let Some(c) = target {
        name.push_str(" / ");
        name.push_str(c)
    }
    if serial > 1 {
        name.push_str(&format!(" ({serial})"))
    }
    name
}
#[derive(Clone, Copy, PartialEq)]
enum Action {
    Rename,
    Copy,
    Duplicate,
    New,
    Split,
    Retry,
    Close,
    Others,
    Keep,
    Cancel,
}
impl Desk {
    pub(super) fn register_tab(&mut self) {
        let p = self.panes.last().unwrap();
        let mut t = Tab::new(self.next_id);
        self.next_id += 1;
        t.serial = self
            .tab_data
            .iter()
            .zip(&self.panes)
            .filter(|(_, other)| other.host == p.host && other.target == p.target)
            .map(|(tab, _)| tab.serial)
            .max()
            .unwrap_or(0)
            + 1;
        self.tab_data.push(t)
    }
    pub(super) fn title(&self, i: usize) -> String {
        let p = &self.panes[i];
        let t = &self.tab_data[i];
        display(
            t.followed.as_deref().unwrap_or(&p.host),
            p.target.as_ref().map(|(_, n)| n.as_str()),
            &t.alias,
            t.serial,
        )
    }
    pub(super) fn move_tab(&mut self, id: usize, dest: usize, cx: &mut Context<Self>) {
        let Some(from) = self.tab_data.iter().position(|t| t.id == id) else {
            return;
        };
        let Some(to) = self.tab_data.iter().position(|t| t.id == dest) else {
            return;
        };
        if from == to {
            return;
        }
        relocate(&mut self.panes, from, to);
        relocate(&mut self.tab_data, from, to);
        self.active = remap(self.active, from, to);
        self.peer = self.peer.map(|p| remap(p, from, to));
        self.tabs.scroll_to_item(to);
        cx.notify()
    }
    pub(super) fn state(&self, i: usize) -> (&'static str, u32) {
        let p = &self.panes[i];
        if p.ended {
            return ("已断开", ui().muted);
        }
        if self.tab_data[i].followed.is_some() {
            return ("SSH 跟随中", ui().success);
        }
        if p.host == "local" {
            return ("本机运行中", ui().success);
        }
        if self.tab_data[i].ready {
            return ("SSH 已连接", ui().success);
        }
        if p.link.is_none() {
            return ("SSH 运行中 · 未核验登录", ui().info);
        }
        ("等待 SSH 登录", ui().warning)
    }
    pub(super) fn begin_rename(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.overlay == super::Overlay::Find { self.close_dialog(cx); }
        self.menu = None;
        self.ime.clear();
        self.error.clear();
        self.rename = Some(self.tab_data[i].id);
        self.entry = Some(self.tab_data[i].alias.clone());
        self.replace_name = true;
        cx.notify()
    }
    pub(super) fn rename_target(&self) -> Option<usize> {
        let id = self.rename?;
        self.tab_data.iter().position(|t| t.id == id)
    }
    pub(super) fn save_name(&mut self, value: &str) {
        let name = value.trim();
        if name.chars().count() > 48 || name.chars().any(char::is_control) {
            self.error = "请使用不超过 48 个字符的单行名称".into();
            return;
        }
        if let Some(i) = self.rename_target() {
            self.tab_data[i].alias = name.to_owned()
        }
        self.entry = None;
        self.rename = None;
        self.error.clear();
        self.ime.clear();
        self.replace_name = false;
    }
    pub(super) fn tab_element(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let id = self.tab_data[i].id;
        let label = self.title(i);
        let (state, color) = self.state(i);
        let drag = Drag {
            id,
            label: label.clone(),
        };
        let active = i == self.active;
        let highlighted = self.menu.is_some_and(|m| m.id == id);
        let u = ui();
        div()
            .id(("session", id))
            .flex()
            .items_center()
            .flex_none()
            .h(px(35.))
            .pr_1()
            .rounded_lg()
            .border_1()
            .border_color(rgb(if active {
                super::theme::mix(u.bar, u.accent, 27)
            } else {
                u.bar
            }))
            .text_color(rgb(if active { u.fg } else { u.muted }))
            .bg(rgb(if active {
                u.active
            } else if highlighted {
                u.hover
            } else {
                u.bar
            }))
            .hover(move |d| {
                d.text_color(rgb(u.fg))
                    .bg(rgb(if active { u.active } else { u.hover }))
            })
            .drag_over::<Drag>(|d, _, _, _| {
                d.bg(rgb(ui().active))
                    .border_l_2()
                    .border_color(rgb(ui().accent))
            })
            .on_drop(cx.listener(move |s, drag: &Drag, _, cx| s.move_tab(drag.id, id, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    s.ime.clear();
                    s.menu = Some(Menu {
                        id,
                        x: f32::from(e.position.x),
                        y: f32::from(e.position.y),
                        confirm: false,
                        selected: None,
                    });
                    cx.notify()
                }),
            )
            .child(
                div()
                    .id(("tab", id))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .pl_3()
                    .pr_1()
                    .min_w(px(94.))
                    .h(px(32.))
                    .child(div().flex_none().size(px(7.)).rounded_full().bg(rgb(color)))
                    .child(
                        div()
                            .max_w(px(180.))
                            .text_size(px(12.5))
                            .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .truncate()
                            .child(label),
                    )
                    .when(self.panes[i].ended, |d| d.child(super::small(state)))
                    .on_drag(drag, |value, _, _, cx| cx.new(|_| value.clone()))
                    .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                        if e.click_count() == 2 {
                            s.begin_rename(i, cx)
                        } else {
                            s.select(i);
                            cx.notify()
                        }
                    })),
            )
            .child(
                div()
                    .id(("close", id))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(21.))
                    .rounded_md()
                    .text_size(px(15.))
                    .text_color(rgb(u.muted))
                    .hover(|d| d.bg(rgb(ui().border)).text_color(rgb(ui().fg)))
                    .child("×")
                    .on_click(cx.listener(move |s, _, _, cx| s.close_tab(i, cx))),
            )
    }
    fn run_tab_action(&mut self, id: usize, action: Action, cx: &mut Context<Self>) {
        let Some(m) = self.menu.take().filter(|m| m.id == id) else {
            return;
        };
        let Some(i) = self.tab_data.iter().position(|t| t.id == id) else {
            return;
        };
        let host = self.panes[i].host.clone();
        match action {
            Action::Rename => self.begin_rename(i, cx),
            Action::Copy => cx.write_to_clipboard(ClipboardItem::new_string(host)),
            Action::Duplicate => self.duplicate_session(i, false),
            Action::New => self.add(&host, false),
            Action::Split => {
                self.select(i);
                self.duplicate_session(i, true)
            }
            Action::Retry => {
                self.select(i);
                self.retry()
            }
            Action::Close => self.close_tab(i, cx),
            Action::Others => self.menu = Some(Menu { confirm: true, selected: None, ..m }),
            Action::Keep if m.confirm => {
                self.select(i);
                let pane = self.panes.remove(i);
                let meta = self.tab_data.remove(i);
                self.panes = vec![pane];
                self.tab_data = vec![meta];
                self.active = 0;
                self.peer = None;
                self.tabs.scroll_to_item(0);
            }
            _ => {}
        }
        cx.notify()
    }
    fn tab_choices(&self, m: Menu, i: usize) -> Vec<(Action, &'static str)> {
        let p = &self.panes[i];
        let following = self.tab_data[i].followed.is_some();
        let mut choices = vec![];
        if m.confirm {
            choices.push((Action::Cancel, "取消"));
            choices.push((Action::Keep, "确认关闭其他标签"));
        } else {
            choices.push((Action::Rename, "重命名"));
            if p.host != "local" {
                choices.push((Action::Copy, if following { "复制初始地址" } else { "复制连接地址" }))
            }
            if p.target.is_some() {
                choices.push((Action::Duplicate, "新建同容器会话"));
            }
            choices.push((Action::New, if following { "新建初始主机会话" } else { "新建同主机会话" }));
            choices.push((Action::Split, if following { "在初始主机分屏" } else { "新建分屏" }));
            if p.ended {
                choices.push((Action::Retry, "重新连接"))
            }
            choices.push((Action::Close, "关闭标签"));
            if self.panes.len() > 1 {
                choices.push((Action::Others, "关闭其他标签…"))
            }
        }
        choices
    }
    pub(super) fn tab_menu_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(m) = self.menu else { return };
        let Some(i) = self.tab_data.iter().position(|t| t.id == m.id) else {
            self.menu = None;
            return;
        };
        let choices = self.tab_choices(m, i);
        // Keep identity instead of an index: reconnect may appear while
        // the menu is open. Enter must never activate a different action.
        let current = choices.iter().position(|(a, _)| Some(*a) == m.selected);
        let n = choices.len();
        let next = match key {
            "down" => current.map_or(0, |i| (i + 1) % n),
            "up" => current.map_or(n - 1, |i| (i + n - 1) % n),
            "enter" => {
                if let Some(j) = current {
                    self.run_tab_action(m.id, choices[j].0, cx)
                }
                return;
            }
            _ => {
                self.menu = None;
                return;
            }
        };
        self.menu = Some(Menu { selected: Some(choices[next].0), ..m });
    }
    pub(super) fn tab_menu(
        &self,
        m: Menu,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let i = self.tab_data.iter().position(|t| t.id == m.id).unwrap();
        let p = &self.panes[i];
        let (state, color) = self.state(i);
        let choices = self.tab_choices(m, i);
        let w = 254f32.min((width - 12.).max(1.));
        let mut list = div()
            .id("tab-actions")
            .absolute()
            .occlude()
            .left(px(m.x.min(width - w - 6.).max(6.)))
            .top(px(m.y.min(height - 345.).max(6.)))
            .w(px(w))
            .max_h(px((height - 14.).max(60.)))
            .overflow_y_scroll()
            .p_1()
            .text_size(px(12.5))
            .rounded_lg()
            .shadow_lg()
            .border_1()
            .border_color(rgb(ui().border))
            .bg(rgb(ui().popup))
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.menu = None;
                cx.stop_propagation();
                cx.notify()
            }))
            .child(
                div()
                    .px_2()
                    .py_2()
                    .mb_1()
                    .border_b_1()
                    .border_color(rgb(ui().border))
                    .child(
                        div().flex().items_center().gap_2()
                            .child(div().size(px(7.)).rounded_full().bg(rgb(color)))
                            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(state))
                            .child(div().flex_1())
                            .when(i < 9, |d| d.child(super::small(if cfg!(target_os = "macos") {
                                format!("⌘ {}", i + 1)
                            } else {
                                format!("Ctrl Shift {}", i + 1)
                            }))),
                    )
                    .child(
                        super::small(display(
                            &p.host,
                            p.target.as_ref().map(|t| t.1.as_str()),
                            "",
                            1,
                        ))
                        .truncate(),
                    )
                    .when_some(self.tab_data[i].followed.as_ref(), |d, dest| {
                        d.child(super::small(format!("当前目标  {dest}")).truncate())
                    })
                    .when(m.confirm, |d| {
                        d.child(div().mt_1().text_color(rgb(ui().danger)).child(format!(
                            "保留「{}」，关闭其余 {} 个会话。前台任务可能中断。",
                            self.title(i),
                            self.panes.len() - 1
                        )))
                    }),
            );
        for (ix, (act, text)) in choices.into_iter().enumerate() {
            if matches!(act, Action::Close) {
                list = list.child(div().flex_none().mt_1().mb_1().h(px(1.)).bg(rgb(ui().border)));
            }
            let symbol = match act {
                Action::Rename => "Aa",
                Action::Copy => "⧉",
                Action::Duplicate | Action::New => "＋",
                Action::Split => "◫",
                Action::Retry => "↻",
                Action::Close | Action::Others | Action::Keep => "×",
                Action::Cancel => "←",
            };
            list = list.child(
                div()
                    .id(("tab-action", ix))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(31.))
                    .flex_none()
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .hover(|d| d.bg(rgb(ui().hover)))
                    .when(m.selected == Some(act), |d| d.bg(rgb(ui().active)))
                    .when(matches!(act, Action::Close | Action::Keep), |d| {
                        d.text_color(rgb(ui().danger))
                    })
                    .child(
                        div().w(px(18.)).text_size(px(12.))
                            .text_color(rgb(ui().muted)).child(symbol),
                    )
                    .child(text)
                    .on_click(cx.listener(move |s, _, _, cx| s.run_tab_action(m.id, act, cx))),
            )
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::{display, relocate, remap};
    #[test]
    fn split_scroll_residue_stays_with_each_tab_after_drag() {
        let mut tabs = vec![super::Tab::new(4), super::Tab::new(7)];
        assert_eq!(tabs[0].wheel_lines(0.75), 0);
        assert_eq!(tabs[1].wheel_lines(0.5), 0);
        relocate(&mut tabs, 0, 1);
        assert_eq!(tabs[1].wheel_lines(0.25), 1);
        assert_eq!(tabs[0].wheel_lines(0.5), 1);
        assert_eq!(tabs[1].wheel_lines(-2.25), -2);
        assert_eq!(tabs[0].wheel_lines(-0.75), 0);
        assert_eq!(tabs[1].wheel_lines(-0.75), -1);
    }
    #[test]
    fn control_results_stay_on_tab_and_drop_after_reroute() {
        let mut tabs = vec![super::Tab::new(4), super::Tab::new(7)];
        tabs[0].control.observe("gpu", &[]);
        tabs[0].control.busy = true;
        let epoch = tabs[0].control.epoch;
        relocate(&mut tabs, 0, 1);
        assert_eq!(tabs[1].id, 4);
        assert!(!tabs[0].control.busy);
        tabs[1].control.observe("gpu", &[]);
        assert!(tabs[1].control.finish(epoch, "done".into()));
        assert!(tabs[0].control.message.is_empty());
        let state = &mut tabs[1].control;
        state.observe("gpu", &["jump".into()]);
        assert!(state.message.is_empty());
        state.busy = true;
        assert!(!state.finish(epoch, "stale".into()));
        assert!(state.busy);
        state.observe("node2", &[]);
        assert!(!state.busy);
    }
    #[test]
    fn all_drag_positions_keep_both_panes() {
        for count in 2..9 {
            for from in 0..count {
                for to in 0..count {
                    let mut v: Vec<_> = (0..count).collect();
                    relocate(&mut v, from, to);
                    for before in 0..count {
                        assert_eq!(v[remap(before, from, to)], before)
                    }
                }
            }
        }
    }
    #[test]
    fn names() {
        assert_eq!(
            display("gpu01", Some("sglang"), "", 2),
            "gpu01 / sglang (2)"
        );
        assert_eq!(display("gpu01", None, "推理调试", 1), "推理调试");
        assert_eq!(display("gpu01", Some("triton"), "算子", 1), "算子 / triton");
    }
}
