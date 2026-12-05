// Ported from VS Code `languagesAssociations.ts` (`getAssociationByPath`,
// `getAssociationByFirstline`) and `languagesRegistry.ts` (`_mergeLanguage`) (MIT, Copyright (c)
// Microsoft Corporation), 1.149.0.

//! Language identification: which language a document is, from its path and first line.
//!
//! Associations come from the language contributions of the asset sources, registered in order.
//! Lookups walk them last-registered first, so a later registration wins. Precedence: exact
//! file name, then the longest `filenamePatterns` glob, then the longest extension, then the
//! first line, then `plaintext`.

mod glob;

use std::fmt;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use onig::{Regex, RegexOptions, Syntax};
use serde::Deserialize;

use crate::source::{AssetSource, BuiltinSource};
use crate::textmate::Registry;

pub use glob::Glob;

/// How many characters of the first line are tested (`getFirstLineText(1000)`).
pub const FIRST_LINE_CHARS: usize = 1000;

/// The id of the language that has no grammar and takes `.txt` files.
pub const PLAINTEXT: &str = "plaintext";

/// A language id such as `rust` or `plaintext`.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LanguageId(Arc<str>);

impl LanguageId {
    #[must_use]
    pub fn new(id: &str) -> Self {
        Self(Arc::from(id))
    }

    #[must_use]
    pub fn plaintext() -> Self {
        Self::new(PLAINTEXT)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for LanguageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for LanguageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LanguageId({:?})", &*self.0)
    }
}

impl PartialEq<str> for LanguageId {
    fn eq(&self, other: &str) -> bool {
        &*self.0 == other
    }
}

impl PartialEq<&str> for LanguageId {
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}

#[derive(Deserialize)]
struct LanguagesFile {
    #[serde(default)]
    languages: Vec<Contribution>,
}

/// A `contributes.languages` entry.
#[derive(Deserialize)]
struct Contribution {
    id: String,
    #[serde(default)]
    extensions: Vec<String>,
    #[serde(default)]
    filenames: Vec<String>,
    #[serde(default, rename = "filenamePatterns")]
    filename_patterns: Vec<String>,
    #[serde(default, rename = "firstLine")]
    first_line: Option<String>,
}

/// A JavaScript regular expression from a `firstLine`, compiled on first use.
struct FirstLine {
    source: String,
    regex: OnceLock<Option<Regex>>,
}

impl FirstLine {
    /// `^` is prepended when missing. `None` for an invalid regex, or one that matches the
    /// empty string (`regExpLeadsToEndlessLoop`), which VS Code does not register.
    fn regex(&self) -> Option<&Regex> {
        self.regex
            .get_or_init(|| {
                let source = if self.source.starts_with('^') {
                    self.source.clone()
                } else {
                    format!("^{}", self.source)
                };
                let regex = Regex::with_options(
                    &source,
                    RegexOptions::REGEX_OPTION_NONE,
                    Syntax::default(),
                )
                .ok()?;
                let special = matches!(source.as_str(), "^" | "^$" | "$" | "^\\s*$");
                if !special && regex.find("").is_some() {
                    return None;
                }
                Some(regex)
            })
            .as_ref()
    }
}

enum Kind {
    /// Lower-cased, with a leading dot as written in the contribution.
    Extension {
        lower: String,
        len: usize,
    },
    /// Lower-cased.
    Filename(String),
    Pattern {
        glob: Option<Glob>,
        len: usize,
        on_path: bool,
    },
    FirstLine(FirstLine),
}

struct Association {
    language: Arc<str>,
    kind: Kind,
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The language associations of a list of asset sources.
pub struct LanguageRegistry {
    /// In registration order; lookups walk it in reverse.
    associations: Vec<Association>,
}

impl LanguageRegistry {
    /// Registers `plaintext` (`.txt`) first, as VS Code's modes registry does, then every
    /// language contribution of `sources`, in order.
    #[must_use]
    pub fn new(sources: &[Arc<dyn AssetSource>]) -> Self {
        #[cfg(feature = "counters")]
        crate::counters::record_language_registry();
        let mut associations = Vec::new();
        let plaintext: Arc<str> = Arc::from(PLAINTEXT);
        associations.push(Association {
            language: plaintext,
            kind: Kind::Extension {
                lower: ".txt".to_string(),
                len: 4,
            },
        });
        for source in sources {
            let Some(bytes) = source.languages() else {
                continue;
            };
            let Ok(file) = serde_json::from_slice::<LanguagesFile>(&bytes) else {
                continue;
            };
            for c in file.languages {
                let language: Arc<str> = Arc::from(c.id.as_str());
                let mut add = |kind| {
                    associations.push(Association {
                        language: language.clone(),
                        kind,
                    });
                };
                for ext in c.extensions.iter().filter(|e| !e.is_empty()) {
                    add(Kind::Extension {
                        lower: ext.to_lowercase(),
                        len: utf16_len(ext),
                    });
                }
                for name in c.filenames.iter().filter(|n| !n.is_empty()) {
                    add(Kind::Filename(name.to_lowercase()));
                }
                for pattern in &c.filename_patterns {
                    add(Kind::Pattern {
                        glob: Glob::new(pattern),
                        len: utf16_len(pattern),
                        on_path: pattern.contains('/'),
                    });
                }
                if let Some(first_line) = c.first_line.filter(|f| !f.is_empty()) {
                    add(Kind::FirstLine(FirstLine {
                        source: first_line,
                        regex: OnceLock::new(),
                    }));
                }
            }
        }
        Self { associations }
    }

    /// `getAssociationByPath`: the language the path decides, if any. `path` is lower-cased
    /// here, as VS Code does.
    fn by_path(&self, path: &Path) -> Option<&Arc<str>> {
        let path = path.to_string_lossy().to_lowercase();
        let filename = basename(&path);

        let mut pattern_match: Option<(&Arc<str>, usize)> = None;
        let mut extension_match: Option<(&Arc<str>, usize)> = None;
        for a in self.associations.iter().rev() {
            match &a.kind {
                // The first exact name match, from the last registered, is taken at once.
                Kind::Filename(name) if *name == filename => return Some(&a.language),
                Kind::Pattern { glob, len, on_path }
                    if pattern_match.is_none_or(|(_, best)| *len > best) =>
                {
                    let target = if *on_path { &path } else { filename };
                    if glob.as_ref().is_some_and(|g| g.is_match(target)) {
                        pattern_match = Some((&a.language, *len));
                    }
                }
                Kind::Extension { lower, len }
                    if extension_match.is_none_or(|(_, best)| *len > best)
                        && filename.ends_with(lower.as_str()) =>
                {
                    extension_match = Some((&a.language, *len));
                }
                _ => {}
            }
        }
        pattern_match.or(extension_match).map(|(l, _)| l)
    }

    /// `getAssociationByFirstline`.
    fn by_first_line(&self, line: &str) -> Option<&Arc<str>> {
        // VS Code: the BOM is already stripped, then `getFirstLineText(1000)` truncates.
        let line = line.strip_prefix('\u{feff}').unwrap_or(line);
        let line = match line.char_indices().nth(FIRST_LINE_CHARS) {
            Some((end, _)) => &line[..end],
            None => line,
        };
        if line.is_empty() {
            return None;
        }
        self.associations.iter().rev().find_map(|a| match &a.kind {
            Kind::FirstLine(f) if f.regex().is_some_and(|r| r.find(line).is_some()) => {
                Some(&a.language)
            }
            _ => None,
        })
    }

    /// The language of a document: by file name, pattern or extension of `path`; else by
    /// `first_line` (called only then); else `plaintext`.
    pub fn identify(
        &self,
        path: impl AsRef<Path>,
        first_line: impl FnOnce() -> Option<String>,
    ) -> LanguageId {
        if let Some(l) = self.by_path(path.as_ref()) {
            return LanguageId(l.clone());
        }
        if let Some(line) = first_line()
            && let Some(l) = self.by_first_line(&line)
        {
            return LanguageId(l.clone());
        }
        LanguageId::plaintext()
    }
}

/// The last path component. Only `/` separates on Unix, where `\` is a file name character.
fn basename(path: &str) -> &str {
    let sep = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    path.rsplit(sep).next().unwrap_or(path)
}

/// The registry over the built-in language contributions, built on first use.
#[must_use]
pub fn builtin() -> &'static LanguageRegistry {
    static BUILTIN: OnceLock<LanguageRegistry> = OnceLock::new();
    BUILTIN.get_or_init(|| LanguageRegistry::new(&[Arc::new(BuiltinSource)]))
}

/// The language of a document, from its path and (only when the path decides nothing) its
/// first line, among the built-in languages.
pub fn identify(path: impl AsRef<Path>, first_line: impl FnOnce() -> Option<String>) -> LanguageId {
    builtin().identify(path, first_line)
}

/// The scope name of the grammar contributed for a built-in language (`rust` →
/// `source.rust`). `None` for a language without a grammar, such as `plaintext`.
#[must_use]
pub fn grammar_scope(language: &LanguageId) -> Option<String> {
    Registry::builtin().scope_for_language(language.as_str())
}
