//! The bundled codicon icon font (CC-BY-4.0, attributed in the root `NOTICE`) and its
//! name to code point mapping.

use std::collections::HashMap;
use std::sync::OnceLock;

/// The codicon TrueType font, from the `@vscode/codicons` npm package.
pub const FONT_DATA: &[u8] = include_bytes!("../assets/codicon.ttf");
/// Family name of the codicon font.
pub const FAMILY: &str = "codicon";

/// `short_name,character,unicode` rows from `dist/codicon.csv` of `@vscode/codicons`.
const MAPPING_CSV: &str = include_str!("../assets/codicon.csv");

fn table() -> &'static HashMap<&'static str, char> {
    static TABLE: OnceLock<HashMap<&'static str, char>> = OnceLock::new();
    TABLE.get_or_init(|| {
        MAPPING_CSV
            .lines()
            .skip(1)
            .filter_map(|line| {
                let mut cols = line.split(',');
                let name = cols.next()?;
                let code = u32::from_str_radix(cols.next_back()?.trim(), 16).ok()?;
                Some((name, char::from_u32(code)?))
            })
            .collect()
    })
}

/// The code point of the codicon called `name` (for example `"files"`).
pub fn code_point(name: &str) -> Option<char> {
    table().get(name).copied()
}
