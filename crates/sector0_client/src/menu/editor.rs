//! Character offsets, independent of UTF-8 byte lengths.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Editor {
    pub caret: Option<usize>,
    pub anchor: Option<usize>,
}

impl Editor {
    pub fn position(self, text: &str) -> usize {
        let n = text.chars().count();
        self.caret.unwrap_or(n).min(n)
    }
    pub fn go(&mut self, pos: usize, extending: bool) {
        if !extending {
            self.anchor = None;
        } else if self.anchor.is_none() {
            self.anchor = self.caret;
        }
        self.caret = Some(pos);
    }
    pub fn select_all(&mut self, text: &str) {
        self.anchor = Some(0);
        self.caret = Some(text.chars().count());
    }
    pub fn range(self, text: &str) -> std::ops::Range<usize> {
        let pos = self.position(text);
        let anchor = self.anchor.unwrap_or(pos).min(text.chars().count());
        pos.min(anchor)..pos.max(anchor)
    }
    pub fn scroll(self, text: &str) -> usize {
        self.position(text).saturating_sub(26)
    }
    fn bytes(self, text: &str) -> std::ops::Range<usize> {
        let r = self.range(text);
        let at = |n| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
        at(r.start)..at(r.end)
    }
    pub fn selected(self, text: &str) -> &str {
        text.get(self.bytes(text)).unwrap_or_default()
    }
    pub fn replace(&mut self, text: &mut String, insert: &str) {
        let range = self.range(text);
        let limit = 48usize.saturating_sub(text.chars().count() - range.len());
        let clean: String = insert
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .filter(|ch| !ch.is_control())
            .take(limit)
            .collect();
        if clean.is_empty() && !insert.is_empty() {
            return;
        }
        text.replace_range(self.bytes(text), &clean);
        self.go(range.start + clean.chars().count(), false);
    }
    pub fn remove(&mut self, text: &mut String, back: bool) {
        if self.range(text).is_empty() {
            let p = self.position(text);
            self.anchor = Some(if back { p.saturating_sub(1) } else { p + 1 });
        }
        self.replace(text, "");
    }
    pub fn step(&mut self, text: &str, left: bool, shift: bool) {
        let p = self.position(text);
        let r = self.range(text);
        let to = if !shift && !r.is_empty() {
            if left { r.start } else { r.end }
        } else if left {
            p.saturating_sub(1)
        } else {
            (p + 1).min(text.chars().count())
        };
        self.caret = Some(p);
        self.go(to, shift);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edit_address_in_middle_and_replace_selection() {
        let mut text = "203.0.113.5:25565".to_owned();
        let mut field = Editor::default();
        field.go(11, false);
        field.replace(&mut text, "1");
        assert_eq!(text, "203.0.113.51:25565");
        field.go(0, false);
        field.go(12, true);
        assert_eq!(field.selected(&text), "203.0.113.51");
        field.replace(&mut text, "localhost");
        assert_eq!(text, "localhost:25565");
        assert_eq!(field.position(&text), 9);
    }
    #[test]
    fn paste_is_single_line_and_utf8_safe() {
        let mut field = Editor::default();
        let mut text = "Борт".to_owned();
        field.go(2, false);
        field.remove(&mut text, true);
        assert_eq!(text, "Брт");
        field.replace(&mut text, "о\nне вставлять");
        assert_eq!(text, "Борт");
        field.remove(&mut text, false);
        assert_eq!(text, "Бот");
        field.select_all(&text);
        field.replace(&mut text, &"Я".repeat(90));
        assert_eq!(text.chars().count(), 48);
    }
    #[test]
    fn caret_visible_at_both_ends_of_long_address() {
        let text = "a".repeat(48);
        let mut field = Editor::default();
        assert_eq!(field.scroll(&text), 22);
        field.go(1, false);
        assert_eq!(field.scroll(&text), 0);
    }
}
