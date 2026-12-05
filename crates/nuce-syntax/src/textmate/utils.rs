// Ported from vscode-textmate `src/utils.ts` (MIT, Copyright (c) Microsoft Corporation), at
// commit faa1ee7b.

//! Capture substitution (`$1`, `${1:/downcase}`), regex escaping and the RTL check.

/// An Oniguruma capture: byte offsets into the line. Unmatched groups are `(0, 0)`.
pub(crate) type Capture = (usize, usize);

/// A parsed `$N` / `${N:/command}` occurrence: `(start, end, group index, command)`.
fn capture_ref(s: &str, at: usize) -> Option<(usize, usize, Option<&'static str>)> {
    // `\$(\d+)|\${(\d+):\/(downcase|upcase)}` starting at `at` (which holds `$`).
    let bytes = s.as_bytes();
    let mut i = at + 1;
    if i < bytes.len() && bytes[i].is_ascii_digit() {
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let index = s[start..i].parse::<usize>().unwrap_or(usize::MAX);
        return Some((i, index, None));
    }
    if i < bytes.len() && bytes[i] == b'{' {
        i += 1;
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
        let index = s[start..i].parse::<usize>().unwrap_or(usize::MAX);
        let rest = &s[i..];
        if let Some(r) = rest.strip_prefix(":/downcase}") {
            return Some((s.len() - r.len(), index, Some("downcase")));
        }
        if let Some(r) = rest.strip_prefix(":/upcase}") {
            return Some((s.len() - r.len(), index, Some("upcase")));
        }
    }
    None
}

/// `RegexSource.hasCaptures`.
pub(crate) fn has_captures(source: &str) -> bool {
    let mut from = 0;
    while let Some(p) = source[from..].find('$') {
        let at = from + p;
        if capture_ref(source, at).is_some() {
            return true;
        }
        from = at + 1;
    }
    false
}

/// `RegexSource.replaceCaptures`.
pub(crate) fn replace_captures(source: &str, line: &str, captures: &[Capture]) -> String {
    let mut out = String::with_capacity(source.len());
    let mut last = 0;
    let mut from = 0;
    while let Some(p) = source[from..].find('$') {
        let at = from + p;
        if let Some((end, index, command)) = capture_ref(source, at) {
            out.push_str(&source[last..at]);
            if let Some(&(s, e)) = captures.get(index) {
                let mut result = &line[s..e];
                while let Some(r) = result.strip_prefix('.') {
                    result = r;
                }
                match command {
                    Some("downcase") => out.push_str(&result.to_lowercase()),
                    Some("upcase") => out.push_str(&result.to_uppercase()),
                    _ => out.push_str(result),
                }
            } else {
                out.push_str(&source[at..end]);
            }
            last = end;
            from = end;
        } else {
            from = at + 1;
        }
    }
    out.push_str(&source[last..]);
    out
}

/// `escapeRegExpCharacters`: escapes `\ | ( [ { } ] ) . ? * + ^ $`.
pub(crate) fn escape_regexp_characters(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 4);
    for c in value.chars() {
        if matches!(
            c,
            '\\' | '|' | '(' | '[' | '{' | '}' | ']' | ')' | '.' | '?' | '*' | '+' | '^' | '$'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `containsRTL`: true if `s` has any character classified as "R" or "AL" (the same ranges
/// as vscode-textmate's generated regex).
pub(crate) fn contains_rtl(s: &str) -> bool {
    // Fast path: all of these are outside ASCII and Latin-1.
    if s.is_ascii() {
        return false;
    }
    s.chars().any(|c| {
        let c = c as u32;
        matches!(c,
            0x05BE | 0x05C0 | 0x05C3 | 0x05C6 | 0x05D0..=0x05F4 | 0x0608 | 0x060B | 0x060D
            | 0x061B..=0x064A | 0x066D..=0x066F | 0x0671..=0x06D5 | 0x06E5 | 0x06E6 | 0x06EE
            | 0x06EF | 0x06FA..=0x0710 | 0x0712..=0x072F | 0x074D..=0x07A5 | 0x07B1..=0x07EA
            | 0x07F4 | 0x07F5 | 0x07FA | 0x07FE..=0x0815 | 0x081A | 0x0824 | 0x0828
            | 0x0830..=0x0858 | 0x085E..=0x088E | 0x08A0..=0x08C9 | 0x200F | 0xFB1D
            | 0xFB1F..=0xFB28 | 0xFB2A..=0xFD3D | 0xFD50..=0xFDC7 | 0xFDF0..=0xFDFC
            | 0xFE70..=0xFEFC
            | 0x10800..=0x1091B | 0x10920..=0x10A00 | 0x10A10..=0x10A35 | 0x10A40..=0x10AE4
            | 0x10AEB..=0x10B35 | 0x10B40..=0x10BFF
            | 0x10C00..=0x10D23 | 0x10E80..=0x10EA9 | 0x10EAD..=0x10F45 | 0x10F51..=0x10F81
            | 0x10F86..=0x10FF6
            | 0x1E800..=0x1E8CF | 0x1E900..=0x1E943 | 0x1E94B..=0x1EBFF
            | 0x1EC00..=0x1EEBB)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_substitution() {
        let line = "Hello.World";
        let caps = [(0, 11), (0, 5), (5, 11)];
        assert!(has_captures("a.$1"));
        assert!(has_captures("a.${1:/upcase}"));
        assert!(!has_captures("a.b"));
        assert_eq!(replace_captures("x.$1.y", line, &caps), "x.Hello.y");
        assert_eq!(replace_captures("x.$2", line, &caps), "x.World");
        assert_eq!(
            replace_captures("${1:/upcase}-${2:/downcase}", line, &caps),
            "HELLO-world"
        );
        // Unknown capture index stays as written.
        assert_eq!(replace_captures("a$9b", line, &caps), "a$9b");
    }

    #[test]
    fn escapes() {
        assert_eq!(escape_regexp_characters("a.b*(c)"), "a\\.b\\*\\(c\\)");
    }

    #[test]
    fn rtl() {
        assert!(contains_rtl("abc \u{05D0}"));
        assert!(!contains_rtl("abc"));
    }
}
