//! JavaScript string semantics shared by every layer.
//!
//! The set matched by JavaScript's `\s` and stripped by `String.prototype.trim` is
//! ECMA-262 `WhiteSpace ∪ LineTerminator`. This is **not** Rust's `char::is_whitespace`
//! (Unicode `White_Space`): it includes U+FEFF (`<ZWNBSP>`) and excludes U+0085 (`<NEL>`).
//! The explicit list below pins that set instead of deriving it from `char::is_whitespace`,
//! so a Unicode-version change to Rust's `White_Space` property cannot silently change
//! which inputs normalize to the empty string. Getting this wrong changes which inputs
//! normalize to the empty string.

/// The exact set matched by JavaScript's `\s` and stripped by `String.prototype.trim`.
///
/// ECMA-262 defines both as `WhiteSpace ∪ LineTerminator`.
#[must_use]
pub const fn is_js_whitespace(value: char) -> bool {
    matches!(
        value,
        '\u{9}'          // <TAB>
            | '\u{b}'    // <VT>
            | '\u{c}'    // <FF>
            | '\u{20}'   // <SP>
            | '\u{a0}'   // <NBSP>
            | '\u{feff}' // <ZWNBSP>
            | '\u{a}'    // <LF>
            | '\u{d}'    // <CR>
            | '\u{2028}' // <LS>
            | '\u{2029}' // <PS>
    ) || matches!(
        value,
        // <USP>: the Unicode `Space_Separator` category, minus U+0020/U+00A0 above.
        '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

/// `String.prototype.trim`.
#[must_use]
pub fn js_trim(value: &str) -> &str {
    value.trim_matches(is_js_whitespace)
}

/// `String.prototype.length`: UTF-16 code units, so one astral character counts twice.
#[must_use]
pub fn utf16_len(value: &str) -> usize {
    value.chars().map(char::len_utf16).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Every code point in ECMA-262 `WhiteSpace ∪ LineTerminator`.
    const TRIMMED: &[char] = &[
        '\u{9}', '\u{a}', '\u{b}', '\u{c}', '\u{d}', '\u{20}', '\u{a0}', '\u{1680}', '\u{2000}',
        '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}', '\u{2005}', '\u{2006}', '\u{2007}',
        '\u{2008}', '\u{2009}', '\u{200a}', '\u{2028}', '\u{2029}', '\u{202f}', '\u{205f}',
        '\u{3000}', '\u{feff}',
    ];

    // Look-alikes that are not in the set: U+0085 is Unicode `White_Space` but not
    // ECMAScript whitespace, and U+200B (zero-width space) is neither.
    const KEPT: &[char] = &[
        '\u{0}', '\u{8}', '\u{e}', '\u{1f}', '\u{7f}', '\u{85}', '\u{ad}', '\u{200b}', '\u{2060}',
        'a',
    ];

    #[test]
    fn whitespace_set_is_exactly_the_ecmascript_set() {
        assert_eq!(TRIMMED.len(), 25);
        for character in TRIMMED {
            assert!(
                is_js_whitespace(*character),
                "expected U+{:04X} to be JS whitespace",
                *character as u32
            );
        }
        for character in KEPT {
            assert!(
                !is_js_whitespace(*character),
                "expected U+{:04X} not to be JS whitespace",
                *character as u32
            );
        }
    }

    #[test]
    fn trim_strips_each_whitespace_code_point_from_both_ends_only() {
        for character in TRIMMED {
            let wrapped = format!("{character}x{character}");
            assert_eq!(js_trim(&wrapped), "x", "trim U+{:04X}", *character as u32);
            let only = character.to_string();
            assert_eq!(js_trim(&only), "", "trim alone U+{:04X}", *character as u32);
        }
        // Interior whitespace is untouched.
        assert_eq!(js_trim("a b"), "a b");
        assert_eq!(js_trim("\u{a0}a\u{a0}b\u{a0}"), "a\u{a0}b");
    }

    #[test]
    fn trim_keeps_nel_but_strips_zwnbsp_and_the_required_vectors() {
        assert_eq!(js_trim("\u{feff}hello\u{feff}"), "hello");
        assert_eq!(js_trim("\u{85}hello\u{85}"), "\u{85}hello\u{85}");
        assert_eq!(js_trim("\u{a0}hello\u{a0}"), "hello");
        assert_eq!(js_trim("\u{2028}hello\u{2029}"), "hello");
        assert_eq!(js_trim("\u{2029}hello\u{2028}"), "hello");
        assert_eq!(js_trim("\u{3000}hello\u{3000}"), "hello");
        assert_eq!(js_trim(""), "");
        assert_eq!(js_trim("   "), "");
    }

    #[test]
    fn length_counts_utf16_code_units() {
        assert_eq!(utf16_len(""), 0);
        assert_eq!(utf16_len("abc"), 3);
        assert_eq!(utf16_len("caf\u{e9}"), 4);
        assert_eq!(utf16_len("e\u{301}"), 2);
        assert_eq!(utf16_len("\u{1f600}"), 2);
        assert_eq!(utf16_len("\u{1f600}\u{1f600}"), 4);
        assert_eq!(utf16_len(js_trim("\u{feff}\u{1f600}\u{feff}")), 2);
    }
}
