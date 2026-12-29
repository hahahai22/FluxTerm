#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(target_os = "macos")]
const MONO: &str = "Menlo";
#[cfg(windows)]
const MONO: &str = "Consolas";
#[cfg(target_os = "linux")]
const MONO: &str = "DejaVu Sans Mono";
mod containers;
mod ime;
mod tabs;
mod theme;
use alacritty_terminal::vte::ansi::Color;
use alacritty_terminal::vte::ansi::NamedColor;
use fluxterm::Session;
use fluxterm::monitor::{Feed, Snapshot, Wake};
use gpui::{prelude::*, *};
use std::time::Duration;
use theme::ui;
fn ink(color: Color, palette: &theme::Palette) -> u32 {
    let i = match color {
        Color::Spec(c) => return (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32,
        Color::Named(NamedColor::Background) => return palette[0],
        Color::Named(n) => n as usize,
        Color::Indexed(i) => i as usize,
    };
    match i {
        0..=15 => palette[4 + i % 8],
        16..=231 => {
            let k = i - 16;
            let p = [0, 95, 135, 175, 215, 255];
            p[k / 36] * 65536 + p[k / 6 % 6] * 256 + p[k % 6]
        }
        232..=255 => (8 + 10 * (i as u32 - 232)) * 0x10101,
        _ => palette[1],
    }
}
type CachedRow = (SharedString, Vec<TextRun>);
fn row(cells: Vec<fluxterm::Glyph>, palette: &theme::Palette, cursor_fg: u32) -> CachedRow {
    let mut text = String::with_capacity(cells.len());
    let mut runs: Vec<TextRun> = Vec::new();
    let mut previous = None;
    for (ch, c, bg, cursor, inverse) in cells {
        text.push(ch);
        let style = (c, bg, cursor, inverse);
        if previous == Some(style) {
            runs.last_mut().unwrap().len += ch.len_utf8();
            continue;
        }
        previous = Some(style);
        let fg = ink(c, palette);
        let back = ink(bg, palette);
        let (fg, back) = if cursor {
            (cursor_fg, palette[3])
        } else if inverse {
            (back, fg)
        } else {
            (fg, back)
        };
        let color = rgb(fg).into();
        let background_color = (back != palette[0]).then(|| rgb(back).into());
        if let Some(r) = runs
            .last_mut()
            .filter(|r| r.color == color && r.background_color == background_color)
        {
            r.len += ch.len_utf8()
        } else {
            runs.push(TextRun {
                len: ch.len_utf8(),
                font: font(MONO),
                color,
                background_color,
                underline: None,
                strikethrough: None,
            })
        }
    }
    // Plain rows inherit the panel font and color. Avoid a per-frame
    // TextRun clone and StyledText allocation for ordinary shell output.
    if runs.len() == 1 && runs[0].background_color.is_none()
        && runs[0].color == Hsla::from(rgb(palette[1]))
    {
        runs = Vec::new();
    }
    (text.into(), runs)
}
fn after_close(
    active: usize,
    peer: Option<usize>,
    closed: usize,
    len: usize,
) -> (usize, Option<usize>) {
    let shift = |n: usize| n - usize::from(n > closed);
    if active == closed {
        return (peer.map(shift).unwrap_or(closed.min(len - 2)), None);
    }
    (shift(active), peer.filter(|&n| n != closed).map(shift))
}
fn ctrl_char(key: &str) -> Option<char> {
    match key {
        "space" | " " | "2" => Some('\0'),
        "3" => Some('\x1b'),
        "4" => Some('\x1c'),
        "5" => Some('\x1d'),
        "6" => Some('\x1e'),
        "7" => Some('\x1f'),
        "8" | "?" => Some('\x7f'),
        _ => match key.as_bytes() {
            [b] if b.is_ascii_alphabetic() || (b'@'..=b'_').contains(b) => Some((b & 31) as char),
            _ => None,
        },
    }
}
#[cfg(test)]
mod tab_tests {
    use super::{after_close, ctrl_char};
    #[test]
    fn control_keys() {
        assert_eq!(ctrl_char("3"), Some('\x1b'));
        assert_eq!(ctrl_char("c"), Some('\x03'));
        assert_eq!(ctrl_char("s"), Some('\x13'));
        assert_eq!(ctrl_char("1"), None);
    }
    #[test]
    fn colored_and_plain_utf8_runs() {
        use super::{row, Color, NamedColor};
        let p = super::theme::Settings::default().palette();
        let plain = |ch| (ch, Color::Named(NamedColor::Foreground), Color::Named(NamedColor::Background), false, false);
        let cells = vec![plain('算'), plain('子')];
        let (t, runs) = row(cells.clone(), &p, 0);
        assert_eq!(t.len(), 6);
        assert!(runs.is_empty());
        let mut styled = cells;
        let mut cursor = plain(' ');
        cursor.3 = true;
        styled.push(cursor);
        let (_, runs) = row(styled, &p, 0);
        assert_eq!(runs.iter().map(|r| r.len).collect::<Vec<_>>(), [6, 1]);
    }
    #[test]
    fn tab_close_preserves_selection() {
        assert_eq!(after_close(2, Some(1), 0, 3), (1, Some(0)));
        assert_eq!(after_close(2, Some(0), 2, 3), (0, None));
        assert_eq!(after_close(0, Some(1), 1, 2), (0, None));
        assert_eq!(after_close(1, None, 1, 2), (0, None));
    }
}
struct Desk {
    theme: theme::Settings,
    editor: Option<theme::Editor>,
    panes: Vec<Session>,
    tab_data: Vec<tabs::Tab>,
    next_id: usize,
    rename: Option<usize>,
    replace_name: bool,
    menu: Option<tabs::Menu>,
    last_title: String,
    ime: ime::Composition,
    font_size: u8,
    anchor: (f32, f32),
    wheel: f32,
    active: usize,
    peer: Option<usize>,
    focus: FocusHandle,
    stats: Option<Snapshot>,
    feed: Option<Feed>,
    rt: tokio::runtime::Handle,
    wake: Wake,
    paused: bool,
    hidden: bool,
    brief: bool,
    summary: String,
    visible: bool,
    details: bool,
    expanded_cards: std::collections::BTreeSet<String>,
    manage: Option<String>,
    pending: Option<(fluxterm::monitor::Container, fluxterm::monitor::Action)>,
    busy: bool,
    revision: u64,
    message: String,
    hosts: Option<fluxterm::config::Hosts>,
    scan: u64,
    tabs: ScrollHandle,
    entry: Option<String>,
    error: String,
}
impl Desk {
    fn metrics(&self, input: bool) -> (f32, f32, f32) {
        let size = if input && self.entry.is_some() { 13. } else { self.font_size as f32 };
        (size, size * 7.84 / 13., (size * 19. / 13.).round())
    }
    fn open_ssh(&mut self, cx: &mut Context<Self>) {
        self.ime.clear();
        self.error.clear();
        self.rename = None;
        self.menu = None;
        self.replace_name = false;
        self.entry = Some(String::new());
        self.hosts = None;
        self.scan += 1;
        let scan = self.scan;
        let task = cx.background_executor().spawn(async {
            match std::env::home_dir() {
                Some(home) => fluxterm::config::Hosts::load(&home),
                None => Default::default(),
            }
        });
        cx.spawn(async move |weak, cx| {
            let hosts = task.await;
            let _ = weak.update(cx, |s, cx| {
                if s.scan == scan && s.entry.is_some() && s.rename.is_none() {
                    s.hosts = Some(hosts);
                    cx.notify()
                }
            });
        })
        .detach();
        cx.notify()
    }
    fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.rename = None;
        self.replace_name = false;
        self.entry = None;
        self.ime.clear();
        self.error.clear();
        cx.notify()
    }
    fn close_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.panes.len() {
            return;
        }
        if self.panes.len() == 1 {
            cx.quit();
            return;
        }
        let active = self.active;
        let (next, peer) = after_close(active, self.peer, i, self.panes.len());
        self.panes.remove(i);
        self.tab_data.remove(i);
        self.active = next;
        self.peer = peer;
        if active == i {
            self.expanded_cards.clear();
            self.manage = None;
            self.pending = None;
            self.ime.clear();
            self.error.clear();
            self.wheel = 0.;
            self.reset_target();
            self.refresh(next);
        }
        self.tabs.scroll_to_item(next);
        cx.notify()
    }
    fn retry(&mut self) {
        let i = self.active;
        if self.panes[i].ended {
            let p = &self.panes[i];
            match Session::connect(&p.host, p.target.clone(), self.wake.clone()) {
                Ok(p) => {
                    self.panes[i] = p;
                    self.tab_data[i].rows.clear();
                    self.tab_data[i].ready = false;
                    self.tab_data[i].followed = None;
                    self.reset_target();
                    self.error.clear()
                }
                Err(e) => {
                    self.error = e.to_string();
                    return;
                }
            }
        }
        self.paused = false;
        self.refresh(i)
    }
    fn select(&mut self, i: usize) {
        if self.active != i {
            self.expanded_cards.clear();
            self.manage = None;
            self.pending = None;
            self.ime.clear();
            self.entry = None;
            self.error.clear();
            self.wheel = 0.;
            self.reset_target();
            self.refresh(i)
        }
        if self.peer == Some(i) {
            self.peer = Some(self.active)
        }
        self.active = i;
        self.tabs.scroll_to_item(i);
    }
    fn reset_target(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.feed = None;
        self.stats = None;
        self.pending = None;
        self.manage = None;
        self.message.clear();
        self.expanded_cards.clear();
        self.details = false;
    }
    fn set_brief(&mut self, brief: bool, cx: &mut Context<Self>) {
        self.brief = brief;
        self.hidden = false;
        // Only the sample shape changes. Keep the target revision and
        // results of container commands that are still running.
        self.stats = None;
        self.pending = None;
        self.manage = None;
        self.expanded_cards.clear();
        self.details = false;
        self.refresh(self.active);
        cx.notify()
    }
    fn refresh(&mut self, i: usize) {
        self.feed = None;
        if self.visible && !self.paused && !self.hidden && !self.panes[i].ended {
            self.feed = Some(Feed::start(
                self.panes[i].host.clone(),
                self.panes[i].link.clone(),
                self.panes[i].tracking().map(str::to_owned),
                self.brief,
                self.wake.clone(),
                &self.rt,
            ));
        }
    }
    fn add(&mut self, h: &str, split: bool) {
        self.launch(h, None, split)
    }
    fn launch(&mut self, h: &str, target: Option<(String, String)>, split: bool) {
        let shared = self
            .panes
            .iter()
            .find(|p| {
                !p.ended && p.host == h && p.link.as_ref().is_some_and(|l| l.socket().exists())
            })
            .and_then(|p| p.link.clone());
        match Session::connect_shared(h, target, self.wake.clone(), shared) {
            Ok(p) => {
                self.peer = split.then_some(self.active);
                self.panes.push(p);
                self.register_tab();
                self.select(self.panes.len() - 1);

                self.error.clear();
                self.entry = None
            }
            Err(e) => self.error = e.to_string(),
        }
    }
    fn submit_entry(&mut self) {
        if let Some(s) = self.entry.clone() {
            if self.rename.is_some() {
                self.save_name(&s);
                return;
            }
            match fluxterm::ssh::Endpoint::parse(&s) {
                Err(e) => self.error = e.to_string(),
                Ok(_) => self.add(
                    if s.trim() == "local" {
                        "ssh local"
                    } else {
                        s.trim()
                    },
                    false,
                ),
            }
        }
    }
    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let key = k.key.as_str();
        let m = k.modifiers;
        let shortcut = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control && m.shift
        };
        if self.editor.is_some() {
            self.theme_key(k, cx);
            return;
        }
        if self.entry.is_none()
            && self.menu.is_none()
            && self.pending.is_none()
            && shortcut
            && (key == "y" || key == ",")
        {
            self.open_theme(cx);
            cx.stop_propagation();
            return;
        }
        if self.menu.is_some() {
            self.menu = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.pending.is_some() {
            cx.stop_propagation();
            if key == "escape" {
                self.pending = None;
                cx.notify()
            }
            return;
        }
        // Printable text must reach the macOS input context once, including Space.
        if !shortcut
            && !m.control
            && (!self.ime.text.is_empty()
                || (k.key_char.is_some()
                    && !matches!(
                        key,
                        "enter"
                            | "tab"
                            | "backspace"
                            | "escape"
                            | "delete"
                            | "up"
                            | "down"
                            | "left"
                            | "right"
                            | "pageup"
                            | "pagedown"
                            | "home"
                            | "end"
                    )))
        {
            return;
        }
        cx.stop_propagation();
        if shortcut || m.shift || self.entry.is_some() {
            cx.notify()
        }
        if self.entry.is_some() && shortcut && key == "w" {
            self.close_dialog(cx);
            return;
        }
        if let Some(mut s) = self.entry.take() {
            self.error.clear();
            if self.rename.is_some() && shortcut && key == "a" {
                self.replace_name = true;
                self.entry = Some(s);
                return;
            }
            if self.rename.is_some()
                && self.replace_name
                && (key == "backspace" || key == "delete" || (shortcut && key == "v"))
            {
                s.clear();
                self.replace_name = false
            }
            if shortcut && key == "v" {
                if let Some(v) = cx.read_from_clipboard().and_then(|x| x.text()) {
                    s.push_str(v.trim())
                }
                self.entry = Some(s);
                return;
            }
            match key {
                "escape" => {
                    self.close_dialog(cx);
                    return;
                }
                "enter" => {
                    self.entry = Some(s);
                    self.submit_entry();
                    return;
                }
                "backspace" => {
                    s.pop();
                }
                _ => {
                    if !shortcut
                        && !m.control
                        && let Some(c) = &k.key_char
                    {
                        if self.replace_name {
                            s.clear();
                            self.replace_name = false
                        }
                        s.push_str(c)
                    }
                }
            }
            self.entry = Some(s);
            return;
        }
        // On X11 a shifted symbol can already include Shift in the key name.
        // Keep Ctrl+_ (readline undo) available on layouts which report it.
        if shortcut || (!cfg!(target_os = "macos") && m.control && !m.alt) {
            let next = match key {
                "=" | "+" | "plus" | "equal" => Some((self.font_size + 1).min(32)),
                "-" | "minus" => Some((self.font_size - 1).max(9)),
                "_" | "underscore" if shortcut => Some((self.font_size - 1).max(9)),
                "0" | ")" | "parenright" => Some(13),
                _ => None,
            };
            if let Some(size) = next {
                self.font_size = size;
                cx.notify();
                return;
            }
        }
        let i = self.active;
        if shortcut {
            match key {
                "n" => self.add("local", false),
                "b" => {
                    self.hidden = !self.hidden;
                    self.refresh(i)
                }
                "p" => {
                    self.paused = !self.paused;
                    self.refresh(i)
                }
                "t" => self.open_ssh(cx),
                "d" => {
                    let h = self.panes[i].host.clone();
                    self.add(&h, true)
                }
                "s" => {
                    self.peer = if self.peer.is_some() || self.panes.len() < 2 {
                        None
                    } else {
                        Some(if i == 0 { 1 } else { i - 1 })
                    }
                }
                "r" => self.retry(),
                "w" => self.close_tab(i, cx),
                "c" => {
                    if let Some(text) = self.panes[i].selected() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text))
                    }
                }
                "v" => {
                    if let Some(s) = cx.read_from_clipboard().and_then(|x| x.text()) {
                        self.panes[i].paste(&s)
                    }
                }
                "q" => cx.quit(),
                _ => {
                    if let Ok(n) = key.parse::<usize>() {
                        if n > 0 && n <= self.panes.len() {
                            self.select(n - 1)
                        }
                    }
                }
            }
            return;
        }
        if self.panes[i].ended && key == "enter" {
            self.retry();
            cx.notify();
            return;
        }
        let p = &mut self.panes[i];
        if m.shift && matches!(key, "pageup" | "pagedown") {
            p.scroll(if key == "pageup" { 16 } else { -16 });
            return;
        }
        let v = if m.control && (key.len() == 1 || key == "space") {
            ctrl_char(key).map(|c| c.to_string()).unwrap_or_else(|| key.to_string())
        } else {
            match key {
                "enter" => "\r",
                "space" => " ",
                "backspace" => "\x7f",
                "escape" => "\x1b",
                "tab" if m.shift => "\x1b[Z",
                "tab" => "\t",
                "delete" => "\x1b[3~",
                "insert" => "\x1b[2~",
                "f1" => "\x1bOP",
                "f2" => "\x1bOQ",
                "f3" => "\x1bOR",
                "f4" => "\x1bOS",
                "f5" => "\x1b[15~",
                "f6" => "\x1b[17~",
                "f7" => "\x1b[18~",
                "f8" => "\x1b[19~",
                "f9" => "\x1b[20~",
                "f10" => "\x1b[21~",
                "f11" => "\x1b[23~",
                "f12" => "\x1b[24~",
                "home" => "\x1b[H",
                "end" => "\x1b[F",
                "pageup" => "\x1b[5~",
                "pagedown" => "\x1b[6~",
                "up" | "down" | "right" | "left" => {
                    let suffix = match key {
                        "up" => "A",
                        "down" => "B",
                        "right" => "C",
                        _ => "D",
                    };
                    let prefix = if p.app_cursor() { "\x1bO" } else { "\x1b[" };
                    p.send(&format!("{prefix}{suffix}"));
                    return;
                }
                _ => k.key_char.as_deref().unwrap_or(""),
            }
            .to_string()
        };
        if !v.is_empty() {
            p.send(&v)
        }
    }
}
fn small(s: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.))
        .text_color(rgb(ui().muted))
        .child(s.into())
}
fn headline(title: String, sub: String) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .mt(px(22.))
        .mb(px(8.))
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(ui().fg))
        .child(title)
        .child(small(sub).font_weight(FontWeight::NORMAL))
}
fn cells(values: &[String; 5], head: bool) -> Div {
    let mut row = div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(32.))
        .border_b_1()
        .border_color(rgb(ui().border));
    for (i, text) in values.iter().enumerate() {
        let color = if head {
            ui().muted
        } else {
            [ui().muted, ui().accent, ui().info, ui().fg, ui().fg][i]
        };
        row = row.child(
            div()
                .w(px([54., 72., 57., 72., 63.][i]))
                .when(i != 0, |d| d.text_right())
                .text_color(rgb(color))
                .child(text.clone()),
        )
    }
    row
}
fn process_panel(card: &fluxterm::ownership::Device) -> Div {
    let mut d = div().flex_none().px_2().py_1().bg(rgb(ui().bg));
    if card.owners.is_empty() {
        return d.child(small("未取得进程记录 · 空闲或权限不足"));
    }
    for group in &card.owners {
        d = d.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .mt_1()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(ui().accent))
                        .child(group.label.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(ui().info))
                        .child(group.usage.clone()),
                ),
        );
        for p in &group.processes {
            d = d.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(small(format!("PID {}", p.pid)).w(px(84.)).flex_none())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .child(p.name.clone()),
                    )
                    .child(small(fluxterm::ownership::size(p.mib)).flex_none()),
            );
        }
    }
    d
}
fn measure(label: &str, description: &str, metric: &str) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .h(px(34.))
        .border_b_1()
        .border_color(rgb(ui().border))
        .child(div().w(px(50.)).child(label.to_owned()))
        .child(small(description.to_owned()).flex_1().text_right())
        .child(
            div()
                .w(px(66.))
                .text_right()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(ui().accent))
                .child(metric.to_owned()),
        )
}
impl Desk {
    fn host_list(&self, height: f32, cx: &mut Context<Self>) -> Div {
        let mut section = div().mt_3();
        let Some(h) = self.hosts.as_ref() else {
            return section.child(small("正在读取 ~/.ssh/config…"));
        };
        let query = self
            .entry
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let mut list = div()
            .id("config-hosts")
            .max_h(px((height - 340.).clamp(42., 240.)))
            .overflow_y_scroll();
        let mut count = 0;
        for (i, alias) in h
            .names
            .iter()
            .enumerate()
            .filter(|(_, n)| n.to_ascii_lowercase().contains(&query))
            .take(101)
        {
            if count == 100 {
                list = list.child(small("输入更多字符缩小范围"));
                break;
            }
            count += 1;
            let name = alias.clone();
            list = list.child(
                div()
                    .id(("alias", i))
                    .cursor_pointer()
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .flex()
                    .justify_between()
                    .hover(|d| d.bg(rgb(ui().hover)))
                    .child(div().truncate().child(name.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(ui().accent))
                            .child("连接 ↗"),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.ime.clear();
                        s.entry = Some(name.clone());
                        s.submit_entry();
                        cx.notify()
                    })),
            );
        }
        section = section.child(small(format!("~/.ssh/config  ·  {} 台主机", h.names.len())));
        if !h.warning.is_empty() {
            section = section.child(small(h.warning.clone()))
        }
        if count == 0 && h.warning.is_empty() {
            section = section.child(small("没有匹配的 Host，可直接输入地址连接"))
        }
        section.child(list)
    }
    fn sidebar(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let host = self.panes[self.active].host.clone();
        let ended = self.panes[self.active].ended;
        let hops = self.stats.as_ref().map_or(&[][..], |a| a.hops.as_slice());
        let label = if ended {
            "会话结束"
        } else if self.paused || !self.visible {
            "已暂停"
        } else if self.stats.is_none() && host != "local" {
            if self.tab_data[self.active].ready || cfg!(windows) { "采集中" } else { "等待登录" }
        } else if self.stats.as_ref().is_some_and(|s| !s.error.is_empty()) {
            "重试中"
        } else {
            "10 s"
        };
        let mut side = div()
            .id("stats")
            .w(px(width))
            .flex_none()
            .overflow_y_scroll()
            .px(px(15.))
            .pb_4()
            .bg(rgb(ui().panel))
            .text_size(px(12.))
            .line_height(px(20.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(52.))
                    .flex_none()
                    .border_b_1()
                    .border_color(rgb(ui().border))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ui().accent))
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
            );
        if ended {
            return side.child("会话已结束 · 点击 ↻ 重连");
        }
        let Some(a) = &self.stats else {
            return side.child(
                small(if self.paused || !self.visible {
                    "监控已暂停"
                } else if host == "local" || self.tab_data[self.active].ready || cfg!(windows) {
                    "正在采集…"
                } else {
                    "请在终端完成登录和主机指纹确认。"
                })
                .mt_3(),
            );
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
                return side.child(small("将自动重试，也可点 ↻ 刷新"));
            }
            side = side.child(small("以下是上次成功的数据 · 暂停容器操作"));
        }
        for warning in &a.warnings {
            side = side.child(div().mt_2().text_color(rgb(ui().warning)).child(warning.clone()));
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
        side = side.child(headline(
            format!("{category} · {}", a.gpus.len()),
            a.power.clone(),
        ));
        if !a.gpus.is_empty() {
            let mut groups = Vec::new();
            for model in &a.models {
                if groups.contains(&model) {
                    continue;
                }
                groups.push(model);
                side = side.child(small(model.clone()).mt_1()).child(cells(
                    &[
                        "卡号",
                        if family(model) == "NPU" {
                            "AICore"
                        } else {
                            "利用率"
                        },
                        "显存",
                        "功耗",
                        "温度",
                    ]
                    .map(String::from),
                    true,
                ));
                for (i, (name, g)) in a.models.iter().zip(&a.gpus).enumerate() {
                    if name != model {
                        continue;
                    }
                    let card = &a.devices[i];
                    let key = card.key.clone();
                    let open = self.expanded_cards.contains(&key);
                    let mut line = g.clone();
                    line[0] = format!("{} {}", if open { "▾" } else { "▸" }, g[0]);
                    side = side.child(
                        cells(&line, false)
                            .id(("gpu", i))
                            .cursor_pointer()
                            .when(open, |d| d.bg(rgb(ui().active)))
                            .hover(|d| d.bg(rgb(ui().hover)))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if !s.expanded_cards.remove(&key) {
                                    s.expanded_cards.insert(key.clone());
                                }
                                cx.notify()
                            })),
                    );
                    if open {
                        side = side.child(process_panel(card))
                    }
                }
            }
            if !a.unmapped.is_empty() {
                side =
                    side.child(small(format!("卡号待核对 · {} 条记录", a.unmapped.len())).mt_2());
                for line in &a.unmapped {
                    side = side.child(small(line.clone()))
                }
            }
            side = side.child(small("点击卡号查看容器和进程").mt_1());
            side = side.child(
                div()
                    .flex()
                    .justify_between()
                    .mt_2()
                    .child(small("显存合计"))
                    .child(small(a.total.clone())),
            );
        } else {
            side = side.child(small("未读到加速卡指标 · 检查驱动及命令路径"))
        }
        side = side
            .child(headline("主机".into(), a.cores.clone()))
            .child(measure("CPU", &a.load, &a.cpu))
            .child(measure("内存", &a.capacity, &a.ram))
            .child(headline(
                format!("容器 · {}", a.containers.len()),
                a.engines.join(" / "),
            ));
        if !self.message.is_empty() {
            side = side.child(
                div()
                    .flex_none()
                    .text_color(rgb(ui().fg))
                    .bg(rgb(ui().raised))
                    .rounded_md()
                    .p_2()
                    .child(self.message.clone())
                    .when(!self.busy, |d| {
                        d.child(
                            div()
                                .id("clear-result")
                                .cursor_pointer()
                                .text_color(rgb(ui().accent))
                                .child("关闭")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.message.clear();
                                    cx.notify()
                                })),
                        )
                    }),
            );
        }
        if !hops.is_empty() && !a.containers.is_empty() {
            side = side.child(small("跟随 SSH · 只读监控"));
        }
        for c in &a.containers {
            side = side.child(self.container_row(c, cx))
        }
        if a.containers.is_empty() {
            side = side.child(small(if a.engines.is_empty() && a.warnings.iter().any(|w| w.starts_with("docker") || w.starts_with("podman")) {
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
        side
    }
}
impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vs = w.viewport_size();
        let width = f32::from(vs.width);
        let height = f32::from(vs.height);
        let visible = width > 780. && w.is_window_active();
        if visible != self.visible {
            self.visible = visible;
            self.refresh(self.active)
        }
        let side = if width > 780. && !self.hidden && !self.brief {
            348.
        } else {
            0.
        };
        let title = self.title(self.active);
        if self.last_title != title {
            w.set_window_title(&format!("{title} — FluxTerm"));
            self.last_title = title;
        }
        let mut indices = vec![self.active];
        if let Some(other) = self.peer {
            indices.push(other);
            indices.sort_by_key(|i| self.tab_data[*i].id)
        }
        let pw = (width - side) / indices.len() as f32;
        let mut bar = div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(46.))
            .flex_none()
            .bg(rgb(ui().bar))
            .child(div().text_color(rgb(ui().accent)).child("FLUX  /  TERM  "));
        let mut tabs = div()
            .id("tabs")
            .flex()
            .gap_2()
            .min_w_0()
            .flex_1()
            .overflow_x_scroll()
            .track_scroll(&self.tabs);
        for i in 0..self.panes.len() {
            tabs = tabs.child(self.tab_element(i, cx))
        }
        bar = bar.child(tabs);
        bar = bar.child(
            div()
                .id("new")
                .cursor_pointer()
                .child("＋ SSH")
                .on_click(cx.listener(|s, _, _, cx| s.open_ssh(cx))),
        );
        bar = bar
            .child(
                div()
                    .id("split")
                    .cursor_pointer()
                    .child(" ◫ 分屏 ")
                    .on_click(cx.listener(|s, _, _, cx| {
                        if s.peer.is_some() {
                            s.peer = None
                        } else {
                            let h = s.panes[s.active].host.clone();
                            s.add(&h, true)
                        }
                        cx.notify()
                    })),
            )
            .child(
                div()
                    .id("side")
                    .cursor_pointer()
                    .child(if self.hidden {
                        "显示监控"
                    } else if self.brief {
                        "展开监控"
                    } else {
                        "隐藏监控"
                    })
                    .on_click(cx.listener(|s, _, _, cx| {
                        if s.brief && !s.hidden {
                            s.set_brief(false, cx);
                            return;
                        }
                        s.hidden = !s.hidden;
                        s.refresh(s.active);
                        cx.notify()
                    })),
            );
        bar = bar.child(
            div()
                .id("theme")
                .cursor_pointer()
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                .rounded_md()
                .hover(|d| d.bg(rgb(ui().hover)))
                .child(div().size(px(10.)).rounded_full().bg(rgb(ui().accent)))
                .child("主题")
                .on_click(cx.listener(|s, _, _, cx| s.open_theme(cx))),
        );
        let palette = self.theme.palette();
        let cursor_fg = theme::contrast(palette[3]);
        let (size, cell, line_h) = self.metrics(false);
        let mut body = div().flex().flex_1().min_h_0();
        for (column, i) in indices.into_iter().enumerate() {
            let left = pw * column as f32 + 10.;
            let p = &mut self.panes[i];
            p.resize(
                ((pw - 26.) / cell) as usize,
                ((height - 110.) / line_h) as usize,
            );
            let mut panel = div()
                .w(px(pw))
                .text_size(px(size))
                .line_height(px(line_h))
                .flex_none()
                .overflow_hidden()
                .p(px(10.))
                .border_t_2()
                .border_color(rgb(if i == self.active {
                    ui().accent
                } else {
                    ui().border
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                        s.select(i);
                        s.panes[i].select_click(
                            (f32::from(e.position.x) - left) / cell,
                            (f32::from(e.position.y) - 58.) / line_h,
                            e.click_count as usize,
                            e.modifiers.alt
                                || (cfg!(target_os = "linux") && e.modifiers.control),
                        );
                        cx.notify()
                    }),
                )
                .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                    if e.pressed_button == Some(MouseButton::Left) && s.active == i {
                        s.panes[i].select_at(
                            (f32::from(e.position.x) - left) / cell,
                            (f32::from(e.position.y) - 58.) / line_h,
                            false,
                        );
                        cx.notify()
                    }
                }))
                .on_scroll_wheel(cx.listener(move |s, e: &ScrollWheelEvent, _, cx| {
                    let dy = f32::from(e.delta.pixel_delta(px(line_h)).y);
                    s.wheel += dy / line_h;
                    let lines = s.wheel.trunc() as i32;
                    if lines != 0 {
                        s.wheel -= lines as f32;
                        s.panes[i].scroll(lines);
                        cx.notify()
                    }
                }));
            let cache = &mut self.tab_data[i].rows;
            let reset = cache.len() != p.height();
            if reset {
                cache.resize_with(p.height(), || ("".into(), Vec::new()))
            }
            for (y, cells) in p.changed_rows(reset) {
                cache[y] = row(cells, &palette, cursor_fg)
            }
            for (text, runs) in cache.iter() {
                let line = div().h(px(line_h)).flex_none().whitespace_nowrap();
                panel = panel.child(if text.is_empty() {
                    line
                } else if runs.is_empty() {
                    line.child(text.clone())
                } else {
                    line.child(StyledText::new(text.clone()).with_runs(runs.clone()))
                })
            }
            if self.active == i {
                let (x, y) = p.cursor();
                self.anchor = (left + x as f32 * cell, 58. + y as f32 * line_h);
            }
            body = body.child(panel);
        }
        if side > 0. {
            body = body.child(self.sidebar(side, cx))
        }
        let panel = 480f32.min(width - 24.);
        let x = (width - panel) / 2.;
        let limit = ((panel - 74.) / 7.84) as usize;
        let addr = self.entry.as_ref().map(|s| {
            s.chars()
                .skip(s.chars().count().saturating_sub(limit))
                .collect::<String>()
        });
        if let Some(s) = &addr {
            self.anchor = (x + 29. + s.chars().count() as f32 * 7.84, 129.)
        }
        let (ime_size, _, ime_height) = self.metrics(true);
        let entity = cx.entity();
        let focus = self.focus.clone();
        let renaming = self.rename_target();
        let compact = self.brief && !self.hidden && width > 780. && self.entry.is_none()
            && self.error.is_empty() && !self.panes[self.active].ended;
        let status = if renaming.is_some() {
            "回车保存    Esc 取消    清空名称可恢复默认".into()
        } else if self.entry.is_some() {
            "回车连接    Esc 取消    登录密码请在终端提示后输入".into()
        } else if !self.error.is_empty() {
            self.error.clone()
        } else if self.panes[self.active].ended {
            if cfg!(target_os = "macos") {
                "Session closed   ⌘R reconnect".into()
            } else {
                "Session closed   Ctrl+Shift+R reconnect".into()
            }
        } else if compact {
            if self.paused || !self.visible {
                "监控已暂停".to_string()
            } else if let Some(a) = &self.stats {
                if a.error.is_empty() {
                    self.summary.clone()
                } else {
                    format!("监控重试中 · {}", a.error)
                }
            } else {
                "正在确认监控目标…".to_string()
            }
        } else {
            if cfg!(target_os = "macos") {
                "⌘N 本机   ⌘T SSH   ⌘D 分屏   ⌘S 合并   ⌘B 监控   ⌘P 暂停   ⌘W 关闭   ⌘V 粘贴"
                    .into()
            } else {
                "Ctrl+Shift  N 本机   T SSH   D 分屏   S 合并   B 监控   P 暂停   W 关闭   V 粘贴"
                    .into()
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(MONO)
            .text_size(px(13.))
            .line_height(px(19.))
            .bg(rgb(ui().bg))
            .text_color(rgb(ui().fg))
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(bar)
            .child(body)
            .child(
                div()
                    .flex_none()
                    .bg(rgb(ui().bar))
                    .px_3()
                    .py_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .when(compact, |bar| bar.child(
                        div().id("expand-brief").cursor_pointer().flex_none().pr_3()
                            .text_color(rgb(ui().accent)).child("监控 ↗")
                            .on_click(cx.listener(|s, _, _, cx| s.set_brief(false, cx))),
                    ))
                    .child(div().flex_1().min_w_0().truncate().child(status))
                    .child(small(format!("{} px", self.font_size))),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx)
                    },
                )
                .absolute()
                .inset_0(),
            )
            .when_some(self.menu, |root, m| {
                root.child(self.tab_menu(m, width, height, cx))
            })
            .when_some(addr, |root, s| {
                root.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(rgba(0x03071088))
                        .occlude()
                        .child(
                            div()
                                .absolute()
                                .left(px(x))
                                .top(px(66.))
                                .w(px(panel))
                                .p(px(18.))
                                .rounded_lg()
                                .bg(rgb(ui().popup))
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .text_color(rgb(ui().accent))
                                        .child(if renaming.is_some() {
                                            "重命名标签"
                                        } else {
                                            "新建 SSH 连接"
                                        })
                                        .child(
                                            div()
                                                .id("dismiss-ssh")
                                                .px_2()
                                                .cursor_pointer()
                                                .text_size(px(17.))
                                                .hover(|d| d.text_color(rgb(ui().fg)))
                                                .child("×")
                                                .on_click(
                                                    cx.listener(|s, _, _, cx| s.close_dialog(cx)),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .mt(px(14.))
                                        .p(px(10.))
                                        .bg(rgb(ui().bg))
                                        .rounded_md()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .when(self.replace_name && !s.is_empty(), |d| {
                                            d.bg(rgb(ui().active))
                                        })
                                        .child(if s.is_empty() && renaming.is_some() {
                                            "▎输入名称，留空恢复默认".to_string()
                                        } else if s.is_empty() {
                                            "▎搜索 SSH 别名或输入 user@host:端口".to_string()
                                        } else {
                                            format!("{s}▎")
                                        }),
                                )
                                .child(
                                    div()
                                        .mt_2()
                                        .text_size(px(12.))
                                        .text_color(rgb(if self.error.is_empty() {
                                            ui().muted
                                        } else {
                                            ui().danger
                                        }))
                                        .child(
                                            if self.error.is_empty()
                                                && let Some(i) = renaming
                                            {
                                                format!("当前标签　{}", self.title(i))
                                            } else if self.error.is_empty() {
                                                "例如  node-08  或  ssh -p 2222 dev@node-08"
                                                    .to_string()
                                            } else {
                                                self.error.clone()
                                            },
                                        ),
                                )
                                .when(renaming.is_none(), |d| d.child(self.host_list(height, cx)))
                                .child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap_3()
                                        .mt_4()
                                        .child(
                                            div()
                                                .id("ssh-cancel")
                                                .cursor_pointer()
                                                .px_3()
                                                .py_1()
                                                .child("取消")
                                                .on_click(
                                                    cx.listener(|s, _, _, cx| s.close_dialog(cx)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("ssh-open")
                                                .cursor_pointer()
                                                .px_3()
                                                .py_1()
                                                .rounded_md()
                                                .bg(rgb(ui().accent))
                                                .text_color(rgb(ui().on_accent))
                                                .child(if renaming.is_some() {
                                                    "保存"
                                                } else {
                                                    "连接"
                                                })
                                                .on_click(cx.listener(|s, _, _, cx| {
                                                    s.submit_entry();
                                                    cx.notify()
                                                })),
                                        ),
                                ),
                        ),
                )
            })
            .when_some(self.pending.as_ref(), |root, (c, action)| {
                root.child(self.confirm_box(c, *action, x, panel, cx))
            })
            .when(self.editor.is_some(), |root| {
                root.child(self.theme_panel(width, height, cx))
            })
            .when(!self.ime.text.is_empty(), |root| {
                root.child(
                    div()
                        .absolute()
                        .left(px(self.anchor.0.min((width - 180.).max(0.))))
                        .top(px(self.anchor.1))
                        .text_size(px(ime_size))
                        .line_height(px(ime_height))
                        .bg(rgb(ui().active))
                        .text_color(rgb(ui().accent))
                        .px_1()
                        .child(self.ime.text.clone()),
                )
            })
    }
}
fn main() {
    let host = std::env::args()
        .nth(1)
        .filter(|v| !v.starts_with("-psn_"))
        .unwrap_or("local".into());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("Tokio");
    let rt = runtime.handle().clone();
    let (wake, mut events) = tokio::sync::mpsc::channel(1);
    let pane = Session::open(&host, wake.clone()).expect("Unable to start terminal");
    Application::new().run(move |cx| {
        let bounds = Bounds::centered(None, size(px(1240.), px(780.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |w, cx| {
                cx.new(move |cx: &mut Context<Desk>| {
                    let focus = cx.focus_handle();
                    w.focus(&focus);
                    cx.observe_window_activation(w, |s, w, cx| {
                        if !w.is_window_active() {
                            s.menu = None
                        }
                        cx.notify()
                    })
                    .detach();
                    #[cfg(unix)]
                    cx.spawn(async move |weak, cx| {
                        loop {
                            Timer::after(Duration::from_secs(1)).await;
                            if weak
                                .update(cx, |s, cx| {
                                    let mut changed = false;
                                    for (p, t) in s.panes.iter().zip(&mut s.tab_data) {
                                        if p.ended {
                                            continue;
                                        }
                                        if let Some(link) = &p.link {
                                            let ready = link.socket().exists();
                                            if ready != t.ready {
                                                t.ready = ready;
                                                changed = true
                                            }
                                        }
                                    }
                                    if changed {
                                        cx.notify()
                                    }
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    })
                    .detach();
                    cx.spawn(async move |weak, cx| {
                        while events.recv().await.is_some() {
                            if weak
                                .update(cx, |s, cx| {
                                    let mut dirty = false;
                                    let mut reroute = false;
                                    for (i, p) in s.panes.iter_mut().enumerate() {
                                        if p.poll_visible(i == s.active || Some(i) == s.peer) {
                                            dirty = true
                                        }
                                        if p.take_route_change() {
                                            reroute |= i == s.active;
                                            dirty |= s.tab_data[i].followed.take().is_some();
                                        }
                                    }
                                    if reroute {
                                        s.reset_target();
                                        s.refresh(s.active);
                                        dirty = true;
                                    }
                                    if s.panes[s.active].ended {
                                        s.feed = None
                                    }
                                    if let Some(info) =
                                        s.feed.as_mut().and_then(|f| f.rx.try_recv().ok())
                                        && s.stats.as_ref() != Some(&info)
                                    {
                                        if info.error.is_empty() {
                                            s.tab_data[s.active].followed = info.hops.last().cloned();
                                            if s.brief {
                                                let label = info.hops.last().unwrap_or(&s.panes[s.active].host);
                                                let name = if info.node.is_empty() || &info.node == label {
                                                    label.clone()
                                                } else {
                                                    format!("{label} · {}", info.node)
                                                };
                                                s.summary = format!("{name}    {}", info.summary());
                                            }
                                        }
                                        if info.error.is_empty() && s.stats.as_ref().is_some_and(|a| a.hops != info.hops || a.node != info.node) {
                                            s.revision = s.revision.wrapping_add(1);
                                            s.message.clear();
                                            s.pending = None;
                                            s.manage = None;
                                            s.expanded_cards.clear();
                                        }
                                        if !info.error.is_empty() {
                                            s.pending = None;
                                            s.manage = None;
                                        }
                                        if !info.error.is_empty()
                                            && let Some(prev) = s.stats.as_mut().filter(|a| !a.node.is_empty())
                                        {
                                            prev.error = info.error;
                                        } else {
                                            s.stats = Some(info);
                                        }
                                        dirty = true
                                    }
                                    if dirty {
                                        cx.notify()
                                    }
                                })
                                .is_err()
                            {
                                break;
                            }
                            Timer::after(Duration::from_millis(16)).await;
                        }
                    })
                    .detach();
                    Desk {
                        theme: theme::Settings::load(),
                        editor: None,
                        panes: vec![pane],
                        tab_data: vec![tabs::Tab::new(0)],
                        next_id: 1,
                        rename: None,
                        replace_name: false,
                        menu: None,
                        last_title: String::new(),
                        ime: Default::default(),
                        font_size: 13,
                        anchor: (10., 58.),
                        wheel: 0.,
                        active: 0,
                        peer: None,
                        focus,
                        stats: None,
                        feed: None,
                        rt,
                        wake,
                        paused: false,
                        hidden: false,
                        brief: false,
                        summary: String::new(),
                        visible: false,
                        details: false,
                        expanded_cards: Default::default(),
                        manage: None,
                        pending: None,
                        busy: false,
                        revision: 0,
                        message: String::new(),
                        hosts: None,
                        scan: 0,
                        tabs: ScrollHandle::new(),
                        entry: None,
                        error: String::new(),
                    }
                })
            },
        )
        .unwrap();
        cx.activate(true);
    });
}
