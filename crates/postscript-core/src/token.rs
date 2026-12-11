/// Token types emitted by Ruby's `Postscript::Source::Lexer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Number,
    Operator,
    Name,
    String,
    HexString,
    Dsc,
    ArrayOpen,
    ArrayClose,
    ProcOpen,
    ProcClose,
    DictOpen,
    DictClose,
}

/// A token matching Ruby's `Postscript::Model::Token`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Token {
    pub kind: TokenKind,
    /// Original bytes for numbers/operators/delimiters; names omit their
    /// prefix, strings contain decoded bytes, hex strings contain hex digits,
    /// and DSC comments omit `%%` and their line ending, as in Ruby.
    pub value: Vec<u8>,
    /// One-based source line; only LF advances the line.
    pub line: usize,
    /// One-based byte column. Array, procedure, and dictionary delimiters
    /// report the column immediately after the delimiter, as in Ruby.
    pub column: usize,
    /// True for a name introduced by `/` or `\`.
    pub literal: bool,
}

impl Token {
    pub fn position(&self) -> (usize, usize) {
        (self.line, self.column)
    }
}
