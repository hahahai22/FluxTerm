//! UI commands stay outside the PTY. No terminal input history is recorded here.
use super::*;

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum Overlay {
    #[default]
    Plain,
    Quick,
    Find,
    Insert,
    Boxes,
}
#[derive(Clone)]
enum Action {
    Local, Ssh, Connect(String), Tab(usize), Rename, Find, Split, Join, Peer,
    Boxes, Brief, Hide, Pause, Retry, Theme, Copy,
}
struct Choice(String, String, Action);

fn one_line(s: &str) -> String {
    // Never send a line separator or terminal escape from a screen row.
    s.chars().map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).collect::<String>().trim().to_owned()
}
fn next(i: usize, total: usize, reverse: bool) -> usize {
    if total == 0 { return 0; }
    (i.min(total - 1) + if reverse { total - 1 } else { 1 }) % total
}
impl Desk {
    pub(super) fn open_quick(&mut self, cx: &mut Context<Self>) {
        self.open_ssh(cx);
        self.overlay = Overlay::Quick;
        self.choice = 0;
    }
    pub(super) fn open_find(&mut self, cx: &mut Context<Self>) {
        let initial = self.panes[self.active].selected().unwrap_or_default();
        self.entry = Some(if initial.len() <= 160 && !initial.contains('\n') { initial } else { String::new() });
        self.overlay = Overlay::Find;
        self.replace_name = true;
        self.ime.clear();
        self.error.clear();
        self.find_step(0, cx);
    }
    pub(super) fn find_step(&mut self, step: i32, cx: &mut Context<Self>) {
        let query = self.entry.as_deref().unwrap_or("");
        self.matches = self.panes[self.active].find_text(query, step);
        cx.notify()
    }
    pub(super) fn edit_changed(&mut self, cx: &mut Context<Self>) {
        self.choice = 0;
        if self.overlay == Overlay::Find { self.find_step(0, cx); }
        if self.overlay == Overlay::Boxes {
            self.filter_containers(self.entry.clone().unwrap_or_default());
            cx.notify();
        }
        if self.overlay == Overlay::Plain && self.rename.is_none() { self.filter_hosts(); }
    }
    pub(super) fn line_action(&mut self, row: usize, insert: bool, cx: &mut Context<Self>) {
        let Some(line) = self.panes[self.active].visible_line(row) else { return };
        if line.trim().is_empty() { return; }
        if insert {
            self.overlay = Overlay::Insert;
            self.entry = Some(one_line(&line));
            self.replace_name = false;
            self.error.clear();
            self.ime.clear();
        } else {
            cx.write_to_clipboard(ClipboardItem::new_string(line));
        }
        self.hover_line = None;
        cx.notify()
    }
    pub(super) fn insert_text(&self, columns: usize) -> String {
        // Wrap by display width so the review includes the beginning of
        // long lines too. Only the original single line goes to the PTY.
        let mut preview = String::new();
        let mut width = 0;
        for ch in one_line(self.entry.as_deref().unwrap_or("")).chars() {
            let cells = if ch.is_ascii() { 1 } else { 2 };
            if width + cells > columns.max(2) {
                preview.push('\n');
                width = 0;
            }
            width += cells;
            preview.push(ch);
        }
        preview
    }
    pub(super) fn insert_preview(&mut self, cx: &mut Context<Self>) {
        let text = one_line(self.entry.as_deref().unwrap_or(""));
        self.close_dialog(cx);
        if !text.is_empty() && !self.panes[self.active].ended {
            self.panes[self.active].paste(&text);
        }
    }
    pub(super) fn split_active(&mut self) {
        self.duplicate_session(self.active, true);
    }
    pub(super) fn toggle_side(&mut self, cx: &mut Context<Self>) {
        self.layout.hidden = !self.layout.hidden;
        self.clear_sample();
        self.refresh(self.active);
        cx.notify();
    }
    fn choices(&self) -> Vec<Choice> {
        use self::Action::*;
        let q = self.entry.as_deref().unwrap_or("").trim().to_lowercase();
        let mut v = Vec::new();
        let mut push = |name: &str, hint: &str, action: Action| {
            if q.is_empty() || name.to_lowercase().contains(&q) || hint.to_lowercase().contains(&q) {
                v.push(Choice(name.into(), hint.into(), action))
            }
        };
        let mac = cfg!(target_os = "macos");
        let key = |letter: &str| format!("{}{}", if mac {"⌘"} else {"Ctrl Shift "},letter);
        push("新建 SSH 连接", &key("T"), Ssh);
        push("新建本地终端", &key("N"), Local);
        push("查找终端输出", &key("F"), Find);
        push("重命名标签", "标签", Rename);
        push("同目标分屏", &key("D"), Split);
        if self.peer.is_some() {
            push("切换分屏焦点", "分屏", Peer);
            push("合并分屏", &key("S"), Join);
        }
        if !self.layout.narrow {
            push(if self.layout.brief {"展开监控"} else {"精简监控"}, "布局", Brief);
        }
        push("查看当前主机容器", &key("G"), Boxes);
        push("主题与字号", &key("Y"), Theme);
        push(self.layout.toggle_label(), &key("B"), Hide);
        push(if self.paused {"继续采集"} else {"暂停采集"}, &key("P"), Pause);
        push("重连或刷新监控", &key("R"), Retry);
        if self.panes[self.active].has_selection() {
            push("复制选区", &key("C"), Copy);
        }
        for i in 0..self.panes.len() {
            push(&self.title(i), &format!("切换标签  {}", i+1), Tab(self.tab_data[i].id))
        }
        if let Some(hosts) = &self.hosts {
            for s in hosts.names.iter().filter(|s| q.is_empty() || s.to_lowercase().contains(&q) || "ssh".contains(&q)).take(100) {
                push(s, "SSH", Connect(s.clone()))
            }
        }
        v
    }
    fn perform(&mut self, action: Action, cx: &mut Context<Self>) {
        use self::Action::*;
        self.close_dialog(cx);
        match action {
            Ssh => self.open_ssh(cx),
            Local => self.add("local", false),
            Connect(name) => self.add(if name == "local" {"ssh local"} else {&name}, false),
            Tab(id) => if let Some(i) = self.tab_data.iter().position(|t| t.id == id) { self.select(i) },
            Rename => self.begin_rename(self.active, cx),
            Find => self.open_find(cx),
            Split => self.split_active(),
            Join => self.peer = None,
            Peer => if let Some(i) = self.peer { self.select(i) },
            Theme => self.open_theme(cx),
            Boxes => self.show_inventory(true, cx),
            Brief => self.set_brief(!self.layout.brief, cx),
            Hide => self.toggle_side(cx),
            Pause => { self.paused = !self.paused; self.refresh(self.active) }
            Retry => self.retry(),
            Copy => if let Some(text) = self.panes[self.active].selected() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
        cx.notify();
    }
    pub(super) fn choose(&mut self, key: &str, cx: &mut Context<Self>) {
        let rows = self.choices();
        if rows.is_empty() { return; }
        self.choice = self.choice.min(rows.len()-1);
        if key == "enter" {
            self.perform(rows[self.choice].2.clone(), cx);
        } else {
            self.choice = next(self.choice, rows.len(), key == "up");
            cx.notify()
        }
    }
    pub(super) fn quick_list(&self, height: f32, cx: &mut Context<Self>) -> Div {
        let rows = self.choices();
        if rows.is_empty() { return div().mt_3().child(small("无匹配操作或主机")); }
        let n = rows.len();
        let visible = ((height - 276.) / 36.).clamp(2., 10.) as usize;
        let selected = self.choice.min(n-1);
        let first = selected.saturating_sub(visible/2).min(n.saturating_sub(visible));
        let mut list = div().mt_2().on_scroll_wheel(cx.listener(|s, e: &ScrollWheelEvent, _, cx| {
            let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
            if dy != 0. { s.choose(if dy > 0. { "up" } else { "down" }, cx); }
        }));
        for (i, Choice(name, hint, action)) in rows.into_iter().enumerate().skip(first).take(visible) {
            list = list.child(div().id(("quick-item", i)).h(px(36.)).px_3().rounded_md()
                .flex().items_center().justify_between().cursor_pointer()
                .when(i == selected, |d| d.bg(rgb(ui().active)).text_color(rgb(ui().accent)))
                .hover(|d| d.bg(rgb(ui().hover)))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(small(hint).flex_none())
                .on_click(cx.listener(move |s,_,_,cx| s.perform(action.clone(),cx))));
        }
        list.child(small(format!("↑ ↓ 选择    Enter 确认    Esc 取消        {} / {n}",selected+1)).mt_3())
    }
    pub(super) fn find_bar(&self, text: String, width: f32, cx: &mut Context<Self>) -> Div {
        let (i,n) = self.matches;
        let mut bar = div().absolute().left(px(8.)).bottom(px(34.)).occlude()
            .w(px(width)).h(px(44.)).rounded_lg().bg(rgb(ui().popup))
            .border_1().border_color(rgb(ui().border)).flex().items_center().gap_2().px_3()
            .child(div().text_color(rgb(ui().accent)).child("查找"))
            .child(div().flex_1().min_w_0().truncate()
                .when(self.replace_name && !text.is_empty(),|d| d.bg(rgb(ui().active)))
                .child(format!("{text}▏")))
            .child(small(format!("{i}/{n}")));
        for (k, step) in [("↑",-1),("↓",1),("×",0)] {
            bar = bar.child(div().id(k).cursor_pointer().rounded_md().px_2().py_1()
                .hover(|d| d.bg(rgb(ui().hover))).child(k)
                .on_click(cx.listener(move |s,_,_,cx| {
                    if step == 0 { s.close_dialog(cx) } else { s.find_step(step,cx) }
                })));
        }
        bar
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn palette_wrap_and_single_line() {
        assert_eq!(super::next(0,0,true),0);
        assert_eq!(super::next(0,6,true),5);
        assert_eq!(super::next(5,6,false),0);
        assert_eq!(super::one_line("echo one\r\necho two\x1b"), "echo one  echo two");
    }
}
