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
    atomic::{AtomicBool, AtomicU8, Ordering},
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

// Keep display names separate from the argument passed to docker/podman.
// A pinned target never falls back to a replacement with the same name.
fn container_exec<'a>(name: &'a str, id: Option<&'a str>) -> Result<[&'a str; 4]> {
    if let Some(id) = id {
        ensure!(
            id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "缺少有效的完整容器 ID，请刷新后重试"
        );
    }
    Ok(["exec", "-it", id.unwrap_or(name), "sh"])
}

#[cfg(unix)]
fn pinned_link(source: Option<Link>) -> Result<Link> {
    use std::os::unix::fs::FileTypeExt;
    let link = source.ok_or_else(|| anyhow::anyhow!("缺少来源 SSH 连接，请先连接主机"))?;
    ensure!(
        link.socket().symlink_metadata().is_ok_and(|m| m.file_type().is_socket()),
        "来源 SSH 连接已断开，请先重连主机"
    );
    Ok(link)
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
    // One-based index of the search-owned selection. Zero means no match.
    find_index: usize,
    search: SearchPage,
    // Unlike the paint flag this bit survives poll() and changed_rows().
    search_dirty: Arc<AtomicBool>,
    pub link: Option<Link>,
    tracking: Option<String>,
    route_dirty: Arc<std::sync::atomic::AtomicBool>,
    master: Box<dyn MasterPty + Send>,

    tx: Sender<Vec<u8>>,
    dims: Size,
    pub host: String,
    pub target: Option<(String, String)>,
    /// Immutable container identity from the monitor, separate from the tab title.
    pub container_id: Option<String>,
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
        Self::connect_inner(host, target, None, wake, shared)
    }
    /// Open a container from a specific snapshot. On Unix the source control
    /// master is mandatory for SSH sessions, including splits and retries.
    pub fn connect_pinned(
        host: &str,
        target: (String, String),
        id: String,
        wake: Wake,
        source: Option<Link>,
    ) -> Result<Self> {
        Self::connect_inner(host, Some(target), Some(id), wake, source)
    }
    fn connect_inner(
        host: &str,
        target: Option<(String, String)>,
        id: Option<String>,
        wake: Wake,
        shared: Option<Link>,
    ) -> Result<Self> {
        let dest = Endpoint::parse(host)?;
        let exec = if let Some((engine, name)) = &target {
            ensure!(valid_container(engine, name), "Invalid container");
            Some((engine.as_str(), container_exec(name, id.as_deref())?))
        } else {
            None
        };
        // Match probe.sh and control.sh in GUI and non-login SSH sessions.
        // Keep this script static and single-quote free for the remote shell.
        #[cfg(unix)]
        const CONTAINER_SHELL: &str = r#"export PATH="${PATH:+$PATH:}/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:/snap/bin:/Applications/Docker.app/Contents/Resources/bin:/opt/podman/bin"
if [ -n "${HOME:-}" ]; then PATH="$PATH:$HOME/.local/bin:$HOME/bin:$HOME/.docker/bin:$HOME/.rd/bin:$HOME/.orbstack/bin"; fi
exec "$@""#;
        #[cfg(unix)]
        let link = if host == "local" {
            None
        } else if id.is_some() {
            Some(pinned_link(shared)?)
        } else {
            Some(match shared {
                Some(l) => l,
                None => Link::new()?,
            })
        };
        #[cfg(windows)]
        let link: Option<Link> = { let _ = shared; None };
        let scope = tracking::scope(host, target.is_some())?;
        let mut cmd = if let ("local", Some((engine, args))) = (host, exec) {
            #[cfg(unix)]
            let mut c = {
                let mut c = CommandBuilder::new("/bin/sh");
                c.args(["-c", CONTAINER_SHELL, "ft", engine]);
                c
            };
            #[cfg(windows)]
            let program = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]
                .iter()
                .map(|base| std::path::Path::new(base).join(engine))
                .find(|p| p.is_file())
                .unwrap_or_else(|| std::path::PathBuf::from(engine));
            #[cfg(windows)]
            let mut c = CommandBuilder::new(program);
            c.args(args);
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
                if id.is_some() {
                    // If the master closes after our check, fail in the PTY
                    // instead of opening a new connection to a different node.
                    c.args(["-o", "ControlMaster=no", "-o", "ProxyCommand=/usr/bin/false"]);
                } else {
                    c.args(["-o", "ControlMaster=auto", "-o", "ControlPersist=10s"]);
                }
                c.arg("-S");
                c.arg(l.socket());
            }
            if id.is_some() {
                c.args(["-o", "ClearAllForwardings=yes"]);
            }
            if scope.is_some() || id.is_some() {
                c.args(["-o", "RemoteCommand=none"]);
            }
            c.args(dest.args());
            if let Some(id) = &scope {
                let script = tracking::HOOK;
                c.arg(format!("sh -c '{script}' ft {id} '{script}'"));
            }
            if let Some((engine, args)) = exec {
                // OpenSSH joins these arguments. Only the validated engine,
                // target and fixed flags above may follow the quoted script.
                #[cfg(unix)]
                c.arg(format!("sh -c '{CONTAINER_SHELL}' ft"));
                c.arg(engine);
                c.args(args);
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
        pane.container_id = id;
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
        let search_dirty = Arc::new(AtomicBool::new(false));
        let invalidate = search_dirty.clone();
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
                {
                    // A reader must never see a new grid with stale hit coordinates.
                    let mut grid = terminal.lock();
                    parser.advance(&mut *grid, &buf[..n]);
                    invalidate.store(true, Ordering::Relaxed);
                }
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
            find_index: 0,
            search: SearchPage::default(),
            search_dirty,
            link,
            master: pair.master,
            tracking: None,
            route_dirty,

            tx,
            dims,
            host: host.into(),
            target,
            container_id: None,
            killer,
            ended: false,
        })
    }
    pub fn resize(&mut self, w: usize, h: usize) {
        let next = Size(w.clamp(4, 500), h.clamp(2, 200));
        if self.dims != next && self.master.resize(next.pty()).is_ok() {
            self.term.lock().resize(next);
            self.search = SearchPage::default();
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
        if !self.search.query.is_empty() {
            self.search = SearchPage::default();
        }
        self.find_index = 0;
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
    /// Return whether scrolling actually moved the viewport.
    pub fn scroll(&mut self, delta: i32) -> bool {
        if delta == 0 {
            return false;
        }
        let mut term = self.term.lock();
        let before = term.grid().display_offset();
        if (delta < 0 && before == 0) || (delta > 0 && before == term.grid().history_size()) {
            return false;
        }
        term.scroll_display(Scroll::Delta(delta));
        let moved = term.grid().display_offset() != before;
        self.force |= moved;
        moved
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
            self.find_index = 0;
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
        visible_selection_text(&self.term.lock())
    }
    pub fn has_selection(&self) -> bool {
        let term = self.term.lock();
        term.selection.as_ref().is_some_and(|s| s.to_range(&term).is_some())
    }
    /// A single logical line, clipped to the viewport. Never query a shell
    /// history file, observe keystrokes, or copy a concealed cell's contents.
    pub fn visible_line(&self, row: usize) -> Option<String> {
        let term = self.term.lock();
        visible_line_text(&term, row)
    }
    /// A new query (step 0) selects the newest result. Positive and negative
    /// steps cycle through the matches in buffer order, including scrollback.
    pub fn find_text(&mut self, query: &str, step: i32) -> (usize, usize) {
        if query.is_empty() || query.chars().any(char::is_control) {
            self.clear_find();
            return (0, 0);
        }
        let mut term = self.term.lock();
        // Both the writer and this consumer hold the same grid lock. Painting
        // or scrolling alone leaves the absolute coordinates unchanged.
        if self.search_dirty.load(Ordering::Relaxed) {
            self.search.query.clear();
            self.search_dirty.store(false, Ordering::Relaxed);
        }
        let (index, total) = self.search.locate(&mut term, query, self.find_index, step);
        self.find_index = index;
        self.force = true;
        (index, total)
    }
    pub fn clear_find(&mut self) {
        self.search = SearchPage::default();
        if self.find_index != 0 {
            self.term.lock().selection = None;
            self.find_index = 0;
            self.force = true;
        }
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
// Visits glyphs in logical text order. Soft wraps continue the same match.
// Hard breaks and hidden cells are barriers, never part of the query.
fn visit_cells(term: &Term<Replies>, first: i32, last: i32, mut emit: impl FnMut(char, Point)) {
    let grid = term.grid();
    let width = grid.columns();
    for y in first..=last {
        let line = Line(y);
        let row = &grid[line];
        let wrapped = row[Column(width - 1)].flags.contains(Flags::WRAPLINE);
        let mut end = width;
        if !wrapped {
            while end > 0 {
                let c = &row[Column(end - 1)];
                if c.c != ' ' || c.zerowidth().is_some() {
                    break;
                }
                end -= 1;
            }
        }
        for x in 0..end {
            let cell = &row[Column(x)];
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let point = Point::new(line, Column(x));
            if cell.flags.contains(Flags::HIDDEN) {
                emit('\0', point);
                if cell.flags.contains(Flags::WIDE_CHAR) {
                    emit('\0', point);
                }
                continue;
            }
            emit(if cell.c.is_control() { ' ' } else { cell.c }, point);
            if let Some(extra) = cell.zerowidth() {
                for &ch in extra {
                    if !ch.is_control() {
                        emit(ch, point);
                    }
                }
            }
        }
        if !wrapped {
            emit('\n', Point::new(line, Column(width - 1)));
        }
    }
}

fn visible_line_text(term: &Term<Replies>, row: usize) -> Option<String> {
    let grid = term.grid();
    if row >= grid.screen_lines() {
        return None;
    }
    let top = -(grid.display_offset() as i32);
    let bottom = top + grid.screen_lines() as i32 - 1;
    let wraps = |y| grid[Line(y)][Column(grid.columns() - 1)].flags.contains(Flags::WRAPLINE);
    let mut first = top + row as i32;
    let mut last = first;
    while first > top && wraps(first - 1) {
        first -= 1;
    }
    while last < bottom && wraps(last) {
        last += 1;
    }
    let mut text = String::new();
    visit_cells(term, first, last, |ch, _| match ch {
        '\n' => (),
        '\0' => text.push(' '),
        _ => text.push(ch),
    });
    text.truncate(text.trim_end().len());
    (!text.is_empty()).then_some(text)
}

// The library's built-in extraction copies cell contents even when the
// foreground is concealed with SGR 8. The search dialog also uses this text
// as its initial query, so never expose the concealed bytes to either UI.
fn visible_selection_text(term: &Term<Replies>) -> Option<String> {
    use alacritty_terminal::selection::SelectionType;
    let selection = term.selection.as_ref()?;
    let range = selection.to_range(term)?;
    let lines = range.start.line.0..=range.end.line.0;
    let grid = term.grid();
    if !lines.clone().any(|y| {
        let row = &grid[Line(y)];
        (0..grid.columns()).any(|x| row[Column(x)].flags.contains(Flags::HIDDEN))
    }) {
        return term.selection_to_string();
    }
    let mut text = String::new();
    for y in lines {
        visit_cells(term, y, y, |ch, point| {
            if ch != '\n' && range.contains(point) {
                text.push(if ch == '\0' { ' ' } else { ch });
            }
        });
        let wrapped = grid[Line(y)][Column(grid.columns() - 1)].flags.contains(Flags::WRAPLINE);
        if y < range.end.line.0 && (selection.ty == SelectionType::Block || !wrapped) {
            text.push('\n');
        }
    }
    if selection.ty == SelectionType::Lines {
        text.push('\n');
    }
    Some(text)
}

// Keep one bounded page of hits and the two wraparound endpoints. This
// covers a match on every row of the default scrollback without retaining
// terminal text or allocating one range for every hit in a dense log.
const SEARCH_PAGE: usize = 16_384;
type Hit = (Point, Point);

#[derive(Default)]
struct SearchPage {
    query: String,
    total: usize,
    first: Option<Hit>,
    last: Option<Hit>,
    offset: usize,
    hits: Vec<Hit>,
}

impl SearchPage {
    fn hit(&self, index: usize) -> Option<Hit> {
        if index == 1 {
            self.first
        } else if index == self.total {
            self.last
        } else {
            self.hits.get(index.checked_sub(self.offset + 1)?).copied()
        }
    }

    fn scan(&mut self, term: &Term<Replies>, query: &str, wanted: usize) {
        self.query.clear();
        self.query.push_str(query);
        self.total = 0;
        self.first = None;
        self.last = None;
        self.hits.clear();
        // Page around the requested match. For a new query retain the first
        // page as Enter follows the newest match with the oldest one.
        self.offset = wanted.saturating_sub(SEARCH_PAGE / 2);
        let pattern: Vec<_> = query.chars().map(|ch| ch.to_ascii_lowercase()).collect();
        if pattern.is_empty() {
            return;
        }
        // KMP uses a ring of coordinates proportional to the pattern length.
        let n = pattern.len();
        let mut prefix = vec![0usize; n];
        for i in 1..n {
            let mut j = prefix[i - 1];
            while j > 0 && pattern[i] != pattern[j] {
                j = prefix[j - 1];
            }
            if pattern[i] == pattern[j] {
                j += 1;
            }
            prefix[i] = j;
        }
        let mut points = vec![Point::new(Line(0), Column(0)); n];
        let mut slot = 0;
        let mut matched = 0;
        let top = term.grid().topmost_line().0;
        let height = term.grid().screen_lines() as i32;
        visit_cells(term, top, height - 1, |ch, point| {
            let ch = ch.to_ascii_lowercase();
            // Only a candidate match needs a slot in the coordinate ring.
            if matched == 0 && ch != pattern[0] {
                return;
            }
            points[slot] = point;
            slot += 1;
            if slot == n {
                slot = 0;
            }
            while matched != 0 && ch != pattern[matched] {
                matched = prefix[matched - 1];
            }
            if ch == pattern[matched] {
                matched += 1;
            }
            if matched == n {
                self.total += 1;
                let hit = (points[slot], point);
                self.last = Some(hit);
                if self.total == 1 {
                    self.first = Some(hit);
                }
                if self.total > self.offset && self.hits.len() < SEARCH_PAGE {
                    self.hits.push(hit);
                }
                matched = 0;
            }
        });
    }

    fn locate(
        &mut self,
        term: &mut Term<Replies>,
        query: &str,
        previous: usize,
        step: i32,
    ) -> (usize, usize) {
        use alacritty_terminal::{
            index::Side,
            selection::{Selection, SelectionType},
        };
        term.selection = None;
        let wanted = match step.signum() {
            1 if previous != 0 => previous + 1,
            -1 => previous.saturating_sub(1),
            _ => 0,
        };
        if self.query != query
            || (wanted > 0 && wanted <= self.total && self.hit(wanted).is_none())
        {
            self.scan(term, query, wanted);
        }
        let total = self.total;
        if total == 0 {
            return (0, 0);
        }
        let index = if wanted > total && step > 0 {
            1
        } else if wanted == 0 || wanted > total {
            total
        } else {
            wanted
        };
        let Some((start, end)) = self.hit(index) else {
            return (0, 0);
        };
        let top = term.grid().topmost_line().0;
        let height = term.grid().screen_lines() as i32;
        let current = -(term.grid().display_offset() as i32);
        if start.line.0 < current || end.line.0 >= current + height {
            let target = (start.line.0 - height / 3).max(end.line.0 - height + 1)
                .min(start.line.0).clamp(top, 0);
            term.scroll_display(Scroll::Delta(current - target));
        }
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        term.selection = Some(selection);
        (index, total)
    }
}

#[cfg(test)]
fn locate_text(term: &mut Term<Replies>, query: &str, previous: usize, step: i32) -> (usize, usize) {
    SearchPage::default().locate(term, query, previous, step)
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
    fn pinned_exec_uses_the_original_id_even_when_a_name_is_reused() {
        let id = "ab01".repeat(16);
        assert_eq!(
            container_exec("worker", Some(&id)).unwrap(),
            ["exec", "-it", id.as_str(), "sh"]
        );
        assert_eq!(container_exec("worker", None).unwrap()[2], "worker");
        for bad in [String::new(), "f".repeat(12), "0".repeat(65), "A".repeat(64),
                    "z".repeat(64), format!("{};", "f".repeat(63))] {
            assert!(container_exec("worker", Some(&bad)).is_err());
        }
    }
    #[cfg(unix)]
    #[test]
    fn pinned_remote_session_requires_its_own_control_socket() {
        let source = Link::new().unwrap();
        let connect = |link| Session::connect_pinned(
            "lab", ("docker".into(), "worker".into()), "a".repeat(64),
            tokio::sync::mpsc::channel(1).0, link,
        );
        assert!(connect(None).is_err());
        assert!(connect(Some(source.clone())).is_err());
        std::fs::write(source.socket(), b"not a socket").unwrap();
        assert!(connect(Some(source.clone())).is_err());
        std::fs::remove_file(source.socket()).unwrap();
        let _listener = std::os::unix::net::UnixListener::bind(source.socket()).unwrap();
        assert_eq!(pinned_link(Some(source.clone())).unwrap().socket(), source.socket());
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
    fn scroll_boundaries_skip_full_paint_and_preserve_pending_damage() {
        let (wake, _) = tokio::sync::mpsc::channel(1);
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.args(["-c", "read line"]);
        let mut p = Session::spawn("scroll", cmd, wake, None, None).unwrap();
        let mut parser: Processor = Processor::new();
        parser.advance(&mut *p.term.lock(), "line\r\n".repeat(100).as_bytes());
        p.changed_rows(true);
        assert!(!p.scroll(0));
        assert!(!p.scroll(-3));
        assert!(p.changed_rows(false).is_empty());
        assert!(p.scroll(500));
        assert!(!p.scroll(1));
        assert_eq!(p.changed_rows(false).len(), p.height());
        assert!(!p.scroll(1));
        assert!(p.changed_rows(false).is_empty());
        assert!(p.scroll(-500));
        assert_eq!(p.changed_rows(false).len(), p.height());
        assert!(!p.scroll(-1));
        assert!(p.changed_rows(false).is_empty());
        p.send("done\r");
    }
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

#[cfg(test)]
mod lookup_tests {
    use super::*;

    fn terminal(width: usize, height: usize, output: &str) -> Term<Replies> {
        let mut term = Term::new(Config::default(), &Size(width, height), Replies(mpsc::channel().0));
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, output.as_bytes());
        term
    }

    #[test]
    fn bounded_page_preserves_totals_and_both_wraparound_endpoints() {
        let n = 2 * SEARCH_PAGE + 127;
        let mut term = terminal(80, 4, &"a".repeat(n));
        let mut page = SearchPage::default();
        assert_eq!(page.locate(&mut term, "A", 0, 0), (n, n));
        assert_eq!(page.hits.len(), SEARCH_PAGE);
        assert_eq!(page.locate(&mut term, "A", n, 1), (1, n));
        assert_eq!(page.locate(&mut term, "A", 1, -1), (n, n));
        assert_eq!(page.locate(&mut term, "A", n, -1), (n - 1, n));
        assert!(page.offset > 0);
        assert_eq!(page.locate(&mut term, "A", n, 1), (1, n));
        assert_eq!(page.locate(&mut term, "A", 1, 1), (2, n));
        assert_eq!(page.offset, 0);
        assert_eq!(page.locate(&mut term, "aa", 0, 0), (n / 2, n / 2));
        assert_eq!(term.selection_to_string().as_deref(), Some("aa"));
        assert!(page.hits.len() <= SEARCH_PAGE);
    }

    #[test]
    #[cfg(unix)]
    fn pty_output_invalidates_cached_misses_even_after_paint() {
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.args(["-c", "read x; printf 'kernel kernel'"]);
        let mut pane =
            Session::spawn("test", cmd, tokio::sync::mpsc::channel(1).0, None, None).unwrap();
        assert_eq!(pane.find_text("kernel", 0), (0, 0));
        // Use the input channel directly. No call to send() clears the page.
        pane.tx.send(b"go\r".to_vec()).unwrap();
        for _ in 0..150 {
            thread::sleep(std::time::Duration::from_millis(20));
            pane.poll();
            if pane.ended {
                break;
            }
        }
        assert!(pane.ended);
        let _ = pane.changed_rows(false);
        assert_eq!(pane.find_text("kernel", 1), (2, 2));
        assert_eq!(pane.find_text("kernel", 1), (1, 2));
        assert_eq!(pane.selected().as_deref(), Some("kernel"));
        pane.clear_find();
        assert!(pane.search.hits.is_empty());
        assert!(pane.selected().is_none());
    }

    #[test]
    fn literal_utf8_search_and_wraparound() {
        let mut term = terminal(12, 3, "gpu:算子\r\nplain\r\nabc\r\nGPU:算子\r\ntail");
        assert_eq!(locate_text(&mut term, "GPU:算子", 0, 0), (2, 2));
        assert_eq!(term.selection_to_string().as_deref(), Some("GPU:算子"));
        assert_eq!(locate_text(&mut term, "gpu:算子", 2, 1), (1, 2));
        assert!(term.grid().display_offset() > 0);
        assert_eq!(term.selection_to_string().as_deref(), Some("gpu:算子"));
        assert_eq!(locate_text(&mut term, "gpu:算子", 1, -1), (2, 2));
        assert_eq!(locate_text(&mut term, "abcGPU", 0, 0), (0, 0));
        assert!(term.selection.is_none());
    }

    #[test]
    fn search_and_copy_soft_wraps_and_combining_marks() {
        let mut term = terminal(8, 4, "xxGeMM算子 a\u{301}\r\naaab");
        assert_eq!(visible_line_text(&term, 1).as_deref(), Some("xxGeMM算子 a\u{301}"));
        assert_eq!(visible_line_text(&term, 4), None);
        assert_eq!(locate_text(&mut term, "GEMM算子 a\u{301}", 0, 0), (1, 1));
        assert_eq!(term.selection_to_string().as_deref(), Some("GeMM算子 a\u{301}"));
        assert_eq!(locate_text(&mut term, "aab", 0, 0), (1, 1));
        assert_eq!(term.selection_to_string().as_deref(), Some("aab"));
    }

    #[test]
    fn hidden_cells_are_not_searchable_or_copied() {
        let mut term = terminal(32, 3, "echo \x1b[8msecret秘密\x1b[0m end");
        assert_eq!(locate_text(&mut term, "secret", 0, 0), (0, 0));
        assert_eq!(locate_text(&mut term, "秘密", 0, 0), (0, 0));
        let text = visible_line_text(&term, 0).unwrap();
        assert_eq!(text.split_whitespace().collect::<Vec<_>>(), ["echo", "end"]);
        assert!(!text.chars().any(char::is_control));
        assert_eq!(visible_line_text(&term, 2), None);
        use alacritty_terminal::{index::Side, selection::{Selection, SelectionType}};
        term.selection = Some(Selection::new(
            SelectionType::Lines, Point::new(Line(0), Column(0)), Side::Left,
        ));
        assert_eq!(visible_selection_text(&term).unwrap().trim_end(), text);
    }
}
