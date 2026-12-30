#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(target_os = "macos")]
const MONO: &str = "Menlo";
#[cfg(windows)]
const MONO: &str = "Consolas";
#[cfg(target_os = "linux")]
const MONO: &str = "DejaVu Sans Mono";
mod containers;
mod inventory;
mod placements;
mod actions;
mod hosts;
mod strip;
mod sidebar;
use actions::Overlay;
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
    fn narrow_view_only_switches_on_boundary_and_keeps_preferences() {
        let mut layout = super::MonitorLayout::default();
        assert!(!layout.resize(900.));
        assert!(layout.resize(640.));
        assert!(layout.compact());
        assert!(!layout.resize(480.));
        layout.hidden = true;
        assert_eq!(layout.toggle_label(), "显示监控");
        assert!(layout.resize(912.));
        assert!(!layout.compact());
        assert!(layout.hidden);
        layout.hidden = false;
        layout.brief = true;
        assert!(!layout.resize(600.));
        assert!(!layout.resize(1024.));
        assert!(layout.compact());
        assert_eq!(layout.toggle_label(), "隐藏监控");
    }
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
// A narrow window temporarily uses the compact probe. Never overwrite the
// user's wide-window preference when resizing or hide/showing the inspector.
#[derive(Default, Clone, Copy)]
struct MonitorLayout {
    hidden: bool,
    brief: bool,
    narrow: bool,
}

impl MonitorLayout {
    fn compact(self) -> bool {
        self.brief || self.narrow
    }
    fn resize(&mut self, width: f32) -> bool {
        let before = self.compact();
        self.narrow = width <= 640.;
        before != self.compact()
    }
    fn toggle_label(self) -> &'static str {
        if self.hidden { "显示监控" } else { "隐藏监控" }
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
    active: usize,
    peer: Option<usize>,
    focus: FocusHandle,
    stats: Option<Snapshot>,
    feed: Option<Feed>,
    rt: tokio::runtime::Handle,
    wake: Wake,
    paused: bool,
    layout: MonitorLayout,
    summary: strip::Summary,
    visible: bool,
    details: bool,
    expanded_cards: sidebar::CardState,
    overlay: Overlay,
    choice: usize,
    matches: (usize, usize),
    sidebar_width: f32,
    resizing: bool,
    hover_line: Option<usize>,
    manage: Option<String>,
    pending: Option<(fluxterm::monitor::Container, fluxterm::monitor::Action)>,
    revision: u64,
    hosts: Option<fluxterm::config::Hosts>,
    host_matches: hosts::HostMatches,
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
        if self.overlay == Overlay::Find { self.close_dialog(cx); }
        self.ime.clear();
        self.error.clear();
        self.rename = None;
        self.menu = None;
        self.replace_name = false;
        self.overlay = Overlay::Plain;
        self.choice = 0;
        self.entry = Some(String::new());
        self.hosts = None;
        self.host_matches = Default::default();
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
                if s.scan == scan && s.entry.is_some() && s.rename.is_none()
                    && matches!(s.overlay, Overlay::Plain | Overlay::Quick)
                {
                    s.hosts = Some(hosts);
                    if s.overlay == Overlay::Plain { s.filter_hosts(); }
                    cx.notify()
                }
            });
        })
        .detach();
        cx.notify()
    }
    fn close_dialog(&mut self, cx: &mut Context<Self>) {
        if self.overlay == Overlay::Find { self.panes[self.active].clear_find(); }
        self.overlay = Overlay::Plain;
        self.choice = 0;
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
        if self.overlay == Overlay::Find { self.close_dialog(cx); }
        self.hover_line = None;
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
            self.reset_target();
            self.refresh(next);
        }
        self.tabs.scroll_to_item(next);
        cx.notify()
    }
    fn retry(&mut self) {
        let i = self.active;
        if self.panes[i].ended {
            match self.repeat_session(i) {
                Ok(p) => {
                    self.panes[i] = p;
                    self.tab_data[i].control.reset();
                    self.tab_data[i].rows.clear();
                    self.tab_data[i].ready = false;
                    self.tab_data[i].wheel = 0.;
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
            if self.overlay == Overlay::Find { self.panes[self.active].clear_find(); }
            self.overlay = Overlay::Plain;
            self.hover_line = None;
            self.expanded_cards.clear();
            self.manage = None;
            self.pending = None;
            self.ime.clear();
            self.entry = None;
            self.error.clear();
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
        self.clear_sample();
    }
    fn set_brief(&mut self, brief: bool, cx: &mut Context<Self>) {
        if brief { self.tab_data[self.active].boxes = false; }
        self.layout.brief = brief;
        self.layout.hidden = false;
        self.clear_sample();
        self.refresh(self.active);
        cx.notify()
    }
    fn clear_sample(&mut self) {
        // Only the sample shape changes. Keep the target revision and
        // results of container commands that are still running.
        self.end_inventory_edit();
        self.stats = None;
        self.pending = None;
        self.manage = None;
        self.expanded_cards.clear();
        self.details = false;
        self.summary = strip::Summary::default();
    }
    fn refresh(&mut self, i: usize) {
        self.feed = None;
        if self.visible && !self.paused && !self.layout.hidden && !self.panes[i].ended {
            let boxes = self.tab_data[i].boxes && !self.layout.brief;
            self.feed = Some(Feed::start_with_priority(
                self.panes[i].host.clone(),
                self.panes[i].link.clone(),
                self.panes[i].tracking().map(str::to_owned),
                self.layout.compact() && !boxes,
                self.wake.clone(),
                &self.rt,
                boxes && self.stats.as_ref().is_none_or(|a| a.containers.is_empty() || !a.error.is_empty()),
            ));
        }
    }
    fn add(&mut self, h: &str, split: bool) {
        let shared = self
            .panes
            .iter()
            .find(|p| {
                !p.ended && p.host == h && p.link.as_ref().is_some_and(|l| l.socket().exists())
            })
            .and_then(|p| p.link.clone());
        let opened = Session::connect_shared(h, None, self.wake.clone(), shared);
        self.accept_session(opened, split);
    }

    fn repeat_session(&self, index: usize) -> anyhow::Result<Session> {
        let p = &self.panes[index];
        if let Some(target) = p.target.clone() {
            let id = p.container_id.clone()
                .ok_or_else(|| anyhow::anyhow!("容器身份不可用，请从主机重新进入"))?;
            Session::connect_pinned(&p.host, target, id, self.wake.clone(), p.link.clone())
        } else {
            let link = p.link.clone().filter(|l| !p.ended && l.socket().exists());
            Session::connect_shared(&p.host, None, self.wake.clone(), link)
        }
    }

    fn duplicate_session(&mut self, index: usize, split: bool) {
        let opened = self.repeat_session(index);
        self.accept_session(opened, split);
    }

    fn enter_container(&mut self, target: (String, String), id: String) {
        let source = &self.panes[self.active];
        let opened = Session::connect_pinned(
            &source.host, target, id, self.wake.clone(), source.link.clone(),
        );
        self.accept_session(opened, false);
    }

    fn accept_session(&mut self, opened: anyhow::Result<Session>, split: bool) {
        match opened {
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
            let s = self.selected_host().map(str::to_owned).unwrap_or(s);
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
    fn scroll_pane(&mut self, i: usize, lines: i32, cx: &mut Context<Self>) {
        let moved = self.panes[i].scroll(lines);
        if lines != 0 && !moved {
            self.tab_data[i].wheel = 0.;
        }
        if self.hover_line.take().is_some() || moved {
            cx.notify();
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
            self.tab_menu_key(key, cx);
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
        if !shortcut && m.shift && self.entry.is_none() && matches!(key, "pageup" | "pagedown") {
            self.scroll_pane(self.active, if key == "pageup" { 16 } else { -16 }, cx);
            return;
        }
        if shortcut || m.shift || self.entry.is_some() {
            cx.notify()
        }
        if self.entry.is_some() && shortcut && key == "w" {
            self.close_dialog(cx);
            return;
        }
        if self.entry.is_some() && self.overlay == Overlay::Plain && self.rename.is_none()
            && matches!(key, "up" | "down" | "tab")
        {
            self.host_key(key);
            return;
        }
        if self.entry.is_some() && self.overlay == Overlay::Quick && matches!(key, "up"|"down"|"enter") {
            self.choose(key,cx); return;
        }
        if self.overlay == Overlay::Find && shortcut && key == "c" {
            if let Some(text) = self.panes[self.active].selected() {
                cx.write_to_clipboard(ClipboardItem::new_string(text))
            }
            return;
        }
        if self.overlay == Overlay::Find && matches!(key,"enter"|"up"|"down") {
            self.find_step(if key == "up" || m.shift { -1 } else { 1 }, cx); return;
        }
        if self.overlay == Overlay::Insert && key == "enter" {
            self.insert_preview(cx); return;
        }
        if self.overlay == Overlay::Boxes && matches!(key, "enter" | "escape") {
            if key == "escape" { self.filter_containers(String::new()); }
            self.close_dialog(cx);
            return;
        }
        if let Some(mut s) = self.entry.take() {
            self.error.clear();
            if shortcut && key == "a" {
                self.replace_name = true;
                self.entry = Some(s);
                return;
            }
            if self.replace_name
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
                self.edit_changed(cx);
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
            self.edit_changed(cx);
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
                "b" => self.toggle_side(cx),
                "g" => self.show_inventory(!self.browsing(), cx),
                "p" => {
                    self.paused = !self.paused;
                    self.refresh(i)
                }
                "t" => self.open_ssh(cx),
                "k" => self.open_quick(cx),
                "f" => self.open_find(cx),
                "d" => self.split_active(),
                "[" | "{" | "bracketleft" | "braceleft" => self.select((i+self.panes.len()-1)%self.panes.len()),
                "]" | "}" | "bracketright" | "braceright" => self.select((i+1)%self.panes.len()),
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
impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vs = w.viewport_size();
        let width = f32::from(vs.width);
        let height = f32::from(vs.height);
        let visible = w.is_window_active();
        let shape_changed = self.layout.resize(width);
        if shape_changed {
            self.clear_sample();
            self.resizing = false;
        }
        if visible != self.visible || shape_changed {
            self.visible = visible;
            self.refresh(self.active)
        }
        let side = if !self.layout.hidden && !self.layout.compact() {
            self.sidebar_width.min((width*0.51).clamp(320.,500.))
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
        let mut bar = div().flex().items_center().gap_1().px_3().h(px(52.))
            .flex_none().bg(rgb(ui().bar)).border_b_1().border_color(rgb(ui().border));
        if width >= 890. {
            let mut mark = div().flex().flex_col().gap(px(3.)).w(px(22.));
            for w in [21., 15., 8.] {
                mark = mark.child(div().w(px(w)).h(px(4.)).rounded_sm().bg(rgb(ui().accent)));
            }
            bar = bar.child(div().flex().flex_none().items_center().gap_2().w(px(110.))
                .child(mark).child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("FluxTerm")));
        }
        let mut tabs = div().id("tabs").flex().items_center().gap_1().min_w_0()
            .flex_1().overflow_x_scroll().track_scroll(&self.tabs);
        for i in 0..self.panes.len() { tabs = tabs.child(self.tab_element(i, cx)); }
        let button = |id: &'static str| div().id(id).flex_none().h(px(31.)).px_2().rounded_md()
            .flex().items_center().gap_1().text_size(px(12.)).cursor_pointer()
            .text_color(rgb(ui().muted)).hover(|d| d.text_color(rgb(ui().fg)).bg(rgb(ui().hover)));
        let quick = if cfg!(target_os="macos") { "⌘ K" } else { "Ctrl ⇧ K" };
        bar = bar.child(tabs)
            .child(button("new").text_color(rgb(ui().accent)).child(if width > 760. {"＋ SSH"}else{"＋"})
                .on_click(cx.listener(|s,_,_,cx| s.open_ssh(cx))))
            .child(button("quick").border_1().border_color(rgb(ui().border))
                .child("快速操作").when(width > 970., |d| d.child(small(quick).bg(rgb(ui().raised)).px_1().rounded_sm()))
                .on_click(cx.listener(|s,_,_,cx| s.open_quick(cx))))
            .child(button("split").child(div().w(px(16.)).h(px(13.)).border_1().rounded_sm()
                .border_color(rgb(ui().muted)).flex().justify_center().child(div().w(px(1.)).bg(rgb(ui().muted))))
                .when(width > 720., |d| d.child(if self.peer.is_some() {"合并"} else {"分屏"}))
                .on_click(cx.listener(|s,_,_,cx| {
                    if s.peer.is_some(){ s.peer = None; } else { s.split_active() }
                    cx.notify()
                })))
            .child(button("side").child(self.layout.toggle_label())
                .on_click(cx.listener(|s,_,_,cx| s.toggle_side(cx))))
            .child(button("theme").child(div().size(px(9.)).rounded_full().bg(rgb(ui().accent)))
                .child("外观").on_click(cx.listener(|s,_,_,cx| s.open_theme(cx))));
        let palette = self.theme.palette();
        let cursor_fg = theme::contrast(palette[3]);
        let (size, cell, line_h) = self.metrics(false);
        let mut body = div().flex().flex_1().min_h_0();
        let pad = if pw > 460. { 18. } else { 10. };
        let top = 52. + 2. + 14.;
        for (column, i) in indices.into_iter().enumerate() {
            let left = pw * column as f32 + pad;
            let p = &mut self.panes[i];
            p.resize(
                ((pw - (2. * pad + 5.)) / cell) as usize,
                ((height - 114.) / line_h) as usize,
            );
            let mut panel = div()
                .w(px(pw))
                .text_size(px(size))
                .line_height(px(line_h))
                .flex_none()
                .overflow_hidden()
                .px(px(pad)).py(px(14.))
                .when(column > 0, |d| d.border_l_1())
                .border_t_2()
                .border_color(rgb(if self.peer.is_some() && i == self.active {
                    ui().accent
                } else {
                    ui().border
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                        if matches!(s.overlay, Overlay::Find | Overlay::Boxes) { s.close_dialog(cx); }
                        s.hover_line = None;
                        s.select(i);
                        s.panes[i].select_click(
                            (f32::from(e.position.x) - left) / cell,
                            (f32::from(e.position.y) - top) / line_h,
                            e.click_count as usize,
                            e.modifiers.alt
                                || (cfg!(target_os = "linux") && e.modifiers.control),
                        );
                        cx.notify()
                    }),
                )
                .on_mouse_down(MouseButton::Right, cx.listener(move|s,e:&MouseDownEvent,_,cx|{
                    s.end_inventory_edit();
                    s.select(i);
                    s.hover_line = Some(((f32::from(e.position.y)-top)/line_h) as usize);
                    cx.notify()
                }))
                .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                    if s.resizing { return; }
                    if e.pressed_button.is_none() {
                        let y = ((f32::from(e.position.y)-top)/line_h) as usize;
                        let hover = (s.active == i && f32::from(e.position.x) > left + pw*0.65 &&
                            s.tab_data[i].rows.get(y).is_some_and(|(text,_)| !text.is_empty())).then_some(y);
                        if s.hover_line != hover { s.hover_line = hover; cx.notify(); }
                    }
                    if e.pressed_button == Some(MouseButton::Left) && s.active == i {
                        s.panes[i].select_at(
                            (f32::from(e.position.x) - left) / cell,
                            (f32::from(e.position.y) - top) / line_h,
                            false,
                        );
                        cx.notify()
                    }
                }))
                .on_scroll_wheel(cx.listener(move |s, e: &ScrollWheelEvent, _, cx| {
                    let dy = f32::from(e.delta.pixel_delta(px(line_h)).y);
                    let lines = s.tab_data[i].wheel_lines(dy / line_h);
                    s.scroll_pane(i, lines, cx);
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
                self.anchor = (left + x as f32 * cell, top + y as f32 * line_h);
            }
            body = body.child(panel);
        }
        if side > 0. {
            body = body.child(self.sidebar(side, cx))
        }
        let panel = 480f32.min(width - 24.);
        let x = (width - panel) / 2.;
        let limit = ((panel - 74.) / 7.84) as usize;
        if self.overlay == Overlay::Boxes {
            let w = if side > 0. { side } else { 320. };
            self.anchor = (width - w + 26. + (self.entry.as_ref().map_or(0, |q| q.chars().count()) as f32 * 7.6).min(w - 80.), 151.);
        }
        let addr = self.entry.as_ref().filter(|_| self.overlay != Overlay::Boxes).map(|s| {
            if self.overlay == Overlay::Insert { return self.insert_text(limit); }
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
        let find = self.overlay == Overlay::Find;
        let find_width = (width - side - 16.).clamp(215., 530.);
        if find {
            self.anchor = (60. + addr.as_ref().map_or(0., |s| s.chars().count() as f32 * 7.84).min(find_width-190.), height-67.);
        }
        let compact = self.layout.compact() && !self.layout.hidden && self.entry.is_none()
            && self.error.is_empty() && !self.panes[self.active].ended;
        let active = &self.panes[self.active];
        let status = if renaming.is_some() {
            "Enter 保存    Esc 取消    清空恢复默认".to_string()
        } else if self.entry.is_some() {
            match self.overlay {
                Overlay::Boxes => "容器搜索    Enter 保留筛选并返回终端    Esc 清空",
                Overlay::Quick => "快速操作    ↑ ↓ 选择    Enter 确认    Esc 取消",
                Overlay::Find => "查找    Enter 下一处    Shift Enter 上一处    Esc 退出",
                Overlay::Insert => "填入前请检查内容，按 Esc 取消",
                _ => "↑ ↓ 选择    Tab 补全    Enter 连接    Esc 取消",
            }.to_string()
        } else if !self.error.is_empty() { self.error.clone() }
        else if active.ended { "会话已结束    Enter 重新连接".into() }
        else if compact {
            if self.paused || !self.visible { "监控已暂停".to_string() }
            else if let Some(a) = &self.stats {
                if a.error.is_empty() { String::new() } else { format!("监控重试中 · {}", a.error) }
            } else { "正在确认监控目标…".to_string() }
        } else {
            let mut route = active.host.clone();
            if let Some(sample) = &self.stats {
                for hop in &sample.hops { route.push_str("  ›  "); route.push_str(hop); }
            } else if let Some(last) = &self.tab_data[self.active].followed {
                route.push_str("  ›  "); route.push_str(last);
            }
            if let Some((_, name)) = &active.target { route.push_str("  /  "); route.push_str(name); }
            if self.layout.hidden { route.push_str("    ·    监控已隐藏"); }
            else if self.paused || !self.visible { route.push_str("    ·    采集暂停"); }
            route
        };
        let mut footer = div().flex_none().h(px(32.)).border_t_1().border_color(rgb(ui().border))
            .bg(rgb(ui().bar)).px_3().flex().gap_3().items_center()
            .text_color(rgb(ui().muted)).text_size(px(12.));
        if compact && self.layout.narrow {
            footer = footer.child(div().id("narrow-boxes").flex_none().cursor_pointer()
                .text_color(rgb(ui().accent)).child(if self.browsing() { "关闭" } else { "容器" })
                .on_click(cx.listener(|s,_,_,cx| s.show_inventory(!s.browsing(), cx))));
        } else if compact {
            footer = footer.child(div().id("expand-brief").cursor_pointer().flex_none()
                .text_color(rgb(ui().accent)).child("监控 ↗")
                .on_click(cx.listener(|s,_,_,cx| s.set_brief(false, cx))));
        } else {
            footer = footer.child(div().size(px(7.)).rounded_full().flex_none().bg(rgb(
                if active.ended || !self.error.is_empty() {ui().danger}
                else {self.state(self.active).1})));
        }
        footer = if compact && status.is_empty() {
            footer.child(self.summary.render(width))
        } else {
            footer.child(div().flex_1().min_w_0().truncate().child(status))
        };
        if self.entry.is_none() && !compact {
            footer = footer.child(div().id("find").cursor_pointer().flex_none().child("查找")
                .hover(|d|d.text_color(rgb(ui().accent)))
                .on_click(cx.listener(|s,_,_,cx|s.open_find(cx))))
                .when(width > 740., |d|d.child(small("UTF-8")))
                .child(small(format!("{} px",self.font_size)));
            if !self.layout.narrow {
                footer = footer.child(div().id("brief").cursor_pointer().flex_none().text_color(rgb(ui().accent))
                    .child(if self.layout.hidden { "显示监控" } else { "精简模式" })
                    .on_click(cx.listener(|s,_,_,cx| if s.layout.hidden { s.toggle_side(cx) } else { s.set_brief(true,cx) })));
            }
        }
        let mut root = div().size_full().flex().flex_col().font_family(MONO)
            .text_size(px(13.)).line_height(px(19.)).bg(rgb(ui().bg)).text_color(rgb(ui().fg))
            .relative().track_focus(&self.focus).on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(move |s,e:&MouseMoveEvent,_,cx| {
                if s.resizing {
                    if e.pressed_button != Some(MouseButton::Left) { s.resizing = false; }
                    else {
                        let new = (width - f32::from(e.position.x)).round().clamp(320.,(width*0.51).clamp(320.,500.));
                        if new != s.sidebar_width { s.sidebar_width = new; cx.notify(); }
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|s,_,_,_| s.resizing = false))
            .child(bar).child(body).child(footer);
        if side > 0. {
            root = root.child(div().id("resize").absolute().left(px(width-side-3.)).w(px(6.))
                .top(px(52.)).bottom(px(32.)).cursor(CursorStyle::ResizeLeftRight)
                .hover(|d|d.bg(rgb(ui().active)))
                .on_mouse_down(MouseButton::Left,cx.listener(|s,e:&MouseDownEvent,_,cx| {
                    cx.stop_propagation();
                    if e.click_count == 2 { s.sidebar_width=350.; s.resizing=false; cx.notify(); }
                    else { s.resizing=true; }
                })));
        }
        if self.layout.narrow && self.browsing() {
            root = root.child(div().absolute().top(px(52.)).bottom(px(32.)).right(px(0.))
                .w(px(320.)).flex().occlude().child(self.sidebar(320., cx)));
        }
        if let Some(y) = self.hover_line && y < active.height() && self.entry.is_none()
            && !(self.layout.narrow && self.browsing())
            && self.menu.is_none() && self.pending.is_none() && self.editor.is_none() && !self.resizing
            && let Some((text,_)) = self.tab_data[self.active].rows.get(y)
            && !text.is_empty() && pw > 230. {
            let left = if self.peer.is_some_and(|i| self.tab_data[i].id < self.tab_data[self.active].id) { pw } else { 0. };
            root = root.child(div().absolute().top(px(top + y as f32 * line_h))
                .left(px(left + pw - 112.)).occlude().flex().items_center().h(px(line_h.max(19.)))
                .rounded_md().bg(rgb(ui().raised)).text_size(px(11.))
                .child(div().id("copy-line").px_2().cursor_pointer().child("复制")
                    .hover(|d|d.text_color(rgb(ui().accent)))
                    .on_click(cx.listener(move|s,_,_,cx|s.line_action(y,false,cx))))
                .child(div().id("paste-line").px_2().cursor_pointer().child("填入…")
                    .hover(|d|d.text_color(rgb(ui().accent)))
                    .on_click(cx.listener(move|s,_,_,cx|s.line_action(y,true,cx)))));
        }
        root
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
                if find { return root.child(self.find_bar(s, find_width, cx)); }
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
                                            match self.overlay {
                                                Overlay::Quick => "快速操作",
                                                Overlay::Insert => "填入当前终端",
                                                _ => "新建 SSH 连接",
                                            }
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
                                        .id("entry-text")
                                        .max_h(px((height - 266.).clamp(48.,220.)))
                                        .overflow_y_scroll()
                                        .when(self.overlay != Overlay::Insert, |d| d.whitespace_nowrap())
                                        .when(self.replace_name && !s.is_empty(), |d| {
                                            d.bg(rgb(ui().active))
                                        })
                                        .child(if s.is_empty() && renaming.is_some() {
                                            "▎输入名称，留空恢复默认".to_string()
                                        } else if s.is_empty() {
                                            match self.overlay {
                                                Overlay::Quick => "▎搜索标签、主机或操作",
                                                Overlay::Insert => "▎请检查要填入的单行文本",
                                                _ => "▎搜索 SSH 别名或输入 user@host:端口",
                                            }.to_string()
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
                                                match self.overlay {
                                                    Overlay::Quick => "当前会话  ·  ".to_owned() + &self.title(self.active),
                                                    Overlay::Insert => "请检查提示符。回车只填入单行文本，不自动执行".to_owned(),
                                                    _ => "例如  node-08  或  ssh -p 2222 dev@node-08".to_owned(),
                                                }
                                            } else {
                                                self.error.clone()
                                            },
                                        ),
                                )
                                .when(self.overlay == Overlay::Quick, |d| d.child(self.quick_list(height, cx)))
                                .when(self.overlay == Overlay::Plain && renaming.is_none(), |d| d.child(self.host_list(height,cx)))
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
                                                    match self.overlay { Overlay::Insert => "填入", Overlay::Quick => "确认", _ => "连接" }
                                                })
                                                .on_click(cx.listener(|s, _, _, cx| {
                                                    match s.overlay {
                                                        Overlay::Quick => s.choose("enter",cx),
                                                        Overlay::Insert => s.insert_preview(cx),
                                                        _ => s.submit_entry(),
                                                    }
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
                            s.resizing = false; s.menu = None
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
                                            s.tab_data[i].control.reset();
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
                                            s.tab_data[s.active].control.observe(&info.node, &info.hops);
                                            s.tab_data[s.active].followed = info.hops.last().cloned();
                                            if s.layout.compact() {
                                                let label = info.hops.last().unwrap_or(&s.panes[s.active].host);
                                                s.summary = strip::Summary::new(label, &info);
                                            }
                                        }
                                        if info.error.is_empty() && s.stats.as_ref().is_some_and(|a| a.hops != info.hops || a.node != info.node) {
                                            s.revision = s.revision.wrapping_add(1);
                                            s.pending = None;
                                            s.manage = None;
                                            s.end_inventory_edit();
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
                                            let pane = &s.panes[s.active];
                                            let pinned = pane.target.as_ref().zip(pane.container_id.as_deref())
                                                .map(|((engine, _), id)| (engine.as_str(), id));
                                            s.expanded_cards.sync(&info, pinned);
                                            if s.browsing() { s.expanded_cards.browser.rebuild(&info); }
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
                        active: 0,
                        peer: None,
                        focus,
                        stats: None,
                        feed: None,
                        rt,
                        wake,
                        paused: false,
                        layout: Default::default(),
                        summary: strip::Summary::default(),
                        visible: false,
                        details: false,
                        expanded_cards: Default::default(),
                        overlay: Overlay::Plain,
                        choice: 0,
                        matches: (0,0),
                        sidebar_width: 350.,
                        resizing: false,
                        hover_line: None,
                        manage: None,
                        pending: None,
                        revision: 0,
                        hosts: None,
                        host_matches: Default::default(),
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
