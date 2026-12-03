//! Pure codec functions over byte slices: BOM detection, UTF-8/UTF-16 decode and encode,
//! line-break counting, EOL choice and normalization.

use std::borrow::Cow;

/// File encoding. Mirrors the VS Code encodings Nuce supports (`utf8`, `utf8bom`, `utf16le`, `utf16be`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    /// The byte-order mark written for this encoding (empty for plain UTF-8).
    #[must_use]
    pub const fn bom(self) -> &'static [u8] {
        match self {
            Self::Utf8 => &[],
            Self::Utf8Bom => &[0xEF, 0xBB, 0xBF],
            Self::Utf16Le => &[0xFF, 0xFE],
            Self::Utf16Be => &[0xFE, 0xFF],
        }
    }
}

/// Line ending sequence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Eol {
    #[default]
    Lf,
    CrLf,
}

impl Eol {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
        }
    }
}

/// Result of decoding a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub text: String,
    pub encoding: Encoding,
    /// True when invalid sequences were replaced with U+FFFD.
    pub lossy: bool,
}

/// Detects the encoding from the BOM; returns it with the BOM length.
#[must_use]
pub fn detect_bom(bytes: &[u8]) -> (Encoding, usize) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (Encoding::Utf8Bom, 3)
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        (Encoding::Utf16Le, 2)
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        (Encoding::Utf16Be, 2)
    } else {
        (Encoding::Utf8, 0)
    }
}

/// Decodes file bytes. The BOM is stripped; invalid data becomes U+FFFD with `lossy = true`.
#[must_use]
pub fn decode(bytes: &[u8]) -> Decoded {
    let (encoding, skip) = detect_bom(bytes);
    let body = &bytes[skip..];
    match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => match std::str::from_utf8(body) {
            Ok(s) => Decoded {
                text: s.to_owned(),
                encoding,
                lossy: false,
            },
            Err(_) => Decoded {
                text: String::from_utf8_lossy(body).into_owned(),
                encoding,
                lossy: true,
            },
        },
        Encoding::Utf16Le => decode_utf16(body, encoding, u16::from_le_bytes),
        Encoding::Utf16Be => decode_utf16(body, encoding, u16::from_be_bytes),
    }
}

/// Like [`decode`] but reuses the allocation for valid UTF-8, with or without a BOM (the BOM
/// is drained in place).
#[must_use]
pub fn decode_vec(bytes: Vec<u8>) -> Decoded {
    let (encoding, skip) = detect_bom(&bytes);
    if matches!(encoding, Encoding::Utf16Le | Encoding::Utf16Be) {
        return decode(&bytes);
    }
    let mut bytes = bytes;
    bytes.drain(..skip);
    match String::from_utf8(bytes) {
        Ok(text) => Decoded {
            text,
            encoding,
            lossy: false,
        },
        Err(e) => Decoded {
            text: String::from_utf8_lossy(e.as_bytes()).into_owned(),
            encoding,
            lossy: true,
        },
    }
}

fn decode_utf16(body: &[u8], encoding: Encoding, to_u16: fn([u8; 2]) -> u16) -> Decoded {
    let units = body.as_chunks::<2>().0.iter().map(|c| to_u16(*c));
    let mut text = String::with_capacity(body.len() / 2);
    let mut lossy = !body.len().is_multiple_of(2);
    for r in char::decode_utf16(units) {
        text.push(r.unwrap_or_else(|_| {
            lossy = true;
            '\u{FFFD}'
        }));
    }
    if !body.len().is_multiple_of(2) {
        text.push('\u{FFFD}');
    }
    Decoded {
        text,
        encoding,
        lossy,
    }
}

/// Appends the encoding of `text` (no BOM) to `out`. Chunks of a larger text can be appended
/// one after another as long as each chunk ends on a character boundary.
pub fn append_encoded(text: &str, encoding: Encoding, out: &mut Vec<u8>) {
    match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => out.extend_from_slice(text.as_bytes()),
        Encoding::Utf16Le => {
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_le_bytes());
            }
        }
        Encoding::Utf16Be => {
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_be_bytes());
            }
        }
    }
}

/// Encodes text with the encoding, prefixed by its BOM if it has one.
#[must_use]
pub fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 3);
    out.extend_from_slice(encoding.bom());
    append_encoded(text, encoding, &mut out);
    out
}

/// Counts of each kind of line break.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EolCounts {
    /// Lone `\r` (not followed by `\n`).
    pub cr: usize,
    /// Lone `\n` (not preceded by `\r`).
    pub lf: usize,
    /// `\r\n` pairs.
    pub crlf: usize,
}

impl EolCounts {
    #[must_use]
    pub const fn total(&self) -> usize {
        self.cr + self.lf + self.crlf
    }
}

/// Counts CR, LF and CRLF line breaks in one pass.
#[must_use]
pub fn count_eols(text: &str) -> EolCounts {
    let b = text.as_bytes();
    let mut c = EolCounts::default();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\r' => {
                if b.get(i + 1) == Some(&b'\n') {
                    c.crlf += 1;
                    i += 1;
                } else {
                    c.cr += 1;
                }
            }
            b'\n' => c.lf += 1,
            _ => {}
        }
        i += 1;
    }
    c
}

/// VS Code's `PieceTreeTextBufferBuilder._getEOL`: CRLF when CR-terminated breaks (CR + CRLF)
/// are more than half of all breaks, the default when there are none, otherwise LF.
#[must_use]
pub fn choose_eol(counts: EolCounts, default: Eol) -> Eol {
    let total = counts.total();
    if total == 0 {
        default
    } else if (counts.cr + counts.crlf) * 2 > total {
        Eol::CrLf
    } else {
        Eol::Lf
    }
}

/// Normalizes every line break to `eol`. Borrows the input when it is already uniform.
#[must_use]
pub fn normalize_eol(text: &str, eol: Eol) -> Cow<'_, str> {
    normalize_with_counts(text, count_eols(text), eol)
}

fn normalize_with_counts(text: &str, c: EolCounts, eol: Eol) -> Cow<'_, str> {
    let uniform = match eol {
        Eol::Lf => c.cr == 0 && c.crlf == 0,
        Eol::CrLf => c.cr == 0 && c.lf == 0,
    };
    if uniform {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + c.total());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str(eol.as_str());
            }
            '\n' => out.push_str(eol.as_str()),
            _ => out.push(ch),
        }
    }
    Cow::Owned(out)
}

/// Counts line breaks, chooses the EOL and normalizes in one step.
#[must_use]
pub fn detect_and_normalize(text: &str, default: Eol) -> (Eol, Cow<'_, str>) {
    let counts = count_eols(text);
    let eol = choose_eol(counts, default);
    (eol, normalize_with_counts(text, counts, eol))
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: text-buffer/file-decoding
    #[test]
    fn boms_are_detected_and_stripped() {
        for enc in [Encoding::Utf8Bom, Encoding::Utf16Le, Encoding::Utf16Be] {
            let bytes = encode("hi", enc);
            assert!(bytes.starts_with(enc.bom()));
            let d = decode(&bytes);
            assert_eq!(d.text, "hi");
            assert_eq!(d.encoding, enc);
            assert!(!d.lossy);
        }
    }

    // spec: text-buffer/file-decoding
    #[test]
    fn plain_utf8() {
        let d = decode("naïve".as_bytes());
        assert_eq!(d.text, "naïve");
        assert_eq!(d.encoding, Encoding::Utf8);
        assert!(!d.lossy);
    }

    // spec: text-buffer/file-decoding
    #[test]
    fn invalid_utf8_is_lossy() {
        let d = decode(&[0x61, 0xFF, 0x62]);
        assert_eq!(d.text, "a\u{FFFD}b");
        assert!(d.lossy);
        let d = decode_vec(vec![0x61, 0xFF, 0x62]);
        assert_eq!(d.text, "a\u{FFFD}b");
        assert!(d.lossy);
    }

    // spec: text-buffer/file-decoding
    #[test]
    fn unpaired_utf16_surrogate_is_lossy() {
        let d = decode(&[0xFF, 0xFE, 0x00, 0xD8, 0x61, 0x00]);
        assert_eq!(d.text, "\u{FFFD}a");
        assert!(d.lossy);
        let d = decode(&[0xFE, 0xFF, 0x00, 0x61, 0x00]);
        assert_eq!(d.text, "a\u{FFFD}");
        assert!(d.lossy);
    }

    #[test]
    fn round_trip_all_encodings() {
        let text = "a😀é\r\nb";
        for enc in [
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
        ] {
            let bytes = encode(text, enc);
            let d = decode(&bytes);
            assert_eq!((d.text.as_str(), d.encoding), (text, enc));
            assert_eq!(decode_vec(bytes.clone()).text, text);
            assert_eq!(encode(&d.text, d.encoding), bytes);
        }
    }

    #[test]
    fn decode_vec_handles_utf8_bom() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("héllo".as_bytes());
        let d = decode_vec(bytes);
        assert_eq!(
            (d.text.as_str(), d.encoding, d.lossy),
            ("héllo", Encoding::Utf8Bom, false)
        );
        let d = decode_vec(vec![0xEF, 0xBB, 0xBF, 0x61, 0xFF]);
        assert_eq!(
            (d.text.as_str(), d.encoding, d.lossy),
            ("a\u{FFFD}", Encoding::Utf8Bom, true)
        );
        assert_eq!(decode_vec(encode("hi", Encoding::Utf16Be)).text, "hi");
    }

    #[test]
    fn counts() {
        let c = count_eols("a\r\nb\rc\nd\r\n");
        assert_eq!(
            c,
            EolCounts {
                cr: 1,
                lf: 1,
                crlf: 2
            }
        );
    }

    // Real cases from VS Code `textModel.test.ts` (names in the table): (name, input, expected
    // EOL, expected lines). Default EOL is LF, as in VS Code's test helper.
    // spec: text-buffer/line-ending-detection-and-normalization
    #[test]
    fn vscode_text_model_eol_cases() {
        use crate::buffer::TextBuffer;
        let cases: &[(&str, &str, Eol, &[&str])] = &[
            ("one line text", "Hello world!", Eol::Lf, &["Hello world!"]),
            (
                "multiline text",
                "Hello,\r\ndear friend\nHow\rare\r\nyou?",
                Eol::CrLf,
                &["Hello,", "dear friend", "How", "are", "you?"],
            ),
            (
                "Non Basic ASCII 1",
                "Hello,\nZürich",
                Eol::Lf,
                &["Hello,", "Zürich"],
            ),
        ];
        for &(name, input, eol, lines) in cases {
            let b = TextBuffer::from_bytes(input.as_bytes(), Eol::Lf);
            assert_eq!(b.eol(), eol, "{name}");
            let got: Vec<String> = (0..b.line_count())
                .map(|l| b.line(l).into_owned())
                .collect();
            assert_eq!(got, lines, "{name}");
        }
    }

    // Rows derived from `PieceTreeTextBufferBuilder._getEOL` (not VS Code test cases):
    // (input, default, expected EOL, expected normalized text).
    // spec: text-buffer/line-ending-detection-and-normalization
    #[test]
    fn eol_detection_table() {
        use Eol::{CrLf, Lf};
        let cases: &[(&str, Eol, Eol, &str)] = &[
            ("Hello world", Lf, Lf, "Hello world"),
            ("Hello world", CrLf, CrLf, "Hello world"),
            ("", CrLf, CrLf, ""),
            ("Hello\nworld", CrLf, Lf, "Hello\nworld"),
            ("Hello\r\nworld", Lf, CrLf, "Hello\r\nworld"),
            ("Hello\rworld", Lf, CrLf, "Hello\r\nworld"),
            ("a\r\nb\r\nc\n", Lf, CrLf, "a\r\nb\r\nc\r\n"),
            ("a\r\nb\nc", CrLf, Lf, "a\nb\nc"),
            ("a\nb\nc\r\n", CrLf, Lf, "a\nb\nc\n"),
            ("a\rb\nc\nd\n", CrLf, Lf, "a\nb\nc\nd\n"),
            ("a\rb\rc\nd", Lf, CrLf, "a\r\nb\r\nc\r\nd"),
            ("\r\n\r\n\n", Lf, CrLf, "\r\n\r\n\r\n"),
            ("\n", CrLf, Lf, "\n"),
            ("\r", Lf, CrLf, "\r\n"),
        ];
        for &(input, default, want_eol, want_text) in cases {
            let (eol, text) = detect_and_normalize(input, default);
            assert_eq!(eol, want_eol, "eol for {input:?}");
            assert_eq!(text, want_text, "text for {input:?}");
        }
    }

    // spec: text-buffer/line-ending-detection-and-normalization
    #[test]
    fn no_line_breaks_uses_default() {
        assert_eq!(detect_and_normalize("abc", Eol::CrLf).0, Eol::CrLf);
        assert_eq!(detect_and_normalize("abc", Eol::Lf).0, Eol::Lf);
    }

    // spec: text-buffer/line-ending-detection-and-normalization
    #[test]
    fn uniform_text_is_not_rewritten() {
        assert!(matches!(normalize_eol("a\nb", Eol::Lf), Cow::Borrowed(_)));
        assert!(matches!(
            normalize_eol("a\r\nb", Eol::CrLf),
            Cow::Borrowed(_)
        ));
        assert!(matches!(normalize_eol("a\nb", Eol::CrLf), Cow::Owned(_)));
    }
}
