//! jsonc-parser's scanner (`createScanner`, the bundle's `pJ` at WB 3770585), with the trivia
//! kept: the tokens, their offsets and the scan errors the formatter and the editor need.
//! Offsets are bytes; the bundle's are UTF-16 code units, which only differ in size.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Token {
    OpenBrace,
    CloseBrace,
    OpenBracket,
    CloseBracket,
    Comma,
    Colon,
    Null,
    True,
    False,
    String,
    Number,
    LineComment,
    BlockComment,
    LineBreak,
    Trivia,
    Unknown,
    Eof,
}

/// `isWhiteSpace` (the bundle's `u3i`).
pub(crate) fn is_white_space(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\u{0b}' | '\u{0c}' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200b}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// `isLineBreak` (the bundle's `QQt`): a line comment ends at any of these.
pub(crate) fn is_line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

pub(crate) struct Scanner<'a> {
    text: &'a str,
    pos: usize,
    token: Token,
    token_offset: usize,
    /// Nonzero after a token with a scan error (an unclosed comment or string, a bad number,
    /// escape or character).
    error: u8,
}

impl<'a> Scanner<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Scanner {
            text,
            pos: 0,
            token: Token::Unknown,
            token_offset: 0,
            error: 0,
        }
    }

    pub(crate) fn set_position(&mut self, pos: usize) {
        self.pos = pos;
        self.token = Token::Unknown;
        self.error = 0;
    }

    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    pub(crate) fn token_offset(&self) -> usize {
        self.token_offset
    }

    pub(crate) fn token_length(&self) -> usize {
        self.pos - self.token_offset
    }

    pub(crate) fn token_error(&self) -> u8 {
        self.error
    }

    fn peek(&self) -> Option<char> {
        self.text[self.pos..].chars().next()
    }

    fn at(&self, i: usize) -> Option<char> {
        self.text.get(i..).and_then(|s| s.chars().next())
    }

    fn bump(&mut self) {
        if let Some(c) = self.peek() {
            self.pos += c.len_utf8();
        }
    }

    /// The next token, trivia, line breaks and comments included.
    pub(crate) fn scan(&mut self) -> Token {
        self.error = 0;
        self.token_offset = self.pos;
        self.token = self.scan_next();
        self.token
    }

    /// The next token that is not trivia, a line break or a comment.
    pub(crate) fn scan_skipping_trivia(&mut self) -> Token {
        loop {
            let t = self.scan();
            if !matches!(
                t,
                Token::LineComment | Token::BlockComment | Token::LineBreak | Token::Trivia
            ) {
                return t;
            }
        }
    }

    fn scan_next(&mut self) -> Token {
        let Some(c) = self.peek() else {
            return Token::Eof;
        };
        if is_white_space(c) {
            while self.peek().is_some_and(is_white_space) {
                self.bump();
            }
            return Token::Trivia;
        }
        if is_line_break(c) {
            self.bump();
            if c == '\r' && self.peek() == Some('\n') {
                self.bump();
            }
            return Token::LineBreak;
        }
        match c {
            '{' => {
                self.bump();
                Token::OpenBrace
            }
            '}' => {
                self.bump();
                Token::CloseBrace
            }
            '[' => {
                self.bump();
                Token::OpenBracket
            }
            ']' => {
                self.bump();
                Token::CloseBracket
            }
            ':' => {
                self.bump();
                Token::Colon
            }
            ',' => {
                self.bump();
                Token::Comma
            }
            '"' => {
                self.bump();
                self.scan_string();
                Token::String
            }
            '/' => {
                let next = self.at(self.pos + 1);
                if next == Some('/') {
                    self.pos += 2;
                    while self.peek().is_some_and(|c| !is_line_break(c)) {
                        self.bump();
                    }
                    return Token::LineComment;
                }
                if next == Some('*') {
                    self.pos += 2;
                    let end = self.text.len();
                    let mut closed = false;
                    // Like the bundle, the last character is never the start of `*/`.
                    while self.pos + 1 < end {
                        if self.text[self.pos..].starts_with("*/") {
                            self.pos += 2;
                            closed = true;
                            break;
                        }
                        self.bump();
                    }
                    if !closed {
                        self.bump();
                        self.error = 1;
                    }
                    return Token::BlockComment;
                }
                self.bump();
                Token::Unknown
            }
            '-' => {
                self.bump();
                if !self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    return Token::Unknown;
                }
                self.scan_number();
                Token::Number
            }
            '0'..='9' => {
                self.scan_number();
                Token::Number
            }
            _ => {
                let start = self.pos;
                while self.peek().is_some_and(is_unknown_char) {
                    self.bump();
                }
                if self.pos != start {
                    return match &self.text[start..self.pos] {
                        "true" => Token::True,
                        "false" => Token::False,
                        "null" => Token::Null,
                        _ => Token::Unknown,
                    };
                }
                self.bump();
                Token::Unknown
            }
        }
    }

    fn scan_number(&mut self) {
        let digit = |s: &Self| s.peek().is_some_and(|c| c.is_ascii_digit());
        if self.peek() == Some('0') {
            self.bump();
        } else {
            self.bump();
            while digit(self) {
                self.bump();
            }
        }
        if self.peek() == Some('.') {
            self.bump();
            if digit(self) {
                while digit(self) {
                    self.bump();
                }
            } else {
                self.error = 3;
                return;
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.bump();
            if matches!(self.peek(), Some('+' | '-')) {
                self.bump();
            }
            if digit(self) {
                while digit(self) {
                    self.bump();
                }
            } else {
                self.error = 3;
            }
        }
    }

    fn scan_string(&mut self) {
        loop {
            let Some(c) = self.peek() else {
                self.error = 2;
                return;
            };
            match c {
                '"' => {
                    self.bump();
                    return;
                }
                '\\' => {
                    self.bump();
                    let Some(e) = self.peek() else {
                        self.error = 2;
                        return;
                    };
                    self.bump();
                    match e {
                        '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't' => {}
                        'u' => {
                            let mut n = 0;
                            while n < 4 && self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                                self.bump();
                                n += 1;
                            }
                            if n < 4 {
                                self.error = 4;
                            }
                        }
                        _ => self.error = 5,
                    }
                }
                c if (c as u32) < 0x20 => {
                    if is_line_break(c) {
                        self.error = 2;
                        return;
                    }
                    self.error = 6;
                    self.bump();
                }
                _ => self.bump(),
            }
        }
    }
}

/// A character that continues an unknown word (true, false, null, or junk).
fn is_unknown_char(c: char) -> bool {
    !(is_white_space(c)
        || is_line_break(c)
        || matches!(c, '}' | ']' | '{' | '[' | '"' | ':' | ',' | '/'))
}
