//! C ABI for UTF-8 PostScript input and byte-valued tokens.
//!
//! Handles own all returned buffers. Views are read-only, are not NUL
//! terminated, and remain valid until the handle is freed. No Rust panic may
//! unwind across an ABI boundary; invalid foreign pointers remain caller errors.

use postscript_core::{tokenize, LexError, Token, TokenKind};
use std::{
    os::raw::c_char,
    panic::{catch_unwind, AssertUnwindSafe},
    ptr, slice, str,
};

static RS_VERSION: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();

/// Result status. Numeric values are stable ABI identifiers.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostscriptRsStatus {
    Ok = 0,
    LexError = 1,
    InvalidInput = 2,
    Panic = 3,
}

/// Token kind. Invalid is the sentinel for an unavailable token.
/// Numeric values are stable ABI identifiers, independent of the Rust core enum.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PostscriptRsTokenKind {
    #[default]
    Invalid = 0,
    Number = 1,
    Operator = 2,
    Name = 3,
    ArrayOpen = 4,
    ArrayClose = 5,
    ProcOpen = 6,
    ProcClose = 7,
    DictOpen = 8,
    DictClose = 9,
    String = 10,
    HexString = 11,
    Dsc = 12,
}

impl From<TokenKind> for PostscriptRsTokenKind {
    fn from(kind: TokenKind) -> Self {
        match kind {
            TokenKind::Number => Self::Number,
            TokenKind::Operator => Self::Operator,
            TokenKind::Name => Self::Name,
            TokenKind::ArrayOpen => Self::ArrayOpen,
            TokenKind::ArrayClose => Self::ArrayClose,
            TokenKind::ProcOpen => Self::ProcOpen,
            TokenKind::ProcClose => Self::ProcClose,
            TokenKind::DictOpen => Self::DictOpen,
            TokenKind::DictClose => Self::DictClose,
            TokenKind::String => Self::String,
            TokenKind::HexString => Self::HexString,
            TokenKind::Dsc => Self::Dsc,
        }
    }
}

/// Borrowed, read-only bytes; never free ptr. Not NUL terminated and may contain
/// embedded NUL or non-UTF-8 bytes. Empty buffers always have ptr = NULL, len = 0.
/// Nonempty buffers live until their result handle is freed.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PostscriptRsBytes {
    pub ptr: *const u8,
    pub len: usize,
}

impl PostscriptRsBytes {
    fn new(bytes: &[u8]) -> Self {
        if bytes.is_empty() {
            Self::default()
        } else {
            Self {
                ptr: bytes.as_ptr(),
                len: bytes.len(),
            }
        }
    }
}

/// A borrowed token view. Positions are one-based byte positions from the core
/// lexer. literal is 1 for a literal name, otherwise 0; it is not source text.
/// An unavailable token has kind Invalid and all other fields zero/NULL.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PostscriptRsToken {
    pub kind: PostscriptRsTokenKind,
    pub value: PostscriptRsBytes,
    pub line: usize,
    pub column: usize,
    pub literal: u8,
}

/// Borrowed UTF-8 error message and one-based lexer error position.
/// Input-validation errors have position (0, 0). No error is an empty message
/// and position (0, 0); inspect result_status to distinguish the result state.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PostscriptRsError {
    pub message: PostscriptRsBytes,
    pub line: usize,
    pub column: usize,
}

/// Opaque owner of a token stream or an error. Free exactly once with
/// postscript_rs_result_free. Never free the borrowed views separately.
pub struct PostscriptRsResult {
    status: PostscriptRsStatus,
    tokens: Vec<Token>,
    error: Option<LexError>,
}

impl PostscriptRsResult {
    fn invalid(message: &str) -> Self {
        Self {
            status: PostscriptRsStatus::InvalidInput,
            tokens: Vec::new(),
            error: Some(LexError {
                message: message.into(),
                source_position: (0, 0),
            }),
        }
    }
}

// A panic payload can itself panic on Drop. Retain it on this exceptional path
// so even that second panic cannot cross the C boundary.
fn boundary<T>(fallback: T, action: impl FnOnce() -> T) -> T {
    match catch_unwind(AssertUnwindSafe(action)) {
        Ok(value) => value,
        Err(payload) => {
            std::mem::forget(payload);
            fallback
        }
    }
}

/// Borrow the NUL-terminated package version for the library's lifetime.
/// Returns NULL if a Rust panic is caught. Do not free this pointer.
#[no_mangle]
pub extern "C" fn postscript_rs_version() -> *const c_char {
    boundary(ptr::null(), || RS_VERSION.as_ptr().cast())
}

/// Tokenize exactly len bytes of UTF-8 source, copying all result data.
/// NULL with zero length is empty input. NULL with nonzero length, lengths
/// greater than isize::MAX, and invalid UTF-8 produce an InvalidInput handle.
/// Lexer errors produce a LexError handle with the core message and position.
/// Returns NULL if a Rust panic is caught; otherwise free the returned handle
/// exactly once, including error handles. The input is not retained.
///
/// # Safety
/// For nonzero len <= isize::MAX, a non-NULL ptr must point to len readable bytes
/// in one allocation, unchanged for this call. Pointer validity cannot be checked.
#[no_mangle]
pub unsafe extern "C" fn postscript_rs_tokenize(
    ptr: *const u8,
    len: usize,
) -> *mut PostscriptRsResult {
    boundary(ptr::null_mut(), || {
        let result = if len > isize::MAX as usize {
            PostscriptRsResult::invalid("input length exceeds isize::MAX")
        } else if ptr.is_null() && len != 0 {
            PostscriptRsResult::invalid("null input with nonzero length")
        } else {
            let bytes = if len == 0 {
                &[]
            } else {
                // SAFETY: the caller guarantees a readable, stable input buffer.
                unsafe { slice::from_raw_parts(ptr, len) }
            };
            match str::from_utf8(bytes) {
                Err(_) => PostscriptRsResult::invalid("input is not valid UTF-8"),
                Ok(source) => match tokenize(source) {
                    Ok(tokens) => PostscriptRsResult {
                        status: PostscriptRsStatus::Ok,
                        tokens,
                        error: None,
                    },
                    Err(error) => PostscriptRsResult {
                        status: PostscriptRsStatus::LexError,
                        tokens: Vec::new(),
                        error: Some(error),
                    },
                },
            }
        };
        Box::into_raw(Box::new(result))
    })
}

/// Read the result status. NULL yields InvalidInput; a caught panic yields Panic.
///
/// # Safety
/// result must be NULL or a live handle from postscript_rs_tokenize. It must not
/// be freed during this call. This contract applies to every result accessor.
#[no_mangle]
pub unsafe extern "C" fn postscript_rs_result_status(
    result: *const PostscriptRsResult,
) -> PostscriptRsStatus {
    boundary(PostscriptRsStatus::Panic, || {
        // SAFETY: the caller guarantees a live handle or NULL.
        unsafe { result.as_ref() }.map_or(PostscriptRsStatus::InvalidInput, |result| result.status)
    })
}

/// Number of tokens, or zero for NULL, an error result, or a caught panic.
///
/// # Safety
/// result must be NULL or a live handle, not freed during this call.
#[no_mangle]
pub unsafe extern "C" fn postscript_rs_token_count(result: *const PostscriptRsResult) -> usize {
    boundary(0, || {
        // SAFETY: the caller guarantees a live handle or NULL.
        unsafe { result.as_ref() }.map_or(0, |result| result.tokens.len())
    })
}

/// Borrow token index (zero-based). NULL, an error result, an out-of-range index,
/// or a caught panic yields the Invalid token sentinel. Views remain valid until
/// the result is freed, including across subsequent accessor calls.
///
/// # Safety
/// result must be NULL or a live handle, not freed during this call.
#[no_mangle]
pub unsafe extern "C" fn postscript_rs_token(
    result: *const PostscriptRsResult,
    index: usize,
) -> PostscriptRsToken {
    boundary(PostscriptRsToken::default(), || {
        // SAFETY: the caller guarantees a live handle or NULL.
        unsafe { result.as_ref() }
            .and_then(|result| result.tokens.get(index))
            .map_or_else(PostscriptRsToken::default, |token| PostscriptRsToken {
                kind: token.kind.into(),
                value: PostscriptRsBytes::new(&token.value),
                line: token.line,
                column: token.column,
                literal: u8::from(token.literal),
            })
    })
}

/// Borrow the error. NULL, a successful result, or a caught panic yields an empty
/// message and position (0, 0). The message is not NUL terminated.
///
/// # Safety
/// result must be NULL or a live handle, not freed during this call.
#[no_mangle]
pub unsafe extern "C" fn postscript_rs_error(
    result: *const PostscriptRsResult,
) -> PostscriptRsError {
    boundary(PostscriptRsError::default(), || {
        // SAFETY: the caller guarantees a live handle or NULL.
        unsafe { result.as_ref() }
            .and_then(|result| result.error.as_ref())
            .map_or_else(PostscriptRsError::default, |error| PostscriptRsError {
                message: PostscriptRsBytes::new(error.message.as_bytes()),
                line: error.source_position.0,
                column: error.source_position.1,
            })
    })
}

/// Free a result and all its buffers. NULL is a no-op. Catches Rust panics.
///
/// # Safety
/// A non-NULL result must be an unfreed handle from postscript_rs_tokenize, freed
/// exactly once. No accessor call or borrowed buffer may be in use while freeing.
/// All views become invalid when this function is called.
#[no_mangle]
pub unsafe extern "C" fn postscript_rs_result_free(result: *mut PostscriptRsResult) {
    boundary((), || {
        if !result.is_null() {
            // SAFETY: the caller transfers exclusive ownership of this handle.
            drop(unsafe { Box::from_raw(result) });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::boundary;

    #[test]
    fn boundary_catches_panics_even_when_the_payload_panics_on_drop() {
        struct PanickingDrop;
        impl Drop for PanickingDrop {
            fn drop(&mut self) {
                panic!("panic payload destructor");
            }
        }

        assert_eq!(boundary(7, || 42), 42);
        assert_eq!(boundary(7, || panic!("simulated boundary panic")), 7);
        assert_eq!(boundary(7, || std::panic::panic_any(PanickingDrop)), 7);
    }
}
