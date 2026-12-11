use crate::token::{Token, TokenKind};

/// Ruby's lexer message and its one-based (line, byte column) position.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct LexError {
    pub message: String,
    pub source_position: (usize, usize),
}

/// Tokenize PostScript using Ruby's lexer rules, retaining numeric spellings
/// and byte positions. String values may contain non-UTF-8 decoded bytes.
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
                b'%' => self.scan_comment(),
                b'(' => self.scan_string()?,
                b'<' if self.source.get(self.offset + 1) == Some(&b'<') => {
                    self.emit_delimiter(TokenKind::DictOpen, 2);
                }
                b'<' => self.scan_hexstring()?,
                b'>' if self.source.get(self.offset + 1) == Some(&b'>') => {
                    self.emit_delimiter(TokenKind::DictClose, 2);
                }
                b'>' => return Err(self.error("unexpected '>'", self.position())),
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

    fn scan_comment(&mut self) {
        self.advance();
        let dsc = self.peek() == Some(b'%');
        if dsc {
            self.advance();
        }
        // Ruby does not enter a body state if its prefix consumed EOF.
        if self.peek().is_none() {
            return;
        }
        let position = self.position();
        let start = self.offset;
        while self.peek().is_some_and(|b| b != b'\n') {
            self.advance();
        }
        if dsc {
            let value = &self.source[start..self.offset];
            let value = value.strip_suffix(b"\r").unwrap_or(value);
            self.emit(TokenKind::Dsc, value.to_vec(), position, false);
        }
    }

    fn scan_string(&mut self) -> Result<(), LexError> {
        let position = self.position();
        self.advance();
        // Match Ruby's outer loop: a lone opening byte at EOF emits nothing.
        if self.peek().is_none() {
            return Ok(());
        }
        let mut depth = 1_usize;
        let mut value = Vec::new();
        while let Some(byte) = self.peek() {
            self.advance();
            match byte {
                b'\\' => {
                    if let Some(escaped) = self.peek() {
                        self.advance();
                        let decoded = match escaped {
                            b'n' => b'\n',
                            b'r' => b'\r',
                            b't' => b'\t',
                            b'b' => 8,
                            b'f' => 12,
                            b'0'..=b'7' => {
                                let mut octal = escaped - b'0';
                                for _ in 0..2 {
                                    match self.peek() {
                                        Some(next @ b'0'..=b'7') => {
                                            self.advance();
                                            octal = octal.wrapping_mul(8).wrapping_add(next - b'0');
                                        }
                                        _ => break,
                                    }
                                }
                                octal
                            }
                            _ => escaped,
                        };
                        value.push(decoded);
                    }
                }
                b'(' => {
                    depth += 1;
                    value.push(byte);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        self.emit(TokenKind::String, value, position, false);
                        return Ok(());
                    }
                    value.push(byte);
                }
                _ => value.push(byte),
            }
        }
        Err(self.error("unterminated string literal", position))
    }

    fn scan_hexstring(&mut self) -> Result<(), LexError> {
        let position = self.position();
        self.advance();
        if self.peek().is_none() {
            return Ok(());
        }
        let mut value = Vec::new();
        while let Some(byte) = self.peek() {
            match byte {
                b'>' => {
                    self.advance();
                    self.emit(TokenKind::HexString, value, position, false);
                    return Ok(());
                }
                b' ' | b'\t' | b'\n' | b'\r' | 12 => {
                    self.advance();
                }
                byte if byte.is_ascii_hexdigit() => value.push(self.advance()),
                _ => {
                    return Err(self.error(
                        format!("invalid hex digit {} in a hex string", inspect_byte(byte)),
                        self.position(),
                    ));
                }
            }
        }
        Err(self.error("unterminated hex string literal", position))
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

// Ruby byte.chr.inspect uses quoted ASCII, named control escapes, and uppercase hex.
fn inspect_byte(byte: u8) -> String {
    let body = match byte {
        7 => "\\a".into(),
        8 => "\\b".into(),
        11 => "\\v".into(),
        27 => "\\e".into(),
        b'"' => "\\\"".into(),
        b'\\' => "\\\\".into(),
        32..=126 => char::from(byte).to_string(),
        _ => format!("\\x{byte:02X}"),
    };
    format!("\"{body}\"")
}

#[cfg(test)]
mod tests {
    use crate::{tokenize, Token, TokenKind};
    use TokenKind::*;

    // Covers Ruby spec/postscript/source/lexer_spec.rb, blob
    // 03e78de5436856f225391443fda065d1aad360dd, plus scanner boundary cases.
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
            tokenize("/a[/b]{/c}<</d>><F>/e(x)/f%comment\n/g").unwrap(),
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
                token(HexString, b"F", 1, 17),
                token(Name, b"e", 1, 20),
                token(String, b"x", 1, 22),
                token(Name, b"f", 1, 25),
                token(Name, b"g", 2, 1),
            ]
        );
        error("/x)", "unbalanced ')' outside a string literal", (1, 3));
        error("/x>", "unexpected '>'", (1, 3));
    }

    #[test]
    fn byte_columns_across_lf_and_crlf_lines() {
        assert_eq!(
            tokenize("(é){}\r\n[]\n(é)<<\n>>").unwrap(),
            vec![
                token(String, "é".as_bytes(), 1, 1),
                token(ProcOpen, b"{", 1, 5),
                token(ProcClose, b"}", 1, 6),
                token(ArrayOpen, b"[", 2, 1),
                token(ArrayClose, b"]", 2, 2),
                token(String, "é".as_bytes(), 3, 1),
                token(DictOpen, b"<<", 3, 5),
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
    fn lone_greater_than_is_an_error() {
        error("1 > 2", "unexpected '>'", (1, 3));
        error("\n >> >", "unexpected '>'", (2, 5));
        error(">>>", "unexpected '>'", (1, 3));
        assert_eq!(
            tokenize(">>>>").unwrap(),
            vec![token(DictClose, b">>", 1, 1), token(DictClose, b">>", 1, 3),]
        );
    }

    #[test]
    fn percent_inside_a_string_is_preserved() {
        assert_eq!(
            tokenize("(100% off) show").unwrap(),
            vec![
                token(String, b"100% off", 1, 1),
                token(Operator, b"show", 1, 12),
            ]
        );
    }

    #[test]
    fn strings_decode_escapes_octal_bytes_and_nested_parentheses() {
        assert_eq!(
            tokenize(r"(a(b)c\(\)\\\n\r\t\b\f\q\101\7\77\777\400\08)").unwrap(),
            vec![token(
                String,
                b"a(b)c()\\\n\r\t\x08\x0cqA\x07?\xff\0\08",
                1,
                1
            )]
        );
        assert_eq!(
            tokenize("(a\\\nb) x").unwrap(),
            vec![token(String, b"a\nb", 1, 1), token(Operator, b"x", 2, 4),]
        );
        assert_eq!(tokenize("()").unwrap(), vec![token(String, b"", 1, 1)]);
    }

    #[test]
    fn unterminated_literals_report_the_opening_position() {
        for source in ["\n (abc", "\n (a(b)", "\n (abc\\"] {
            error(source, "unterminated string literal", (2, 2));
        }
        error("\n <AB", "unterminated hex string literal", (2, 2));
    }

    #[test]
    fn captures_dsc_comments_and_skips_ordinary_comments() {
        assert_eq!(
            tokenize("%!PS-Adobe-3.0\n%%BoundingBox: 0 0 100 100\n").unwrap(),
            vec![token(Dsc, b"BoundingBox: 0 0 100 100", 2, 3)]
        );
        assert_eq!(
            tokenize("% this is a comment\n10 20 add").unwrap(),
            vec![
                token(Number, b"10", 2, 1),
                token(Number, b"20", 2, 4),
                token(Operator, b"add", 2, 7),
            ]
        );
        assert_eq!(
            tokenize("1% ) <(\rstill comment\n2").unwrap(),
            vec![token(Number, b"1", 1, 1), token(Number, b"2", 2, 1),]
        );
        assert_eq!(
            tokenize("[%%Title\r\n]%%tail").unwrap(),
            vec![
                token(ArrayOpen, b"[", 1, 1),
                token(Dsc, b"Title", 1, 4),
                token(ArrayClose, b"]", 2, 1),
                token(Dsc, b"tail", 2, 4),
            ]
        );
        assert_eq!(
            tokenize("%%a\rb\r").unwrap(),
            vec![token(Dsc, b"a\rb", 1, 3)]
        );
        assert_eq!(tokenize("%%\n").unwrap(), vec![token(Dsc, b"", 1, 3)]);
    }

    #[test]
    fn ruby_does_not_scan_a_body_when_its_prefix_consumes_eof() {
        for source in ["(", "<", "%", "%%"] {
            assert!(tokenize(source).unwrap().is_empty(), "source: {source:?}");
            assert_eq!(
                tokenize(&format!("1 {source}")).unwrap(),
                vec![token(Number, b"1", 1, 1)]
            );
        }
    }

    #[test]
    fn hex_strings_keep_digit_case_and_odd_digit_counts() {
        for (source, value) in [
            ("<DEADBEEF>", "DEADBEEF"),
            ("< 4f\n4B\t00 >", "4f4B00"),
            ("<aB0>", "aB0"),
            ("<>", ""),
            ("< \t\r\n\x0c>", ""),
        ] {
            assert_eq!(
                tokenize(source).unwrap(),
                vec![token(HexString, value.as_bytes(), 1, 1)]
            );
        }
        assert_eq!(
            tokenize("<<<> >>").unwrap(),
            vec![
                token(DictOpen, b"<<", 1, 1),
                token(HexString, b"", 1, 3),
                token(DictClose, b">>", 1, 6),
            ]
        );
    }

    #[test]
    fn invalid_hex_bytes_use_ruby_messages_and_byte_positions() {
        for (source, inspected) in [
            ("<4g>", "\"g\""),
            ("<4%>", "\"%\""),
            ("<4\0>", "\"\\x00\""),
            ("<4\x0b>", "\"\\v\""),
            ("<4\x07>", "\"\\a\""),
            ("<4\x08>", "\"\\b\""),
            ("<4\x1b>", "\"\\e\""),
            ("<4\"", "\"\\\"\""),
            ("<4\\", "\"\\\\\""),
            ("<4é>", "\"\\xC3\""),
        ] {
            error(
                source,
                &format!("invalid hex digit {inspected} in a hex string"),
                (1, 3),
            );
        }
        error("<4\ng>", "invalid hex digit \"g\" in a hex string", (2, 1));
    }
}
