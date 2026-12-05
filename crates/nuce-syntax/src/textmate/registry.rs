// Modeled on vscode-textmate `src/registry.ts` (`SyncRegistry`) and VS Code's
// `TMGrammarFactory` / `TMScopeRegistry` and `_validateGrammarDefinition` (MIT, Copyright (c)
// Microsoft Corporation), at commit faa1ee7b and VS Code 1.149.0.

//! The grammar registry: grammar contributions from the asset sources, grammars loaded lazily
//! by scope name, each parsed at most once.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use serde::Deserialize;

use super::encoded::StandardTokenType;
use super::grammar::Grammar;
use super::raw::RawGrammar;
use super::scope::{NoTheme, ThemeProvider};
use crate::codec::LanguageIdCodec;
use crate::source::{AssetSource, BuiltinSource};

#[derive(Deserialize)]
struct LanguagesFile {
    #[serde(default)]
    languages: Vec<LanguageContribution>,
    #[serde(default)]
    grammars: Vec<GrammarContribution>,
}

#[derive(Deserialize)]
struct LanguageContribution {
    id: String,
}

/// A grammar contribution as written in `languages.json`.
#[derive(Deserialize)]
struct GrammarContribution {
    language: Option<String>,
    #[serde(rename = "scopeName")]
    scope_name: String,
    #[serde(default, rename = "embeddedLanguages")]
    embedded_languages: BTreeMap<String, serde_json::Value>,
    #[serde(default, rename = "tokenTypes")]
    token_types: BTreeMap<String, serde_json::Value>,
    #[serde(default, rename = "injectTo")]
    inject_to: Vec<String>,
}

/// A validated grammar definition (`IValidGrammarDefinition`).
struct GrammarDef {
    language: Option<String>,
    /// Scope to language id, only for registered languages.
    embedded_languages: BTreeMap<String, String>,
    token_types: Vec<(String, StandardTokenType)>,
}

#[derive(Default)]
struct Contributions {
    /// By scope name; a later contribution replaces an earlier one (`TMScopeRegistry.register`).
    defs: HashMap<String, GrammarDef>,
    /// `injectTo` scope to the scope names of the grammars injected into it.
    injections: HashMap<String, Vec<String>>,
    /// `injectTo` scope to the embedded-language maps of the grammars injected into it.
    injected_embedded: HashMap<String, Vec<BTreeMap<String, String>>>,
    language_to_scope: HashMap<String, String>,
}

fn build_contributions(sources: &[Arc<dyn AssetSource>]) -> Contributions {
    let mut files = Vec::new();
    for source in sources {
        if let Some(bytes) = source.languages()
            && let Ok(f) = serde_json::from_slice::<LanguagesFile>(&bytes)
        {
            files.push(f);
        }
    }
    let registered: HashSet<&str> = files
        .iter()
        .flat_map(|f| f.languages.iter().map(|l| l.id.as_str()))
        .collect();

    let mut c = Contributions::default();
    for g in files.iter().flat_map(|f| f.grammars.iter()) {
        let language = g
            .language
            .as_deref()
            .filter(|l| registered.contains(l))
            .map(str::to_string);
        let embedded_languages: BTreeMap<String, String> = g
            .embedded_languages
            .iter()
            .filter_map(|(scope, lang)| {
                let lang = lang.as_str()?;
                registered
                    .contains(lang)
                    .then(|| (scope.clone(), lang.to_string()))
            })
            .collect();
        let token_types: Vec<(String, StandardTokenType)> = g
            .token_types
            .iter()
            .filter_map(|(scope, t)| {
                let ty = match t.as_str()? {
                    "string" => StandardTokenType::String,
                    "other" => StandardTokenType::Other,
                    "comment" => StandardTokenType::Comment,
                    "regex" => StandardTokenType::RegEx,
                    _ => return None,
                };
                Some((scope.clone(), ty))
            })
            .collect();

        for inject_scope in &g.inject_to {
            c.injections
                .entry(inject_scope.clone())
                .or_default()
                .push(g.scope_name.clone());
            if !embedded_languages.is_empty() {
                c.injected_embedded
                    .entry(inject_scope.clone())
                    .or_default()
                    .push(embedded_languages.clone());
            }
        }
        if let Some(l) = &language {
            c.language_to_scope.insert(l.clone(), g.scope_name.clone());
        }
        c.defs.insert(
            g.scope_name.clone(),
            GrammarDef {
                language,
                embedded_languages,
                token_types,
            },
        );
    }
    c
}

/// State shared between the registry and the grammars it creates.
pub(crate) struct RegistryShared {
    sources: Vec<Arc<dyn AssetSource>>,
    contributions: OnceLock<Contributions>,
    raw: Mutex<HashMap<String, Option<Arc<RawGrammar>>>>,
    #[cfg(feature = "counters")]
    parse_log: Mutex<Vec<String>>,
}

impl RegistryShared {
    fn contributions(&self) -> &Contributions {
        self.contributions
            .get_or_init(|| build_contributions(&self.sources))
    }

    /// The parsed grammar for `scope`, parsing it on first request. Each grammar is parsed at
    /// most once per registry.
    pub(crate) fn raw_grammar(&self, scope: &str) -> Option<Arc<RawGrammar>> {
        let mut raw = self
            .raw
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = raw.get(scope) {
            return entry.clone();
        }
        let parsed = self
            .sources
            .iter()
            .find_map(|s| s.grammar(scope))
            .and_then(|bytes| RawGrammar::parse(&bytes).ok())
            .map(Arc::new);
        if parsed.is_some() {
            #[cfg(feature = "counters")]
            {
                crate::counters::record_grammar_parse();
                self.parse_log
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(scope.to_string());
            }
        }
        raw.insert(scope.to_string(), parsed.clone());
        parsed
    }

    /// `getInjections` of `TMGrammarFactory`: the grammars injected into `scope`, including
    /// those injected into any of its dot-separated prefixes.
    pub(crate) fn injection_scopes(&self, scope: &str) -> Vec<String> {
        let c = self.contributions();
        let parts: Vec<&str> = scope.split('.').collect();
        let mut out = Vec::new();
        for i in 1..=parts.len() {
            let prefix = parts[..i].join(".");
            if let Some(list) = c.injections.get(&prefix) {
                out.extend(list.iter().cloned());
            }
        }
        out
    }
}

/// Loads grammars lazily from a list of asset sources.
pub struct Registry {
    shared: Arc<RegistryShared>,
    codec: Arc<LanguageIdCodec>,
    theme: RwLock<Arc<dyn ThemeProvider>>,
    /// The id given to [`Registry::set_theme_named`] (empty when none).
    theme_id: Mutex<String>,
    grammars: Mutex<HashMap<String, Arc<Grammar>>>,
}

impl Registry {
    /// A registry over `sources`, searched in order. Nothing is read until a grammar is
    /// requested.
    #[must_use]
    pub fn new(sources: Vec<Arc<dyn AssetSource>>) -> Self {
        Self {
            shared: Arc::new(RegistryShared {
                sources,
                contributions: OnceLock::new(),
                raw: Mutex::new(HashMap::new()),
                #[cfg(feature = "counters")]
                parse_log: Mutex::new(Vec::new()),
            }),
            codec: Arc::new(LanguageIdCodec::new()),
            theme: RwLock::new(Arc::new(NoTheme)),
            theme_id: Mutex::new(String::new()),
            grammars: Mutex::new(HashMap::new()),
        }
    }

    /// The process-wide registry over the built-in data.
    #[must_use]
    pub fn builtin() -> &'static Registry {
        static BUILTIN: OnceLock<Registry> = OnceLock::new();
        BUILTIN.get_or_init(|| Registry::new(vec![Arc::new(BuiltinSource)]))
    }

    /// The codec that assigns language numbers for this registry's tokens.
    #[must_use]
    pub fn codec(&self) -> &Arc<LanguageIdCodec> {
        &self.codec
    }

    /// Like [`Self::set_theme`] for the theme called `id`, doing nothing when the registry was
    /// already given a theme with that id. Opening another document with the same theme thus
    /// does not lock every grammar again.
    pub fn set_theme_named(&self, id: &str, theme: Arc<dyn ThemeProvider>) {
        let mut current = self
            .theme_id
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !id.is_empty() && *current == id {
            return;
        }
        self.apply_theme(theme);
        id.clone_into(&mut current);
    }

    /// Use `theme` for grammars created from now on and for the grammars already created.
    pub fn set_theme(&self, theme: Arc<dyn ThemeProvider>) {
        // Hold the id lock across the apply, as `set_theme_named` does, so the stored id always
        // belongs to the stored theme.
        let mut current = self
            .theme_id
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.apply_theme(theme);
        current.clear();
    }

    fn apply_theme(&self, theme: Arc<dyn ThemeProvider>) {
        *self
            .theme
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = theme.clone();
        // Release the map before taking each grammar's tokenize lock, which a slow line can
        // hold for a while.
        let grammars: Vec<Arc<Grammar>> = self
            .grammars
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .cloned()
            .collect();
        for g in grammars {
            g.set_theme(theme.clone());
        }
    }

    /// The scope name of the grammar contributed for `language` (the last contribution wins).
    #[must_use]
    pub fn scope_for_language(&self, language: &str) -> Option<String> {
        self.shared
            .contributions()
            .language_to_scope
            .get(language)
            .cloned()
    }

    /// The grammar for the language `language`, if one is contributed.
    #[must_use]
    pub fn grammar_for_language(&self, language: &str) -> Option<Arc<Grammar>> {
        let scope = self.scope_for_language(language)?;
        self.grammar_for(&scope, Some(language))
    }

    /// The grammar for `scope`, parsing its file on first request. Rules compile and embedded
    /// grammars load when the grammar first tokenizes a line.
    #[must_use]
    pub fn grammar_for_scope(&self, scope: &str) -> Option<Arc<Grammar>> {
        self.grammar_for(scope, None)
    }

    /// `language` is the language the tokens start with. When several languages share a scope
    /// the first request decides, as in VS Code (the grammar is cached by scope).
    fn grammar_for(&self, scope: &str, language: Option<&str>) -> Option<Arc<Grammar>> {
        let mut grammars = self
            .grammars
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(g) = grammars.get(scope) {
            return Some(g.clone());
        }
        let raw = self.shared.raw_grammar(scope)?;
        let c = self.shared.contributions();
        let def = c.defs.get(scope);

        let initial_language = language
            .or_else(|| def.and_then(|d| d.language.as_deref()))
            .map_or(0, |l| self.codec.encode(l));
        let mut embedded: BTreeMap<String, String> = def
            .map(|d| d.embedded_languages.clone())
            .unwrap_or_default();
        if let Some(injected) = c.injected_embedded.get(scope) {
            for map in injected {
                for (s, l) in map {
                    embedded.insert(s.clone(), l.clone());
                }
            }
        }
        let embedded: Vec<(String, u32)> = embedded
            .into_iter()
            .map(|(s, l)| (s, self.codec.encode(&l)))
            .collect();
        let token_types = def.map(|d| d.token_types.clone()).unwrap_or_default();
        let theme = self
            .theme
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();

        let grammar = Arc::new(Grammar::new(
            scope,
            raw,
            self.shared.clone(),
            initial_language,
            &embedded,
            &token_types,
            theme,
        ));
        grammars.insert(scope.to_string(), grammar.clone());
        Some(grammar)
    }

    /// The scope names of the grammars parsed so far by this registry, in parse order
    /// (the grammar parse counter, per registry).
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn parsed_grammars(&self) -> Vec<String> {
        self.shared
            .parse_log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;
    use crate::textmate::scope::NoTheme;

    fn current(r: &Registry) -> *const () {
        Arc::as_ptr(&r.theme.read().unwrap()).cast::<()>()
    }

    fn theme() -> (Arc<dyn ThemeProvider>, *const ()) {
        let t: Arc<dyn ThemeProvider> = Arc::new(NoTheme);
        let p = Arc::as_ptr(&t).cast::<()>();
        (t, p)
    }

    #[test]
    fn the_same_theme_id_is_applied_once() {
        let r = Registry::new(Vec::new());
        let (a, pa) = theme();
        let (b, _) = theme();
        r.set_theme_named("x", a);
        assert_eq!(current(&r), pa);
        r.set_theme_named("x", b);
        assert_eq!(current(&r), pa, "the second apply was skipped");
    }

    #[test]
    fn set_theme_forgets_the_id() {
        let r = Registry::new(Vec::new());
        let (a, _) = theme();
        let (b, pb) = theme();
        let (c, pc) = theme();
        r.set_theme_named("x", a);
        r.set_theme(b);
        assert_eq!(current(&r), pb);
        r.set_theme_named("x", c);
        assert_eq!(current(&r), pc, "applied again after set_theme");
    }
}
