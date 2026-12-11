use crate::token::{Token, TokenKind};

/// Ruby's lexer message and its one-based (line, byte column) position.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct LexError {
    pub message: String,
    pub source_position: (usize, usize),
}

/// Tokenize names, numbers, operators, and delimiters using Ruby's lexer rules,
/// retaining numeric spellings and byte positions. String, hex-string, and
/// comment bodies are not supported yet.
pub fn tokenize(source: &str) -> Result<Vec<Token>, LexError> {
    Lexer {
        source: source.as_bytes(),
        offset: 0,
        line: 1,
        column: 1,
        tokens: Vec::new(),
    }
    .tokenize()
}

struct Lexer<'a> {
    source: &'a [u8],
    offset: usize,
    line: usize,
    column: usize,
    tokens: Vec<Token>,
}

impl Lexer<'_> {
    fn tokenize(mut self) -> Result<Vec<Token>, LexError> {
        while let Some(byte) = self.peek() {
            match byte {
                byte if whitespace(byte) => {
                    self.advance();
                }
                b'<' if self.source.get(self.offset + 1) == Some(&b'<') => {
                    self.emit_delimiter(TokenKind::DictOpen, 2);
                }
                b'>' if self.source.get(self.offset + 1) == Some(&b'>') => {
                    self.emit_delimiter(TokenKind::DictClose, 2);
                }
                b'>' => {
                    self.advance();
                }
                b')' => {
                    return Err(
                        self.error("unbalanced ')' outside a string literal", self.position())
                    );
                }
                b'[' => self.emit_delimiter(TokenKind::ArrayOpen, 1),
                b']' => self.emit_delimiter(TokenKind::ArrayClose, 1),
                b'{' => self.emit_delimiter(TokenKind::ProcOpen, 1),
                b'}' => self.emit_delimiter(TokenKind::ProcClose, 1),
                b'/' | b'\\' => self.scan_word(true),
                byte if delimiter(byte) => {
                    // Consume remaining delimiter bytes without scanning a body.
                    self.advance();
                }
                _ => self.scan_word(false),
            }
        }
        Ok(self.tokens)
    }

    fn peek(&self) -> Option<u8> {
        self.source.get(self.offset).copied()
    }

    // All callers check for EOF before advancing.
    fn advance(&mut self) -> u8 {
        let byte = self.source[self.offset];
        self.offset += 1;
        if byte == b'\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        byte
    }

    fn position(&self) -> (usize, usize) {
        (self.line, self.column)
    }

    fn error(&self, message: impl Into<String>, source_position: (usize, usize)) -> LexError {
        LexError {
            message: message.into(),
            source_position,
        }
    }

    fn emit(&mut self, kind: TokenKind, value: Vec<u8>, position: (usize, usize), literal: bool) {
        self.tokens.push(Token {
            kind,
            value,
            line: position.0,
            column: position.1,
            literal,
        });
    }

    fn emit_delimiter(&mut self, kind: TokenKind, length: usize) {
        let position = self.position();
        let start = self.offset;
        for _ in 0..length {
            self.advance();
        }
        self.emit(
            kind,
            self.source[start..self.offset].to_vec(),
            position,
            false,
        );
    }

    fn scan_word(&mut self, literal: bool) {
        let position = self.position();
        if literal {
            self.advance();
        }
        let start = self.offset;
        while self.peek().is_some_and(|b| !whitespace(b) && !delimiter(b)) {
            self.advance();
        }
        let value = &self.source[start..self.offset];
        let kind = if literal {
            TokenKind::Name
        } else if number(value) {
            TokenKind::Number
        } else {
            TokenKind::Operator
        };
        self.emit(kind, value.to_vec(), position, literal);
    }
}

fn whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 12 | 11 | 0)
}

fn delimiter(byte: u8) -> bool {
    b"%()<>{}/[]".contains(&byte)
}

/// Ruby NUMBER_RE: [-+]?(digits '.' digits* | '.' digits | digits)([eE][-+]?digits)?
fn number(mut value: &[u8]) -> bool {
    if matches!(value.first(), Some(b'+' | b'-')) {
        value = &value[1..];
    }
    let integer = value.iter().take_while(|b| b.is_ascii_digit()).count();
    value = &value[integer..];
    let mut fraction = 0;
    if value.first() == Some(&b'.') {
        value = &value[1..];
        fraction = value.iter().take_while(|b| b.is_ascii_digit()).count();
        value = &value[fraction..];
    }
    if integer + fraction == 0 {
        return false;
    }
    if matches!(value.first(), Some(b'e' | b'E')) {
        value = &value[1..];
        if matches!(value.first(), Some(b'+' | b'-')) {
            value = &value[1..];
        }
        return !value.is_empty() && value.iter().all(u8::is_ascii_digit);
    }
    value.is_empty()
}

#[cfg(test)]
mod tests {
    use crate::{tokenize, Token, TokenKind};
    use TokenKind::*;

    fn token(kind: TokenKind, value: &[u8], line: usize, column: usize) -> Token {
        Token {
            kind,
            value: value.to_vec(),
            line,
            column,
            literal: kind == Name,
        }
    }

    fn error(source: &str, message: &str, position: (usize, usize)) {
        let error = tokenize(source).unwrap_err();
        assert_eq!(error.message, message, "source: {source:?}");
        assert_eq!(error.to_string(), message);
        assert_eq!(error.source_position, position, "source: {source:?}");
    }

    #[test]
    fn numbers_and_operators() {
        assert_eq!(
            tokenize("10 20 moveto").unwrap(),
            vec![
                token(Number, b"10", 1, 1),
                token(Number, b"20", 1, 4),
                token(Operator, b"moveto", 1, 7),
            ]
        );
    }

    #[test]
    fn number_re_preserves_spelling_without_float_conversion() {
        for value in [
            "0",
            "-0",
            "+1",
            "00123",
            "1.",
            ".5",
            "-.5",
            "+.5",
            "-2.75",
            "1e3",
            "1E-3",
            "+01.00e+003",
            "1.e2",
            ".1E+2",
            "1e999999",
            "9007199254740993",
            "999999999999999999999999999999999999999999999999999999999999",
        ] {
            assert_eq!(
                tokenize(value).unwrap(),
                vec![token(Number, value.as_bytes(), 1, 1)],
                "source: {value:?}"
            );
        }
    }

    #[test]
    fn incomplete_or_non_decimal_numbers_are_operators() {
        for value in [
            "+", "-", ".", "+.", "-.", "1e", "1e+", "1e-", "1e2x", "1.2.3", "1..", "--1", "1-2",
            "16#FF", "0x10", "NaN", "inf", "١", "１２", "true", "false", "null", "foo\\bar",
        ] {
            assert_eq!(
                tokenize(value).unwrap(),
                vec![token(Operator, value.as_bytes(), 1, 1)],
                "source: {value:?}"
            );
        }
    }

    #[test]
    fn literal_names() {
        assert_eq!(
            tokenize("/foo 5 def").unwrap(),
            vec![
                token(Name, b"foo", 1, 1),
                token(Number, b"5", 1, 6),
                token(Operator, b"def", 1, 8),
            ]
        );
        assert_eq!(
            tokenize("\\foo /123 //x / \\").unwrap(),
            vec![
                token(Name, b"foo", 1, 1),
                token(Name, b"123", 1, 6),
                token(Name, b"", 1, 11),
                token(Name, b"x", 1, 12),
                token(Name, b"", 1, 15),
                token(Name, b"", 1, 17),
            ]
        );
        assert_eq!(
            tokenize("/a\\b/x").unwrap(),
            vec![token(Name, b"a\\b", 1, 1), token(Name, b"x", 1, 5)]
        );
    }

    #[test]
    fn empty_and_whitespace_only_input() {
        for source in ["", " \t\n\r\x0c\x0b\0"] {
            assert!(tokenize(source).unwrap().is_empty());
        }
    }

    #[test]
    fn every_ruby_whitespace_byte_separates_words_and_names() {
        for separator in [b' ', b'\t', b'\n', b'\r', 12, 11, 0] {
            let source = format!("/a{}1{}add", char::from(separator), char::from(separator));
            let positions = if separator == b'\n' {
                [(1, 1), (2, 1), (3, 1)]
            } else {
                [(1, 1), (1, 4), (1, 6)]
            };
            let tokens = tokenize(&source).unwrap();
            assert_eq!(
                tokens,
                vec![
                    token(Name, b"a", positions[0].0, positions[0].1),
                    token(Number, b"1", positions[1].0, positions[1].1),
                    token(Operator, b"add", positions[2].0, positions[2].1),
                ]
            );
        }
        assert_eq!(
            tokenize("a\u{a0}b").unwrap(),
            vec![token(Operator, "a\u{a0}b".as_bytes(), 1, 1)]
        );
    }

    #[test]
    fn dictionary_brackets() {
        assert_eq!(
            tokenize("<< /A 1 /B 2 >>").unwrap(),
            vec![
                token(DictOpen, b"<<", 1, 1),
                token(Name, b"A", 1, 4),
                token(Number, b"1", 1, 7),
                token(Name, b"B", 1, 9),
                token(Number, b"2", 1, 12),
                token(DictClose, b">>", 1, 14),
            ]
        );
    }

    #[test]
    fn adjacent_delimiters_and_words_start_at_opening_byte() {
        assert_eq!(
            tokenize("{1}[2]<<>>name").unwrap(),
            vec![
                token(ProcOpen, b"{", 1, 1),
                token(Number, b"1", 1, 2),
                token(ProcClose, b"}", 1, 3),
                token(ArrayOpen, b"[", 1, 4),
                token(Number, b"2", 1, 5),
                token(ArrayClose, b"]", 1, 6),
                token(DictOpen, b"<<", 1, 7),
                token(DictClose, b">>", 1, 9),
                token(Operator, b"name", 1, 11),
            ]
        );
    }

    #[test]
    fn names_stop_at_delimiters_without_consuming_them() {
        assert_eq!(
            tokenize("/a[/b]{/c}<</d>>/e\n/f").unwrap(),
            vec![
                token(Name, b"a", 1, 1),
                token(ArrayOpen, b"[", 1, 3),
                token(Name, b"b", 1, 4),
                token(ArrayClose, b"]", 1, 6),
                token(ProcOpen, b"{", 1, 7),
                token(Name, b"c", 1, 8),
                token(ProcClose, b"}", 1, 10),
                token(DictOpen, b"<<", 1, 11),
                token(Name, b"d", 1, 13),
                token(DictClose, b">>", 1, 15),
                token(Name, b"e", 1, 17),
                token(Name, b"f", 2, 1),
            ]
        );
        error("/x)", "unbalanced ')' outside a string literal", (1, 3));
        assert_eq!(tokenize("/x>").unwrap(), vec![token(Name, b"x", 1, 1)]);
    }

    #[test]
    fn byte_columns_across_lf_and_crlf_lines() {
        assert_eq!(
            tokenize("/é{}\r\n[]\n/é<<\n>>").unwrap(),
            vec![
                token(Name, "é".as_bytes(), 1, 1),
                token(ProcOpen, b"{", 1, 4),
                token(ProcClose, b"}", 1, 5),
                token(ArrayOpen, b"[", 2, 1),
                token(ArrayClose, b"]", 2, 2),
                token(Name, "é".as_bytes(), 3, 1),
                token(DictOpen, b"<<", 3, 4),
                token(DictClose, b">>", 4, 1),
            ]
        );
        let tokens = tokenize("é /名\rfoo\r\n\tbar").unwrap();
        assert_eq!(
            tokens,
            vec![
                token(Operator, "é".as_bytes(), 1, 1),
                token(Name, "名".as_bytes(), 1, 4),
                token(Operator, b"foo", 1, 9),
                token(Operator, b"bar", 2, 2),
            ]
        );
        assert_eq!(tokens[1].position(), (1, 4));
    }

    #[test]
    fn rejects_unbalanced_parentheses_at_their_source_position() {
        error(
            "1 2\n  ) add",
            "unbalanced ')' outside a string literal",
            (2, 3),
        );
        error(")", "unbalanced ')' outside a string literal", (1, 1));
        error("é)", "unbalanced ')' outside a string literal", (1, 3));
    }

    #[test]
    fn lone_greater_than_is_skipped_without_affecting_dictionary_closes() {
        assert_eq!(
            tokenize("1 > 2").unwrap(),
            vec![token(Number, b"1", 1, 1), token(Number, b"2", 1, 5)]
        );
        assert!(tokenize(">").unwrap().is_empty());
        assert_eq!(
            tokenize(">>>").unwrap(),
            vec![token(DictClose, b">>", 1, 1)]
        );
        assert_eq!(
            tokenize(">>>>").unwrap(),
            vec![token(DictClose, b">>", 1, 1), token(DictClose, b">>", 1, 3),]
        );
    }
}
