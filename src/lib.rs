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
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

pub fn valid_host(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-@:".contains(&c))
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
    term: Term<Replies>,
    parser: Processor,
    master: Box<dyn MasterPty + Send>,
    rx: Receiver<Vec<u8>>,
    tx: Sender<Vec<u8>>,
    dims: Size,
    pub host: String,
    pub target: Option<(String, String)>,
    wake: Wake,
    killer: Box<dyn portable_pty::ChildKiller + Send + Sync>,
    pub ended: bool,
}
impl Session {
    pub fn open(host: &str, wake: Wake) -> Result<Self> {
        Self::connect(host, None, wake)
    }
    pub fn connect(host: &str, target: Option<(String, String)>, wake: Wake) -> Result<Self> {
        ensure!(valid_host(host), "Invalid SSH destination");
        if let Some((engine, name)) = &target {
            ensure!(valid_container(engine, name), "Invalid container")
        }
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
        } else if host == "local" {
            let mut c = CommandBuilder::new(std::env::var("SHELL").unwrap_or("/bin/sh".into()));
            c.arg("-l");
            c
        } else {
            let mut c = CommandBuilder::new("ssh");
            c.args([
                "-tt",
                "-o",
                "ServerAliveInterval=15",
                "-o",
                "ConnectTimeout=10",
                host,
            ]);
            if let Some((engine, name)) = &target {
                c.args([engine.as_str(), "exec", "-it", name.as_str(), "sh"]);
            }
            c
        };
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        if let Some(home) = std::env::var_os("HOME") {
            cmd.cwd(home);
        }
        Self::spawn(host, cmd, wake, target)
    }
    fn spawn(
        host: &str,
        cmd: CommandBuilder,
        wake: Wake,
        target: Option<(String, String)>,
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
        let (out, rx) = mpsc::sync_channel(64);
        let signal = wake.clone();
        thread::spawn(move || {
            let mut buf = [0; 16384];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || out.send(buf[..n].to_vec()).is_err() {
                    break;
                }
                let _ = signal.try_send(());
            }
            drop(out);
            let _ = signal.try_send(());
        });
        let (tx, input) = mpsc::channel::<Vec<u8>>();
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
            term: Term::new(Config::default(), &dims, Replies(tx.clone())),
            parser: Processor::new(),
            master: pair.master,
            rx,
            tx,
            dims,
            host: host.into(),
            target,
            wake,
            killer,
            ended: false,
        })
    }
    pub fn resize(&mut self, w: usize, h: usize) {
        let next = Size(w.clamp(4, 500), h.clamp(2, 200));
        if self.dims != next && self.master.resize(next.pty()).is_ok() {
            self.term.resize(next);
            self.dims = next;
        }
    }
    pub fn poll(&mut self) -> bool {
        if self.ended {
            return false;
        }
        for i in 0..16 {
            match self.rx.try_recv() {
                Ok(b) => self.parser.advance(&mut self.term, &b),
                Err(mpsc::TryRecvError::Empty) => return i > 0,
                Err(_) => {
                    self.ended = true;
                    return true;
                }
            }
        }
        let _ = self.wake.try_send(());
        true
    }
    pub fn send(&mut self, s: &str) {
        self.term.selection = None;
        self.term.scroll_display(Scroll::Bottom);
        let _ = self.tx.send(s.as_bytes().to_vec());
    }
    pub fn paste(&mut self, s: &str) {
        let s = s.replace('\x1b', "");
        if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
            self.send(&format!("\x1b[200~{s}\x1b[201~"))
        } else {
            self.send(&s.replace('\n', "\r"))
        }
    }
    pub fn scroll(&mut self, delta: i32) {
        self.term.scroll_display(Scroll::Delta(delta))
    }
    pub fn app_cursor(&self) -> bool {
        self.term.mode().contains(TermMode::APP_CURSOR)
    }
    pub fn select_at(&mut self, x: f32, y: f32, begin: bool) {
        use alacritty_terminal::{
            index::{Column, Line, Point, Side},
            selection::{Selection, SelectionType},
        };
        let col = (x.max(0.) as usize).min(self.dims.0 - 1);
        let row = (y.max(0.) as usize).min(self.dims.1 - 1);
        let pt = Point::new(
            Line(row as i32 - self.term.grid().display_offset() as i32),
            Column(col),
        );
        let side = if x.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        if begin {
            self.term.selection = Some(Selection::new(SelectionType::Simple, pt, side))
        } else if let Some(s) = self.term.selection.as_mut() {
            s.update(pt, side)
        }
    }
    pub fn selected(&self) -> Option<String> {
        self.term.selection_to_string()
    }
    pub fn lines(&self) -> Vec<Vec<(char, Color, Color, bool, bool)>> {
        let content = self.term.renderable_content();
        let mut rows = vec![vec![]; self.dims.1];
        for p in content.display_iter {
            let y = (p.point.line.0 + content.display_offset as i32) as usize;
            if y < rows.len() && !p.flags.contains(Flags::WIDE_CHAR_SPACER) {
                let cursor =
                    content.cursor.point == p.point && content.mode.contains(TermMode::SHOW_CURSOR);
                let bg = if content.selection.is_some_and(|s| s.contains(p.point)) {
                    Color::Spec(alacritty_terminal::vte::ansi::Rgb {
                        r: 44,
                        g: 73,
                        b: 103,
                    })
                } else {
                    p.bg
                };
                rows[y].push((p.c, p.fg, bg, cursor, p.flags.contains(Flags::INVERSE)));
            }
        }
        rows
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
    fn destinations() {
        for h in ["", "-F", "x;id", "a b", "a\nb"] {
            assert!(!valid_host(h))
        }
        assert!(valid_host("dev@gpu-1"));
    }
    #[test]
    fn interactive() {
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.args([
            "-c",
            "read x; stty size; printf '\\033[32mresult=%s\\033[0m' \"$x\"",
        ]);
        let mut s = Session::spawn("test", cmd, tokio::sync::mpsc::channel(1).0, None).unwrap();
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
        let text: String = s.lines().iter().flatten().map(|c| c.0).collect();
        assert!(
            text.contains("20 80") && text.contains("result=42") && s.ended,
            "{text}"
        );
    }
}
