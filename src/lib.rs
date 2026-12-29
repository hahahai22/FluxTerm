mod accelerators;
pub mod config;
pub mod ownership;
pub mod ssh;
mod tracking;
#[cfg(windows)]
mod windows;
use alacritty_terminal::{
    index::{Column, Line, Point},
    sync::FairMutex,
    term::TermDamage,
};
use ssh::{Endpoint, Link};
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};
pub type Glyph = (char, Color, Color, bool, bool);
pub mod monitor;
use alacritty_terminal::{
    Term,
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    term::{Config, TermMode, cell::Flags},
    vte::ansi::{Color, Processor},
};
use anyhow::{Result, ensure};
use monitor::{Wake, valid_container};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    io::{Read, Write},
    sync::mpsc::{self, Sender},
    thread,
};

fn paste_text(s: &str, bracketed: bool) -> String {
    let s = s.replace('\x1b', "").replace("\r\n", "\n");
    if bracketed {
        format!("\x1b[200~{s}\x1b[201~")
    } else {
        s.replace('\n', "\r")
    }
}

pub fn valid_host(s: &str) -> bool {
    Endpoint::parse(s).is_ok()
}
#[derive(Clone, Copy, PartialEq)]
struct Size(usize, usize);
impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.1
    }
    fn screen_lines(&self) -> usize {
        self.1
    }
    fn columns(&self) -> usize {
        self.0
    }
}
impl Size {
    fn pty(self) -> PtySize {
        PtySize {
            rows: self.1 as _,
            cols: self.0 as _,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}
struct Replies(Sender<Vec<u8>>);
impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(s) = event {
            let _ = self.0.send(s.into_bytes());
        }
    }
}
pub struct Session {
    term: Arc<FairMutex<Term<Replies>>>,
    dirty: Arc<AtomicU8>,
    force: bool,
    repaint_pending: bool,
    pub link: Option<Link>,
    tracking: Option<String>,
    route_dirty: Arc<std::sync::atomic::AtomicBool>,
    master: Box<dyn MasterPty + Send>,

    tx: Sender<Vec<u8>>,
    dims: Size,
    pub host: String,
    pub target: Option<(String, String)>,
    killer: Box<dyn portable_pty::ChildKiller + Send + Sync>,
    pub ended: bool,
}
impl Session {
    pub fn open(host: &str, wake: Wake) -> Result<Self> {
        Self::connect(host, None, wake)
    }
    pub fn connect(host: &str, target: Option<(String, String)>, wake: Wake) -> Result<Self> {
        Self::connect_shared(host, target, wake, None)
    }
    pub fn connect_shared(
        host: &str,
        target: Option<(String, String)>,
        wake: Wake,
        shared: Option<Link>,
    ) -> Result<Self> {
        let dest = Endpoint::parse(host)?;
        let link = if host == "local" || cfg!(windows) {
            None
        } else {
            Some(match shared {
                Some(l) => l,
                None => Link::new()?,
            })
        };
        if let Some((engine, name)) = &target {
            ensure!(valid_container(engine, name), "Invalid container")
        }
        let scope = tracking::scope(host, target.is_some())?;
        let mut cmd = if host == "local" && target.is_some() {
            let (engine, name) = target.as_ref().unwrap();
            let program = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]
                .iter()
                .map(|base| std::path::Path::new(base).join(engine))
                .find(|p| p.is_file())
                .unwrap_or_else(|| std::path::PathBuf::from(engine));
            let mut c = CommandBuilder::new(program);
            c.args(["exec", "-it", name.as_str(), "sh"]);
            c
        } else if host == "local" && scope.is_some() {
            let mut c = CommandBuilder::new("/bin/sh");
            let script = tracking::HOOK;
            c.args(["-c", script, "ft", scope.as_deref().unwrap(), script]);
            c
        } else if host == "local" {
            #[cfg(windows)]
            let mut c = CommandBuilder::new(windows::shell());
            #[cfg(windows)]
            c.arg("-NoLogo");
            #[cfg(unix)]
            let mut c = CommandBuilder::new(std::env::var("SHELL").unwrap_or("/bin/sh".into()));
            #[cfg(unix)]
            c.arg("-l");
            c
        } else {
            let mut c = CommandBuilder::new("ssh");
            c.args([
                "-tt",
                "-o",
                "ServerAliveInterval=15",
                "-o",
                "ConnectTimeout=12",
            ]);
            if let Some(l) = &link {
                c.args(["-o", "ControlMaster=auto", "-o", "ControlPersist=10s", "-S"]);
                c.arg(l.socket());
            }
            if scope.is_some() {
                c.args(["-o", "RemoteCommand=none"]);
            }
            c.args(dest.args());
            if let Some(id) = &scope {
                let script = tracking::HOOK;
                c.arg(format!("sh -c '{script}' ft {id} '{script}'"));
            }
            if let Some((engine, name)) = &target {
                c.args([engine.as_str(), "exec", "-it", name.as_str(), "sh"]);
            }
            c
        };
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        if std::env::var_os("LANG").is_none() {
            cmd.env("LANG", "en_US.UTF-8");
        }
        if let Some(home) = std::env::home_dir() {
            cmd.cwd(home);
        }
        let mut pane = Self::spawn(host, cmd, wake, target, link)?;
        pane.tracking = scope;
        Ok(pane)
    }
    pub fn tracking(&self) -> Option<&str> {
        self.tracking.as_deref()
    }
    pub fn take_route_change(&self) -> bool {
        self.tracking.is_some() && self.route_dirty.load(Ordering::Acquire)
            && self.route_dirty.swap(false, Ordering::AcqRel)
    }
    fn spawn(
        host: &str,
        cmd: CommandBuilder,
        wake: Wake,
        target: Option<(String, String)>,
        link: Option<Link>,
    ) -> Result<Self> {
        let dims = Size(96, 30);
        let pair = native_pty_system().openpty(dims.pty())?;
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let mut child = pair.slave.spawn_command(cmd)?;
        let killer = child.clone_killer();
        drop(pair.slave);
        thread::spawn(move || {
            let _ = child.wait();
        });
        let (tx, input) = mpsc::channel::<Vec<u8>>();
        let term = Arc::new(FairMutex::new(Term::new(
            Config::default(),
            &dims,
            Replies(tx.clone()),
        )));
        let dirty = Arc::new(AtomicU8::new(0));
        let route_dirty = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let notify_route = route_dirty.clone();
        let (terminal, state) = (term.clone(), dirty.clone());
        thread::spawn(move || {
            let mut parser: Processor = Processor::new();
            let mut buf = [0; 8192];
            let mut marker = tracking::Marker::default();
            loop {
                let n = match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                if marker.update(&buf[..n]) {
                    notify_route.store(true, Ordering::Release);
                    let _ = wake.try_send(());
                }
                parser.advance(&mut *terminal.lock(), &buf[..n]);
                if state.swap(1, Ordering::AcqRel) == 0 {
                    let _ = wake.try_send(());
                }
            }
            state.store(2, Ordering::Release);
            let _ = wake.try_send(());
        });
        thread::spawn(move || {
            for bytes in input {
                if writer
                    .write_all(&bytes)
                    .and_then(|_| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            term,
            dirty,
            force: true,
            repaint_pending: false,
            link,
            master: pair.master,
            tracking: None,
            route_dirty,

            tx,
            dims,
            host: host.into(),
            target,
            killer,
            ended: false,
        })
    }
    pub fn resize(&mut self, w: usize, h: usize) {
        let next = Size(w.clamp(4, 500), h.clamp(2, 200));
        if self.dims != next && self.master.resize(next.pty()).is_ok() {
            self.term.lock().resize(next);
            self.force = true;
            self.dims = next;
        }
    }
    // Hidden PTYs still parse every byte. Keep their data bit set so later
    // writes coalesce until the next paint. EOF must always reach the tab.
    pub fn poll_visible(&mut self, visible: bool) -> bool {
        let state = self.dirty.load(Ordering::Acquire);
        if state == 2 || (visible && state != 0) {
            self.poll()
        } else {
            false
        }
    }
    pub fn poll(&mut self) -> bool {
        let changed = self.dirty.swap(0, Ordering::AcqRel);
        self.ended |= changed == 2;
        self.repaint_pending |= changed != 0;
        changed != 0
    }
    pub fn send(&mut self, s: &str) {
        {
            let mut term = self.term.lock();
            if term.selection.take().is_some() || term.grid().display_offset() != 0 {
                self.force = true;
                term.scroll_display(Scroll::Bottom);
            }
        }
        let _ = self.tx.send(s.as_bytes().to_vec());
    }
    pub fn paste(&mut self, s: &str) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        self.send(&paste_text(s, bracketed));
    }
    pub fn scroll(&mut self, delta: i32) {
        self.force = true;
        self.term.lock().scroll_display(Scroll::Delta(delta))
    }
    pub fn app_cursor(&self) -> bool {
        self.term.lock().mode().contains(TermMode::APP_CURSOR)
    }
    pub fn select_at(&mut self, x: f32, y: f32, begin: bool) {
        self.select_click(x, y, usize::from(begin), false)
    }
    pub fn select_click(&mut self, x: f32, y: f32, clicks: usize, block: bool) {
        use alacritty_terminal::{
            index::{Column, Line, Point, Side},
            selection::{Selection, SelectionType},
        };
        self.force = true;
        let mut term = self.term.lock();
        let col = (x.max(0.) as usize).min(self.dims.0 - 1);
        let row = (y.max(0.) as usize).min(self.dims.1 - 1);
        let pt = Point::new(
            Line(row as i32 - term.grid().display_offset() as i32),
            Column(col),
        );
        let side = if x.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        if clicks != 0 {
            let kind = match clicks {
                _ if block => SelectionType::Block,
                1 => SelectionType::Simple,
                2 => SelectionType::Semantic,
                _ => SelectionType::Lines,
            };
            term.selection = Some(Selection::new(kind, pt, side))
        } else if let Some(s) = term.selection.as_mut() {
            s.update(pt, side)
        }
    }
    pub fn selected(&self) -> Option<String> {
        self.term.lock().selection_to_string()
    }
    pub fn cursor(&self) -> (usize, usize) {
        let t = self.term.lock();
        let pt = t.grid().cursor.point;
        (
            pt.column.0,
            (pt.line.0 as usize + t.grid().display_offset()).min(self.dims.1 - 1),
        )
    }
    pub fn height(&self) -> usize {
        self.dims.1
    }
    pub fn changed_rows(&mut self, all: bool) -> Vec<(usize, Vec<Glyph>)> {
        // poll() may have consumed the atomic flag before GPUI paints. Keep
        // that pending bit until this frame, including after changing tabs.
        if !all && !self.force && !self.repaint_pending && self.dirty.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        self.repaint_pending = false;
        let mut term = self.term.lock();
        // A tab becoming visible may still have a pending data bit. Never
        // consume EOF here. Holding the grid lock prevents lost updates.
        let _ = self.dirty.compare_exchange(1, 0, Ordering::AcqRel, Ordering::Acquire);
        let indices: Vec<_> = if all || self.force {
            (0..self.dims.1).collect()
        } else {
            match term.damage() {
                TermDamage::Full => (0..self.dims.1).collect(),
                TermDamage::Partial(it) => {
                    it.map(|d| d.line).filter(|y| *y < self.dims.1).collect()
                }
            }
        };
        self.force = false;
        term.reset_damage();
        let content = term.renderable_content();
        let mut out = Vec::with_capacity(indices.len());
        for y in indices {
            let line = Line(y as i32 - content.display_offset as i32);
            let source = &term.grid()[line];
            let mut end = self.dims.0;
            // Skip padding before allocating glyphs. Selection, colored
            // spaces, wide cells and the cursor must remain visible.
            if content.selection.is_none() {
                let floor = if content.cursor.point.line == line {
                    content.cursor.point.column.0 + 1
                } else {
                    0
                };
                while end > floor {
                    let c = &source[Column(end - 1)];
                    if c.c != ' ' || !matches!(c.bg, Color::Named(alacritty_terminal::vte::ansi::NamedColor::Background))
                        || c.flags.intersects(Flags::INVERSE | Flags::WIDE_CHAR_SPACER | Flags::WIDE_CHAR)
                        || c.zerowidth().is_some()
                    {
                        break;
                    }
                    end -= 1;
                }
            }
            let mut row = Vec::with_capacity(end);
            for x in 0..end {
                let pt = Point::new(line, Column(x));
                let cell = &source[Column(x)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let cursor =
                    content.cursor.point == pt && content.mode.contains(TermMode::SHOW_CURSOR);
                let selected = content.selection.is_some_and(|s| s.contains(pt));
                let bg = if selected {
                    Color::Spec(alacritty_terminal::vte::ansi::Rgb {
                        r: 44,
                        g: 73,
                        b: 103,
                    })
                } else {
                    cell.bg
                };
                let fg = if selected {
                    Color::Spec(alacritty_terminal::vte::ansi::Rgb { r: 245, g: 249, b: 255 })
                } else {
                    cell.fg
                };
                let inverse = !selected && cell.flags.contains(Flags::INVERSE);
                if cell.flags.contains(Flags::HIDDEN) {
                    row.push((' ', fg, bg, cursor, inverse));
                    if cell.flags.contains(Flags::WIDE_CHAR) {
                        row.push((' ', fg, bg, false, inverse));
                    }
                    continue;
                }
                row.push((cell.c, fg, bg, cursor, inverse));
                if let Some(extra) = cell.zerowidth() {
                    for ch in extra {
                        row.push((*ch, fg, bg, false, inverse))
                    }
                }
            }
            while matches!(
                row.last(),
                Some((
                    ' ',
                    _,
                    Color::Named(alacritty_terminal::vte::ansi::NamedColor::Background),
                    false,
                    false
                ))
            ) {
                row.pop();
            }
            out.push((y, row))
        }
        out
    }
    pub fn lines(&mut self) -> Vec<Vec<Glyph>> {
        self.changed_rows(true)
            .into_iter()
            .map(|(_, line)| line)
            .collect()
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if !self.ended {
            let _ = self.killer.kill();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipboard_line_endings() {
        assert_eq!(paste_text("a\r\nb\n", false), "a\rb\r");
        assert_eq!(paste_text("中\r\n文", true), "\x1b[200~中\n文\x1b[201~");
    }
    #[test]
    fn destinations() {
        for h in ["", "-F", "x;id", "a b", "a\nb"] {
            assert!(!valid_host(h))
        }
        assert!(valid_host("dev@gpu-1"));
    }
    #[test]
    #[cfg(windows)]
    fn conpty() {
        let mut cmd = CommandBuilder::new("cmd.exe");
        cmd.args(["/D", "/C", "echo FLUX_PTY_OK"]);
        let mut pane =
            Session::spawn("test", cmd, tokio::sync::mpsc::channel(1).0, None, None).unwrap();
        for _ in 0..150 {
            thread::sleep(std::time::Duration::from_millis(40));
            pane.poll();
            if pane
                .lines()
                .iter()
                .flatten()
                .map(|v| v.0)
                .collect::<String>()
                .contains("FLUX_PTY_OK")
            {
                return;
            }
        }
        panic!("ConPTY returned no text");
    }
    #[test]
    #[cfg(unix)]
    fn interactive() {
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.args([
            "-c",
            "read x; stty size; printf '\\033[32mresult=%s\\033[0m' \"$x\"",
        ]);
        let mut s =
            Session::spawn("test", cmd, tokio::sync::mpsc::channel(1).0, None, None).unwrap();
        s.resize(80, 20);
        s.send("42\r");
        for _ in 0..100 {
            thread::sleep(std::time::Duration::from_millis(20));
            s.poll();
            if s.ended {
                break;
            }
        }
        let y = s
            .lines()
            .iter()
            .position(|line| {
                line.iter()
                    .map(|c| c.0)
                    .collect::<String>()
                    .contains("result=42")
            })
            .unwrap() as f32;
        s.select_at(0., y, true);
        s.select_at(8.8, y, false);
        assert_eq!(s.selected().as_deref(), Some("result=42"));
        s.select_click(3., y, 2, false);
        assert!(s.selected().unwrap().starts_with("result"));
        s.select_click(4., y, 3, false);
        assert_eq!(s.selected().unwrap().trim_end(), "result=42");
        s.select_click(0., y, 1, true);
        s.select_at(5.8, y, false);
        assert_eq!(s.selected().unwrap().trim_end(), "result");
        let text: String = s.lines().iter().flatten().map(|c| c.0).collect();
        assert!(
            text.contains("20 80") && text.contains("result=42") && s.ended,
            "{text}"
        );
    }
}

#[cfg(all(test, unix))]
mod performance {
    use super::*;
    #[test]
    fn hidden_output_coalesces_until_paint_without_losing_eof() {
        let (wake, _) = tokio::sync::mpsc::channel(1);
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.args(["-c", "read line"]);
        let mut p = Session::spawn("background", cmd, wake, None, None).unwrap();
        p.dirty.store(1, Ordering::Release);
        assert!(!p.poll_visible(false));
        assert_eq!(p.dirty.load(Ordering::Acquire), 1);
        p.changed_rows(false);
        assert_eq!(p.dirty.load(Ordering::Acquire), 0);
        assert!(p.changed_rows(false).is_empty());
        let mut parser: Processor = Processor::new();
        parser.advance(&mut *p.term.lock(), "日志\x1b[44m   \x1b[0m\x1b[?25l".as_bytes());
        p.dirty.store(1, Ordering::Release);
        let rows = p.changed_rows(false);
        assert_eq!(rows[0].1.iter().map(|c| c.0).collect::<String>(), "日志   ");
        p.select_click(0., 0., 1, false);
        p.select_at(12.8, 0., false);
        assert!(p.changed_rows(false)[0].1.len() >= 11);
        p.dirty.store(2, Ordering::Release);
        p.changed_rows(false);
        assert!(p.poll_visible(false) && p.ended);
        assert!(!p.poll_visible(false));
        p.send("done\r");
    }
    #[test]
    fn burst_and_incremental_damage() {
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.args([
            "-c",
            "awk 'BEGIN {for(i=0;i<20000;i++)print i,\"GPU logs\"}'; printf '中文完成'",
        ]);
        let (wake, _) = tokio::sync::mpsc::channel(1);
        let mut pane = Session::spawn("burst", cmd, wake, None, None).unwrap();
        let start = std::time::Instant::now();
        while !pane.ended && start.elapsed().as_secs() < 12 {
            pane.poll();
            thread::sleep(std::time::Duration::from_millis(5))
        }
        assert!(pane.ended);
        let text: String = pane.lines().iter().flatten().map(|c| c.0).collect();
        assert!(text.contains("中文完成"));
        let mut parser: Processor = Processor::new();
        parser.advance(&mut *pane.term.lock(), b"x");
        pane.dirty.store(1, Ordering::Release);
        assert!(pane.poll_visible(true));
        assert!(!pane.poll_visible(true));
        let n = pane.changed_rows(false).len();
        assert!(pane.changed_rows(false).is_empty());
        assert!((1..=2).contains(&n), "dirty rows: {n}");
        parser.advance(&mut *pane.term.lock(), "\r\n\x1b[8mconcealed秘密\x1b[0mvisible".as_bytes());
        let row: String = pane.lines().iter().flatten().map(|c| c.0).collect();
        assert!(row.contains("visible") && !row.contains("concealed") && !row.contains("秘密"));
        eprintln!(
            "20000 lines + UTF8: {:?}, extra character redraws {n} row(s)",
            start.elapsed()
        )
    }
}
