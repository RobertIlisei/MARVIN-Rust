//! The message `JSON.parse` of Node 22 gives for a damaged text: a graph cut
//! short shows it in `graph_summary`.

/// Nothing when the text is JSON.
pub fn error(text: &str) -> Option<String> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut scan = Scan { s: &units, at: 0 };
    scan.document().err()
}

struct Scan<'a> {
    s: &'a [u16],
    at: usize,
}

type Step = Result<(), String>;

const PROPERTY: &str = "Expected property name or '}'";
const QUOTED: &str = "Expected double-quoted property name";
const COLON: &str = "Expected ':' after property name";
const AFTER_VALUE: &str = "Expected ',' or '}' after property value";
const AFTER_ELEMENT: &str = "Expected ',' or ']' after array element";

enum Open {
    Object,
    Array,
}

impl Scan<'_> {
    fn peek(&mut self) -> Option<u16> {
        while matches!(self.s.get(self.at), Some(0x20 | 0x09 | 0x0a | 0x0d)) {
            self.at += 1;
        }
        self.s.get(self.at).copied()
    }

    fn here(&self) -> Option<u16> {
        self.s.get(self.at).copied()
    }

    fn after_json(&self) -> String {
        self.says("Unexpected non-whitespace character after JSON")
            .replacen(" after JSON in JSON at ", " after JSON at ", 1)
    }

    fn position(&self) -> String {
        let before = &self.s[..self.at];
        let line = 1 + before.iter().filter(|c| **c == 0x0a).count();
        let column = 1 + before.iter().rev().take_while(|c| **c != 0x0a).count();
        format!(
            "in JSON at position {} (line {line} column {column})",
            self.at
        )
    }

    fn says(&self, what: &str) -> String {
        format!("{what} {}", self.position())
    }

    fn unexpected(&self) -> String {
        let Some(c) = self.here() else {
            return "Unexpected end of JSON input".into();
        };
        match c {
            0x22 => return self.says("Unexpected string"),
            0x2d | 0x30..=0x39 => return self.says("Unexpected number"),
            _ => {}
        }
        let token = String::from_utf16_lossy(&self.s[self.at..=self.at]);
        let text = |from: usize, to: usize| String::from_utf16_lossy(&self.s[from..to]);
        let (length, pos) = (self.s.len(), self.at);
        let context = if length < 21 {
            format!("\"{}\"", text(0, length))
        } else if pos < 10 {
            format!("\"{}\"...", text(0, pos + 10))
        } else if pos >= length - 10 {
            format!("...\"{}\"", text(pos - 10, length))
        } else {
            format!("...\"{}\"...", text(pos - 10, pos + 10))
        };
        format!("Unexpected token '{token}', {context} is not valid JSON")
    }

    fn expect(&mut self, c: u8, message: &str) -> Step {
        if self.peek() == Some(u16::from(c)) {
            self.at += 1;
            Ok(())
        } else {
            Err(self.says(message))
        }
    }

    fn string(&mut self) -> Step {
        self.at += 1;
        loop {
            let Some(c) = self.here() else {
                return Err(self.says("Unterminated string"));
            };
            match c {
                0x22 => {
                    self.at += 1;
                    return Ok(());
                }
                0x5c => {
                    self.at += 1;
                    match self.here() {
                        Some(0x75) => {
                            self.at += 1;
                            for _ in 0..4 {
                                if !self
                                    .here()
                                    .and_then(|c| char::from_u32(u32::from(c)))
                                    .is_some_and(|c| c.is_ascii_hexdigit())
                                {
                                    return Err(self.says("Bad Unicode escape"));
                                }
                                self.at += 1;
                            }
                        }
                        Some(0x22 | 0x5c | 0x2f | 0x62 | 0x66 | 0x6e | 0x72 | 0x74) => {
                            self.at += 1;
                        }
                        Some(_) => return Err(self.says("Bad escaped character")),
                        None => return Err(self.says("Unterminated string")),
                    }
                }
                0..=0x1f => return Err(self.says("Bad control character in string literal")),
                _ => self.at += 1,
            }
        }
    }

    fn digits(&mut self) -> bool {
        let from = self.at;
        while matches!(self.here(), Some(0x30..=0x39)) {
            self.at += 1;
        }
        self.at > from
    }

    fn number(&mut self) -> Step {
        if self.here() == Some(0x2d) {
            self.at += 1;
            if !matches!(self.here(), Some(0x30..=0x39)) {
                return Err(self.says("No number after minus sign"));
            }
        }
        if self.here() == Some(0x30) {
            self.at += 1;
            if matches!(self.here(), Some(0x30..=0x39)) {
                return Err(self.unexpected());
            }
        } else {
            self.digits();
        }
        if self.here() == Some(0x2e) {
            self.at += 1;
            if !self.digits() {
                return Err(self.says("Unterminated fractional number"));
            }
        }
        if matches!(self.here(), Some(0x65 | 0x45)) {
            self.at += 1;
            if matches!(self.here(), Some(0x2b | 0x2d)) {
                self.at += 1;
            }
            if !self.digits() {
                return Err(self.says("Exponent part is missing a number"));
            }
        }
        Ok(())
    }

    fn literal(&mut self, word: &str) -> Step {
        for c in word.bytes() {
            if self.here() != Some(u16::from(c)) {
                return Err(self.unexpected());
            }
            self.at += 1;
        }
        Ok(())
    }

    fn key(&mut self, message: &str) -> Step {
        if self.peek() != Some(0x22) {
            return Err(self.says(message));
        }
        self.string()?;
        self.expect(b':', COLON)
    }

    /// Without recursion: a damaged file may nest without end.
    fn document(&mut self) -> Step {
        let mut open: Vec<Open> = Vec::new();
        loop {
            match self.peek() {
                Some(0x7b) => {
                    self.at += 1;
                    if self.peek() == Some(0x7d) {
                        self.at += 1;
                    } else {
                        self.key(PROPERTY)?;
                        open.push(Open::Object);
                        continue;
                    }
                }
                Some(0x5b) => {
                    self.at += 1;
                    if self.peek() == Some(0x5d) {
                        self.at += 1;
                    } else {
                        open.push(Open::Array);
                        continue;
                    }
                }
                Some(0x22) => self.string()?,
                Some(0x2d | 0x30..=0x39) => self.number()?,
                Some(0x74) => self.literal("true")?,
                Some(0x66) => self.literal("false")?,
                Some(0x6e) => self.literal("null")?,
                _ => return Err(self.unexpected()),
            }
            // A value is complete.
            loop {
                match open.last() {
                    None => {
                        return match self.peek() {
                            None => Ok(()),
                            Some(_) => Err(self.after_json()),
                        };
                    }
                    Some(Open::Object) => {
                        if self.peek() == Some(0x2c) {
                            self.at += 1;
                            self.key(QUOTED)?;
                            break;
                        }
                        self.expect(b'}', AFTER_VALUE)?;
                        open.pop();
                    }
                    Some(Open::Array) => {
                        if self.peek() == Some(0x2c) {
                            self.at += 1;
                            break;
                        }
                        self.expect(b']', AFTER_ELEMENT)?;
                        open.pop();
                    }
                }
            }
        }
    }
}
