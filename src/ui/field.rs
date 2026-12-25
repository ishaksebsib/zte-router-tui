use super::text::{grapheme_width, graphemes, width};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldId {
    Password,
    /// The USSD box: a code to dial, or the answer to an open menu.
    Ussd,
    Limit,
    Warn,
    WifiName,
    WifiPassword,
    Filter,
    Command,
    /// The word that confirms a dangerous change.
    Word,
}

/// A one-line text box. While one exists the app is in TYPE mode.
#[derive(Clone, Debug)]
pub struct Field {
    pub id: FieldId,
    value: String,
    /// Byte offset, always between two graphemes.
    cursor: usize,
    pub mask: bool,
    pub can_mask: bool,
    /// Longest value, in bytes, because that is what the router counts.
    max: usize,
    allow: fn(char) -> bool,
    refusal: &'static str,
}

/// The part of a field that fits on the screen.
pub struct View {
    pub text: String,
    pub cursor: i32,
    pub under_cursor: String,
}

impl Field {
    pub fn new(id: FieldId, value: &str, max: usize) -> Self {
        Self {
            id,
            value: value.to_owned(),
            cursor: value.len(),
            mask: false,
            can_mask: false,
            max,
            allow: |c| !c.is_control(),
            refusal: "That character is not allowed here",
        }
    }

    pub fn secret(mut self, masked: bool) -> Self {
        self.can_mask = true;
        self.mask = masked;
        self
    }

    pub fn only(mut self, allow: fn(char) -> bool, refusal: &'static str) -> Self {
        self.allow = allow;
        self.refusal = refusal;
        self
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn set(&mut self, value: &str) {
        self.value = value.to_owned();
        self.cursor = value.len();
    }

    /// Inserts typed or pasted text. On refusal it keeps what was fine and says what was not.
    pub fn insert(&mut self, text: &str) -> Result<(), String> {
        let mut result = Ok(());
        for c in text.chars() {
            if !(self.allow)(c) {
                result = Err(self.refusal.to_owned());
            } else if self.value.len() + c.len_utf8() > self.max {
                return Err(if self.value.is_ascii() && c.is_ascii() {
                    format!("That is the longest it can be: {} characters", self.max)
                } else {
                    "That is the longest it can be".to_owned()
                });
            } else {
                self.value.insert(self.cursor, c);
                self.cursor += c.len_utf8();
            }
        }
        result
    }

    fn before(&self) -> usize {
        graphemes(&self.value[..self.cursor])
            .last()
            .map_or(0, |g| self.cursor - g.len())
    }

    fn after(&self) -> usize {
        graphemes(&self.value[self.cursor..])
            .first()
            .map_or(self.value.len(), |g| self.cursor + g.len())
    }

    pub fn left(&mut self) {
        self.cursor = self.before();
    }

    pub fn right(&mut self) {
        self.cursor = self.after();
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.value.len();
    }

    pub fn backspace(&mut self) {
        let start = self.before();
        self.value.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    pub fn delete(&mut self) {
        let end = self.after();
        self.value.replace_range(self.cursor..end, "");
    }

    pub fn clear_before(&mut self) {
        self.value.replace_range(..self.cursor, "");
        self.cursor = 0;
    }

    pub fn delete_word(&mut self) {
        let head = self.value[..self.cursor].trim_end();
        let start = head
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace())
            .map_or(0, |(i, c)| i + c.len_utf8());
        self.value.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    /// Scrolls so that the cursor stays inside `w` cells.
    pub fn view(&self, w: i32) -> View {
        let shown = |text: &str| {
            if self.mask {
                "•".repeat(graphemes(text).len())
            } else {
                text.to_owned()
            }
        };
        let head = shown(&self.value[..self.cursor]);
        let tail = shown(&self.value[self.cursor..]);
        let w = w.max(1) as usize;
        let mut head_width = width(&head);
        let mut start = 0;
        for grapheme in graphemes(&head) {
            if head_width < w {
                break;
            }
            head_width -= grapheme_width(grapheme);
            start += grapheme.len();
        }
        let mut text = head[start..].to_owned();
        let mut used = head_width;
        for grapheme in graphemes(&tail) {
            used += grapheme_width(grapheme);
            if used > w {
                break;
            }
            text.push_str(grapheme);
        }
        View {
            text,
            cursor: head_width as i32,
            under_cursor: graphemes(&tail).first().unwrap_or(&" ").to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_moves_over_whole_characters() {
        let mut field = Field::new(FieldId::WifiName, "a家b", 32);
        field.left();
        field.backspace();
        assert_eq!(field.value(), "ab");
        field.insert("é").unwrap();
        assert_eq!(field.value(), "aéb");
        field.home();
        field.delete();
        assert_eq!(field.value(), "éb");
    }

    #[test]
    fn words_and_lines_can_be_deleted() {
        let mut field = Field::new(FieldId::WifiName, "my home net ", 32);
        field.delete_word();
        assert_eq!(field.value(), "my home ");
        field.clear_before();
        assert_eq!(field.value(), "");
    }

    #[test]
    fn length_and_characters_are_limited() {
        let mut field =
            Field::new(FieldId::Limit, "", 3).only(|c| c.is_ascii_digit(), "Numbers only");
        assert_eq!(field.insert("1a2"), Err("Numbers only".into()));
        assert_eq!(field.value(), "12");
        assert!(field.insert("34").is_err());
        assert_eq!(field.value(), "123");
    }

    #[test]
    fn the_cursor_stays_in_view() {
        let field = Field::new(FieldId::WifiName, "家庭网络家庭网络", 64);
        for w in 1..20 {
            let view = field.view(w);
            assert!(view.cursor < w, "{w}");
            assert!(width(&view.text) <= w as usize);
        }
        let hidden = Field::new(FieldId::Password, "secret", 64).secret(true);
        assert_eq!(hidden.view(20).text, "••••••");
    }
}
