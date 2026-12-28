use alacritty_terminal::vte::ansi::Color;
use alacritty_terminal::vte::ansi::NamedColor;
use fluxterm::monitor::{Feed, Snapshot, Wake};
use fluxterm::{Session, valid_host};
use gpui::{prelude::*, *};
use std::time::Duration;
fn ink(color: Color) -> u32 {
    let i = match color {
        Color::Spec(c) => return (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32,
        Color::Named(n) => n as usize,
        Color::Indexed(i) => i as usize,
    };
    let colors = [
        0x545e70, 0xff7d88, 0x79dfb0, 0xf8cd79, 0x82adff, 0xd6a5ff, 0x70dbe4, 0xe1e7ef,
    ];
    match i {
        0..=15 => colors[i % 8],
        16..=231 => {
            let k = i - 16;
            let p = [0, 95, 135, 175, 215, 255];
            p[k / 36] * 65536 + p[k / 6 % 6] * 256 + p[k % 6]
        }
        232..=255 => (8 + 10 * (i as u32 - 232)) * 0x10101,
        _ => 0xd8dfeb,
    }
}
fn row(cells: Vec<(char, Color, Color, bool, bool)>) -> StyledText {
    let mut text = String::new();
    let mut runs: Vec<TextRun> = vec![];
    for (ch, c, bg, cursor, inverse) in cells {
        text.push(ch);
        let fg = ink(c);
        let back = if bg == Color::Named(NamedColor::Background) {
            0x0b1018
        } else {
            ink(bg)
        };
        let (fg, back) = if cursor {
            (0x10151d, 0x6be6c3)
        } else if inverse {
            (back, fg)
        } else {
            (fg, back)
        };
        let color = rgb(fg).into();
        let background_color = (back != 0x0b1018).then(|| rgb(back).into());
        if let Some(r) = runs
            .last_mut()
            .filter(|r| r.color == color && r.background_color == background_color)
        {
            r.len += ch.len_utf8()
        } else {
            runs.push(TextRun {
                len: ch.len_utf8(),
                font: font("Menlo"),
                color,
                background_color,
                underline: None,
                strikethrough: None,
            })
        }
    }
    StyledText::new(text).with_runs(runs)
}
struct Desk {
    panes: Vec<Session>,
    active: usize,
    peer: Option<usize>,
    focus: FocusHandle,
    stats: Option<Snapshot>,
    feed: Option<Feed>,
    rt: tokio::runtime::Handle,
    wake: Wake,
    paused: bool,
    hidden: bool,
    visible: bool,
    details: bool,
    entry: Option<String>,
    error: String,
}
impl Desk {
    fn select(&mut self, i: usize) {
        if self.panes[i].host != self.panes[self.active].host {
            self.stats = None;
            self.refresh(i)
        }
        if self.peer == Some(i) {
            self.peer = Some(self.active)
        }
        self.active = i;
    }
    fn refresh(&mut self, i: usize) {
        self.feed = None;
        if self.visible && !self.paused && !self.hidden {
            self.feed = Some(Feed::start(
                self.panes[i].host.clone(),
                self.wake.clone(),
                &self.rt,
            ));
        }
    }
    fn add(&mut self, h: &str, split: bool) {
        self.launch(h, None, split)
    }
    fn launch(&mut self, h: &str, target: Option<(String, String)>, split: bool) {
        match Session::connect(h, target, self.wake.clone()) {
            Ok(p) => {
                self.peer = split.then_some(self.active);
                self.panes.push(p);
                self.select(self.panes.len() - 1);

                self.error.clear();
                self.entry = None
            }
            Err(e) => self.error = e.to_string(),
        }
    }
    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let key = k.key.as_str();
        let m = k.modifiers;
        cx.notify();
        if let Some(mut s) = self.entry.take() {
            if m.platform && key == "v" {
                if let Some(v) = cx.read_from_clipboard().and_then(|x| x.text()) {
                    s.push_str(v.trim())
                }
                self.entry = Some(s);
                return;
            }
            match key {
                "escape" => {
                    self.error.clear();
                    return;
                }
                "enter" => {
                    if valid_host(&s) {
                        self.add(&s, false);
                        return;
                    }
                    self.error = "Invalid host".into()
                }
                "backspace" => {
                    s.pop();
                }
                _ => {
                    if let Some(c) = &k.key_char {
                        s.push_str(c)
                    }
                }
            }
            self.entry = Some(s);
            return;
        }
        let i = self.active;
        if m.platform {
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
                "t" => self.entry = Some(String::new()),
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
                "r" => {
                    if self.panes[i].ended {
                        let h = self.panes[i].host.clone();
                        match Session::connect(&h, self.panes[i].target.clone(), self.wake.clone())
                        {
                            Ok(p) => self.panes[i] = p,
                            Err(e) => self.error = e.to_string(),
                        }
                    }
                    self.refresh(i)
                }
                "w" if self.panes.len() > 1 => {
                    self.peer = None;
                    self.panes.remove(i);
                    self.active = i.min(self.panes.len() - 1);
                    self.stats = None;
                    self.refresh(self.active)
                }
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
        let p = &mut self.panes[i];
        if m.shift && matches!(key, "pageup" | "pagedown") {
            p.scroll(if key == "pageup" { 16 } else { -16 });
            return;
        }
        let v = if m.control && key.len() == 1 {
            ((key.as_bytes()[0] & 31) as char).to_string()
        } else {
            match key {
                "enter" => "\r",
                "space" => " ",
                "backspace" => "\x7f",
                "escape" => "\x1b",
                "tab" if m.shift => "\x1b[Z",
                "tab" => "\t",
                "delete" => "\x1b[3~",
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
fn headline(title: String, sub: String) -> Div {
    div()
        .flex()
        .justify_between()
        .mt_4()
        .mb_2()
        .text_color(rgb(0xe4ecf7))
        .child(title)
        .child(div().text_color(rgb(0x9bacbe)).child(sub))
}
fn cells(values: &[String; 5], head: bool) -> Div {
    let mut row = div().flex().py_1().border_b_1().border_color(rgb(0x24303e));
    for (i, text) in values.iter().enumerate() {
        let color = if head {
            0x92a5bb
        } else {
            [0x91a6bc, 0x68dfc1, 0xafcaff, 0xdeE7f4, 0xdeE7f4][i]
        };
        row = row.child(
            div()
                .w(px([42., 57., 57., 72., 58.][i]))
                .when(i != 0, |d| d.text_right())
                .text_color(rgb(color))
                .child(text.clone()),
        )
    }
    row
}
impl Desk {
    fn sidebar(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let host = self.panes[self.active].host.clone();
        let mut side =
            div()
                .id("stats")
                .w(px(width))
                .flex_none()
                .overflow_y_scroll()
                .p_4()
                .bg(rgb(0x111822))
                .text_size(px(12.))
                .line_height(px(20.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .border_b_1()
                        .border_color(rgb(0x283441))
                        .pb_2()
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(rgb(0x73dfc2))
                                .child(host.clone()),
                        )
                        .child(
                            div()
                                .id("pause")
                                .cursor_pointer()
                                .px_2()
                                .child(if self.paused { "恢复" } else { "暂停" })
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.paused = !s.paused;
                                    s.refresh(s.active);
                                    cx.notify()
                                })),
                        )
                        .child(div().id("retry").cursor_pointer().child("刷新").on_click(
                            cx.listener(|s, _, _, cx| {
                                s.paused = false;
                                s.refresh(s.active);
                                cx.notify()
                            }),
                        )),
                );
        if !self.visible || self.paused {
            side = side.child("采集已暂停")
        }
        let Some(a) = &self.stats else {
            return side.when(self.visible && !self.paused, |d| d.child("正在采集…"));
        };
        if !a.error.is_empty() {
            return side
                .child(a.error.clone())
                .child("请确认 SSH 免交互登录后重试");
        }
        side = side.child(headline(format!("GPU · {}", a.gpus.len()), a.total.clone()));
        if !a.gpus.is_empty() {
            side = side.child(cells(
                &["卡号", "利用率", "显存", "功耗", "温度"].map(String::from),
                true,
            ));
            for g in &a.gpus {
                side = side.child(cells(g, false))
            }
        } else {
            side = side.child("未读到 GPU 指标")
        }
        side = side
            .child(headline("主机".into(), String::new()))
            .child(format!("CPU  {}", a.cpu))
            .child(format!("内存  {}", a.ram))
            .child(headline(
                format!("运行中容器 · {}", a.containers.len()),
                String::new(),
            ));
        for (i, c) in a.containers.iter().enumerate() {
            let target = (c.engine.clone(), c.name.clone());
            let h = host.clone();
            side = side
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .mt_2()
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(c.name.clone()),
                        )
                        .child(
                            div()
                                .id(("enter", i))
                                .cursor_pointer()
                                .text_color(rgb(0x75dabe))
                                .child("进入 ↗")
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.launch(&h, Some(target.clone()), true);
                                    cx.notify()
                                })),
                        ),
                )
                .child(div().text_color(rgb(0x95a7bd)).child(c.usage.clone()));
        }
        side = side.child(
            div()
                .id("details")
                .mt_4()
                .cursor_pointer()
                .text_color(rgb(0x9aaec4))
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
        let side = if width > 780. && !self.hidden {
            318.
        } else {
            0.
        };
        let mut indices = vec![self.active];
        if let Some(other) = self.peer {
            indices.push(other);
            indices.sort()
        }
        let pw = (width - side) / indices.len() as f32;
        let mut bar = div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(46.))
            .flex_none()
            .bg(rgb(0x161d28))
            .child(div().text_color(rgb(0x65e5c2)).child("FLUX  /  TERM  "));
        for (i, p) in self.panes.iter().enumerate() {
            bar = bar.child(
                div()
                    .id(("tab", i))
                    .cursor_pointer()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if i == self.active { 0x274343 } else { 0x202936 }))
                    .child(format!(
                        "{}  {}{}",
                        i + 1,
                        p.target.as_ref().map(|t| t.1.as_str()).unwrap_or(&p.host),
                        if p.ended { " ×" } else { "" }
                    ))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.select(i);
                        cx.notify()
                    })),
            );
        }
        bar = bar.child(
            div()
                .id("new")
                .cursor_pointer()
                .child("＋ SSH")
                .on_click(cx.listener(|s, _, _, cx| {
                    s.entry = Some(String::new());
                    cx.notify()
                })),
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
                    } else {
                        "隐藏监控"
                    })
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.hidden = !s.hidden;
                        s.refresh(s.active);
                        cx.notify()
                    })),
            );
        let mut body = div().flex().flex_1().min_h_0();
        for (column, i) in indices.into_iter().enumerate() {
            let left = pw * column as f32 + 10.;
            let p = &mut self.panes[i];
            p.resize(
                ((pw - 26.) / 7.84) as usize,
                ((height - 110.) / 19.) as usize,
            );
            let mut panel = div()
                .w(px(pw))
                .flex_none()
                .overflow_hidden()
                .p(px(10.))
                .border_t_2()
                .border_color(rgb(if i == self.active { 0x61dbb6 } else { 0x293241 }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                        s.select(i);
                        s.panes[i].select_at(
                            (f32::from(e.position.x) - left) / 7.84,
                            (f32::from(e.position.y) - 58.) / 19.,
                            true,
                        );
                        cx.notify()
                    }),
                )
                .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                    if e.pressed_button == Some(MouseButton::Left) && s.active == i {
                        s.panes[i].select_at(
                            (f32::from(e.position.x) - left) / 7.84,
                            (f32::from(e.position.y) - 58.) / 19.,
                            false,
                        );
                        cx.notify()
                    }
                }))
                .on_scroll_wheel(cx.listener(move |s, e: &ScrollWheelEvent, _, cx| {
                    let dy = f32::from(e.delta.pixel_delta(px(19.)).y);
                    s.panes[i].scroll(dy.signum() as i32 * 3);
                    cx.notify()
                }));
            for line in p.lines() {
                panel = panel.child(div().h(px(19.)).whitespace_nowrap().child(row(line)))
            }
            body = body.child(panel);
        }
        if side > 0. {
            body = body.child(self.sidebar(side, cx))
        }
        let status = if let Some(s) = &self.entry {
            format!(
                "SSH  ›  {s}▎    Enter connect   Esc cancel    {}",
                self.error
            )
        } else if !self.error.is_empty() {
            self.error.clone()
        } else if self.panes[self.active].ended {
            "Session closed   ⌘R reconnect".into()
        } else {
            "⌘N 本机   ⌘T SSH   ⌘D 分屏   ⌘S 合并   ⌘B 监控   ⌘P 暂停   ⌘W 关闭   ⌘V 粘贴".into()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family("Menlo")
            .text_size(px(13.))
            .line_height(px(19.))
            .bg(rgb(0x0b1018))
            .text_color(rgb(0xc7d3df))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(bar)
            .child(body)
            .child(
                div()
                    .flex_none()
                    .bg(rgb(0x1a2734))
                    .px_3()
                    .py_2()
                    .child(status),
            )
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
                    cx.observe_window_activation(w, |_, _, cx| cx.notify())
                        .detach();
                    cx.spawn(async move |weak, cx| {
                        while events.recv().await.is_some() {
                            if weak
                                .update(cx, |s, cx| {
                                    let mut dirty = false;
                                    for p in &mut s.panes {
                                        dirty |= p.poll()
                                    }
                                    if let Some(info) =
                                        s.feed.as_mut().and_then(|f| f.rx.try_recv().ok())
                                        && s.stats.as_ref() != Some(&info)
                                    {
                                        s.stats = Some(info);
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
                            Timer::after(Duration::from_millis(12)).await;
                        }
                    })
                    .detach();
                    Desk {
                        panes: vec![pane],
                        active: 0,
                        peer: None,
                        focus,
                        stats: None,
                        feed: None,
                        rt,
                        wake,
                        paused: false,
                        hidden: false,
                        visible: false,
                        details: false,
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
