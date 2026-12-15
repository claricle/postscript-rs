//! The claricle PostScript crate: the published face of the postscript-rs
//! engine, re-exporting the PostScript lexer, the token stream, the
//! Document Structuring Conventions (DSC) parser, and the serializer.

pub use postscript_core::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_postscript_program_tokenizes() {
        let tokens = tokenize("%!PS-Adobe-3.0\n100 200 moveto\n").expect("the program tokenizes");
        assert!(!tokens.is_empty());
    }
}
