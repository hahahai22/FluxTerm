//! Cocoa owns composition. Only committed strings go to the terminal.
use super::Desk;
use gpui::{
    Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window, point, px, size,
};
use std::ops::Range;

#[derive(Default)]
pub(crate) struct Composition {
    pub text: String,
    selection: Range<usize>,
}
impl Composition {
    pub fn clear(&mut self) {
        self.text.clear();
        self.selection = 0..0
    }
    fn len(&self) -> usize {
        self.text.encode_utf16().count()
    }
    fn replace(&mut self, range: Option<Range<usize>>, new: &str, selection: Option<Range<usize>>) {
        let mut units: Vec<_> = self.text.encode_utf16().collect();
        let r = range
            .filter(|r| r.start <= r.end && r.end <= units.len())
            .unwrap_or(0..units.len());
        let base = r.start;
        units.splice(r, new.encode_utf16());
        self.text = String::from_utf16_lossy(&units);
        let n = units.len();
        self.selection = selection
            .map(|s| s.start.saturating_add(base).min(n)..s.end.saturating_add(base).min(n))
            .unwrap_or(n..n);
    }
}
impl EntityInputHandler for Desk {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        adj: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let v: Vec<_> = self.ime.text.encode_utf16().collect();
        let range = r.start.min(v.len())..r.end.min(v.len());
        let t = String::from_utf16_lossy(v.get(range.clone())?);
        *adj = Some(range);
        Some(t)
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.ime.selection.clone(),
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.ime.text.is_empty()).then(|| 0..self.ime.len())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.ime.clear();
        cx.notify()
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        sel: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor.is_some() || self.pending.is_some() || self.menu.is_some() {
            return;
        }
        self.ime.replace(r, text, sel);
        cx.notify()
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor.is_some() || self.pending.is_some() || self.menu.is_some() {
            return;
        }
        let had_mark = !self.ime.text.is_empty();
        self.ime.clear();
        if let Some(s) = self.entry.as_mut() {
            self.error.clear();
            if self.replace_name && !text.is_empty() {
                s.clear();
                self.replace_name = false;
            }
            s.push_str(text);
            self.edit_changed(cx);
            cx.notify()
        } else if !text.is_empty() {
            self.panes[self.active].send(text)
        }
        if had_mark {
            cx.notify()
        }
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        b: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (x, y) = self.anchor;
        let (_, cell, line_h) = self.metrics(true);
        Some(Bounds::new(
            point(
                b.left() + px(x + r.start.min(self.ime.len()) as f32 * cell),
                b.top() + px(y),
            ),
            size(px(2.), px(line_h)),
        ))
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.ime.selection.start)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf16_composition() {
        let mut a = Composition::default();
        a.replace(None, "zhong", Some(5..5));
        a.replace(None, "中文", Some(2..2));
        assert_eq!(a.text, "中文");
        a.replace(Some(1..2), "😀", None);
        assert_eq!(a.selection, 3..3);
        a.clear();
        assert_eq!(a.len(), 0);
    }
}
