use postscript_ffi::*;
use std::{ffi::CStr, path::Path, ptr, slice};

unsafe fn bytes<'a>(view: PostscriptRsBytes) -> &'a [u8] {
    if view.len == 0 {
        assert!(view.ptr.is_null());
        &[]
    } else {
        assert!(!view.ptr.is_null());
        unsafe { slice::from_raw_parts(view.ptr, view.len) }
    }
}

#[test]
fn version_comes_from_the_package() {
    let version = unsafe { CStr::from_ptr(postscript_rs_version()) };
    assert_eq!(version.to_bytes(), env!("CARGO_PKG_VERSION").as_bytes());
}

#[test]
fn tokens_preserve_all_kinds_values_positions_and_literal_flags() {
    let source = b"1 add /name [] {} << >> (\\377\\000) <aB>\n%%Title: test\n".to_vec();
    unsafe {
        let result = postscript_rs_tokenize(source.as_ptr(), source.len());
        assert!(!result.is_null());
        // The handle owns its buffers independently of the input allocation.
        drop(source);
        assert_eq!(postscript_rs_result_status(result), PostscriptRsStatus::Ok);
        let expected: &[(PostscriptRsTokenKind, &[u8], usize, usize, u8)] = &[
            (PostscriptRsTokenKind::Number, b"1", 1, 1, 0),
            (PostscriptRsTokenKind::Operator, b"add", 1, 3, 0),
            (PostscriptRsTokenKind::Name, b"name", 1, 7, 1),
            (PostscriptRsTokenKind::ArrayOpen, b"[", 1, 13, 0),
            (PostscriptRsTokenKind::ArrayClose, b"]", 1, 14, 0),
            (PostscriptRsTokenKind::ProcOpen, b"{", 1, 16, 0),
            (PostscriptRsTokenKind::ProcClose, b"}", 1, 17, 0),
            (PostscriptRsTokenKind::DictOpen, b"<<", 1, 19, 0),
            (PostscriptRsTokenKind::DictClose, b">>", 1, 22, 0),
            (PostscriptRsTokenKind::String, b"\xff\0", 1, 25, 0),
            (PostscriptRsTokenKind::HexString, b"aB", 1, 36, 0),
            (PostscriptRsTokenKind::Dsc, b"Title: test", 2, 3, 0),
        ];
        assert_eq!(postscript_rs_token_count(result), expected.len());
        for (index, &(kind, value, line, column, literal)) in expected.iter().enumerate() {
            let token = postscript_rs_token(result, index);
            assert_eq!(token.kind, kind);
            assert_eq!(token.kind as u32, index as u32 + 1);
            assert_eq!(bytes(token.value), value);
            assert_eq!(
                (token.line, token.column, token.literal),
                (line, column, literal)
            );
            assert_eq!(
                postscript_rs_token(result, index).value.ptr,
                token.value.ptr
            );
        }
        let error = postscript_rs_error(result);
        assert!(bytes(error.message).is_empty());
        assert_eq!((error.line, error.column), (0, 0));
        for index in [expected.len(), usize::MAX] {
            let token = postscript_rs_token(result, index);
            assert_eq!(token.kind, PostscriptRsTokenKind::Invalid);
            assert!(bytes(token.value).is_empty());
            assert_eq!((token.line, token.column, token.literal), (0, 0, 0));
        }
        postscript_rs_result_free(result);
    }
}

#[test]
fn lexer_errors_keep_the_core_message_and_byte_position() {
    for (source, message, position) in [
        ("1\n )", "unbalanced ')' outside a string literal", (2, 2)),
        ("\n (abc", "unterminated string literal", (2, 2)),
        ("\n<az>", "invalid hex digit \"z\" in a hex string", (2, 3)),
    ] {
        unsafe {
            let result = postscript_rs_tokenize(source.as_ptr(), source.len());
            assert!(!result.is_null());
            assert_eq!(
                postscript_rs_result_status(result),
                PostscriptRsStatus::LexError
            );
            assert_eq!(postscript_rs_token_count(result), 0);
            assert_eq!(
                postscript_rs_token(result, 0).kind,
                PostscriptRsTokenKind::Invalid
            );
            let error = postscript_rs_error(result);
            assert_eq!(bytes(error.message), message.as_bytes());
            assert_eq!((error.line, error.column), position);
            postscript_rs_result_free(result);
        }
    }
}

#[test]
fn empty_input_and_empty_values_are_valid() {
    unsafe {
        for input in [ptr::null(), b"".as_ptr()] {
            let result = postscript_rs_tokenize(input, 0);
            assert!(!result.is_null());
            assert_eq!(postscript_rs_result_status(result), PostscriptRsStatus::Ok);
            assert_eq!(postscript_rs_token_count(result), 0);
            postscript_rs_result_free(result);
        }
        let source = b"() <> /";
        let result = postscript_rs_tokenize(source.as_ptr(), source.len());
        assert_eq!(postscript_rs_result_status(result), PostscriptRsStatus::Ok);
        assert_eq!(postscript_rs_token_count(result), 3);
        for index in 0..3 {
            assert!(bytes(postscript_rs_token(result, index).value).is_empty());
        }
        postscript_rs_result_free(result);
    }
}

#[test]
fn null_handles_have_documented_sentinels() {
    unsafe {
        assert_eq!(
            postscript_rs_result_status(ptr::null()),
            PostscriptRsStatus::InvalidInput
        );
        assert_eq!(postscript_rs_token_count(ptr::null()), 0);
        let token = postscript_rs_token(ptr::null(), 0);
        assert_eq!(token.kind, PostscriptRsTokenKind::Invalid);
        assert!(bytes(token.value).is_empty());
        let error = postscript_rs_error(ptr::null());
        assert!(bytes(error.message).is_empty());
        assert_eq!((error.line, error.column), (0, 0));
        postscript_rs_result_free(ptr::null_mut());
    }
}

#[test]
fn invalid_input_is_reported_without_lossy_conversion() {
    unsafe {
        for (input, len, message) in [
            (ptr::null(), 1, "null input with nonzero length"),
            (b"x".as_ptr(), usize::MAX, "input length exceeds isize::MAX"),
            (b"\xff".as_ptr(), 1, "input is not valid UTF-8"),
        ] {
            let result = postscript_rs_tokenize(input, len);
            assert!(!result.is_null());
            assert_eq!(
                postscript_rs_result_status(result),
                PostscriptRsStatus::InvalidInput
            );
            assert_eq!(postscript_rs_token_count(result), 0);
            let error = postscript_rs_error(result);
            assert_eq!(bytes(error.message), message.as_bytes());
            assert_eq!((error.line, error.column), (0, 0));
            postscript_rs_result_free(result);
        }
    }
}

#[test]
fn input_is_length_delimited_and_can_contain_nul() {
    unsafe {
        let source = b"(a\0b) )";
        let result = postscript_rs_tokenize(source.as_ptr(), 5);
        assert_eq!(postscript_rs_result_status(result), PostscriptRsStatus::Ok);
        assert_eq!(postscript_rs_token_count(result), 1);
        assert_eq!(bytes(postscript_rs_token(result, 0).value), b"a\0b");
        postscript_rs_result_free(result);
    }
}

#[test]
fn checked_in_header_matches_cbindgen() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let config = cbindgen::Config::from_file(root.join("cbindgen.toml")).unwrap();
    let bindings = cbindgen::Builder::new()
        .with_crate(root)
        .with_config(config)
        .generate()
        .expect("generate the C ABI header");
    let mut generated = Vec::new();
    bindings.write(&mut generated);
    let checked_in = std::fs::read(root.join("include/postscript_rs.h")).unwrap();
    // Git may check out text files with CRLF on Windows.
    assert_eq!(
        String::from_utf8(checked_in).unwrap().replace("\r\n", "\n"),
        String::from_utf8(generated).unwrap().replace("\r\n", "\n"),
        "regenerate using the command in cbindgen.toml"
    );
}
