// Ported from vscode-textmate `src/theme.ts` (`parseTheme`, `ParsedThemeRule`,
// `resolveParsedThemeRules`, `ColorMap`, `ThemeTrieElement`, `Theme`) (MIT, Copyright (c)
// Microsoft Corporation), at commit faa1ee7b. `fontFamily`, `fontSize` and `lineHeight` rule
// settings are not carried: nothing in Nuce reads them.

//! Token color rules: scope selectors with parent-scope specificity resolved into a trie, and
//! the color map that token metadata indexes.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use serde_json::Value;

use crate::color::{Color, FontStyle};
use crate::textmate::encoded::{DEFAULT_BACKGROUND_ID, DEFAULT_FOREGROUND_ID, font_style};
use crate::textmate::{AttributedScopeStack, ScopePath, StyleAttributes, ThemeProvider};

/// One `tokenColors` entry as the theme loader hands it over: the scope (a string with
/// comma-separated selectors, or a list), and the settings.
#[derive(Clone, Debug, Default)]
pub struct TokenColorRule {
    pub scope: Option<ScopeSpec>,
    pub font_style: Option<String>,
    pub foreground: Option<String>,
    pub background: Option<String>,
}

#[derive(Clone, Debug)]
pub enum ScopeSpec {
    One(String),
    Many(Vec<String>),
}

impl TokenColorRule {
    /// Reads a `tokenColors` entry. `None` when it has no `settings` object.
    pub(super) fn from_json(v: &Value) -> Option<Self> {
        let settings = v.get("settings")?.as_object()?;
        let scope = match v.get("scope") {
            Some(Value::String(s)) => Some(ScopeSpec::One(s.clone())),
            Some(Value::Array(a)) => Some(ScopeSpec::Many(
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_string))
                    .collect(),
            )),
            _ => None,
        };
        let text = |k: &str| settings.get(k).and_then(Value::as_str).map(str::to_string);
        Some(Self {
            scope,
            font_style: text("fontStyle"),
            foreground: text("foreground"),
            background: text("background"),
        })
    }
}

/// `isValidHexColor`.
fn is_valid_hex_color(hex: &str) -> bool {
    hex.strip_prefix('#').is_some_and(|d| {
        matches!(d.len(), 3 | 4 | 6 | 8) && d.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// VS Code's `normalizeColor` (`colorThemeData.ts`): upper case, `#RGB(A)` expanded, an opaque
/// `FF` alpha dropped. `None` for anything that is not a hex color.
pub(super) fn normalize_color(color: &str) -> Option<String> {
    let digits = color.strip_prefix('#')?;
    if !matches!(digits.len(), 3 | 4 | 6 | 8) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = String::from("#");
    for c in digits.chars() {
        let u = c.to_ascii_uppercase();
        out.push(u);
        if digits.len() <= 4 {
            out.push(u);
        }
    }
    if out.len() == 9 && out.ends_with("FF") {
        out.truncate(7);
    }
    Some(out)
}

/// `ParsedThemeRule`.
struct ParsedThemeRule {
    scope: String,
    parent_scopes: Option<Vec<String>>,
    index: usize,
    font_style: i32,
    foreground: Option<String>,
    background: Option<String>,
}

/// `parseTheme`: one rule per comma-separated selector of every entry.
fn parse_theme(rules: &[TokenColorRule]) -> Vec<ParsedThemeRule> {
    let mut result = Vec::new();
    for (i, entry) in rules.iter().enumerate() {
        let scopes: Vec<String> = match &entry.scope {
            Some(ScopeSpec::One(s)) => s
                .trim_start_matches(',')
                .trim_end_matches(',')
                .split(',')
                .map(str::to_string)
                .collect(),
            Some(ScopeSpec::Many(a)) => a.clone(),
            None => vec![String::new()],
        };

        let mut fs = font_style::NOT_SET;
        if let Some(text) = &entry.font_style {
            fs = font_style::NONE;
            for segment in text.split(' ') {
                match segment {
                    "italic" => fs |= font_style::ITALIC,
                    "bold" => fs |= font_style::BOLD,
                    "underline" => fs |= font_style::UNDERLINE,
                    "strikethrough" => fs |= font_style::STRIKETHROUGH,
                    _ => {}
                }
            }
        }
        let valid = |c: &Option<String>| c.clone().filter(|c| is_valid_hex_color(c));
        let foreground = valid(&entry.foreground);
        let background = valid(&entry.background);

        for scope in &scopes {
            let scope = scope.trim();
            let segments: Vec<&str> = scope.split(' ').collect();
            let leaf = segments[segments.len() - 1].to_string();
            let parent_scopes = (segments.len() > 1).then(|| {
                let mut p: Vec<String> = segments[..segments.len() - 1]
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect();
                p.reverse();
                p
            });
            result.push(ParsedThemeRule {
                scope: leaf,
                parent_scopes,
                index: i,
                font_style: fs,
                foreground: foreground.clone(),
                background: background.clone(),
            });
        }
    }
    result
}

/// `strArrCmp`.
fn str_arr_cmp(a: Option<&Vec<String>>, b: Option<&Vec<String>>) -> Ordering {
    match (a, b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(a), Some(b)) => {
            if a.len() == b.len() {
                a.iter()
                    .zip(b)
                    .map(|(x, y)| x.cmp(y))
                    .find(|o| *o != Ordering::Equal)
                    .unwrap_or(Ordering::Equal)
            } else {
                a.len().cmp(&b.len())
            }
        }
    }
}

/// `ColorMap`. Ids 1 and 2 are always the default foreground and background; id 0 is "not set".
struct ColorMap {
    id2color: Vec<String>,
    color2id: HashMap<String, u32>,
}

impl ColorMap {
    fn new(default_front: &str, default_back: &str) -> Self {
        let default_front = default_front.to_ascii_uppercase();
        let default_back = default_back.to_ascii_uppercase();
        let mut color2id = HashMap::new();
        color2id.insert(default_front.clone(), DEFAULT_FOREGROUND_ID);
        color2id
            .entry(default_back.clone())
            .or_insert(DEFAULT_BACKGROUND_ID);
        Self {
            id2color: vec![String::new(), default_front.clone(), default_back.clone()],
            color2id,
        }
    }

    fn get_id(&mut self, color: Option<&str>) -> u32 {
        let Some(color) = color else { return 0 };
        let color = color.to_ascii_uppercase();
        if let Some(&id) = self.color2id.get(&color) {
            return id;
        }
        let id = u32::try_from(self.id2color.len()).unwrap_or(u32::MAX);
        self.id2color.push(color.clone());
        self.color2id.insert(color, id);
        id
    }
}

/// `ThemeTrieElementRule`.
#[derive(Clone, Debug)]
struct TrieRule {
    scope_depth: u32,
    parent_scopes: Vec<String>,
    font_style: i32,
    foreground: u32,
    background: u32,
}

impl TrieRule {
    fn accept_overwrite(&mut self, scope_depth: u32, fs: i32, fg: u32, bg: u32) {
        if self.scope_depth <= scope_depth {
            self.scope_depth = scope_depth;
        }
        if fs != font_style::NOT_SET {
            self.font_style = fs;
        }
        if fg != 0 {
            self.foreground = fg;
        }
        if bg != 0 {
            self.background = bg;
        }
    }
}

/// `ThemeTrieElement._cmpBySpecificity`.
fn cmp_by_specificity(a: &TrieRule, b: &TrieRule) -> Ordering {
    if a.scope_depth != b.scope_depth {
        return b.scope_depth.cmp(&a.scope_depth);
    }
    let (mut ai, mut bi) = (0, 0);
    loop {
        if a.parent_scopes.get(ai).is_some_and(|s| s == ">") {
            ai += 1;
        }
        if b.parent_scopes.get(bi).is_some_and(|s| s == ">") {
            bi += 1;
        }
        if ai >= a.parent_scopes.len() || bi >= b.parent_scopes.len() {
            break;
        }
        // JS string length: UTF-16 code units.
        let al = a.parent_scopes[ai].encode_utf16().count();
        let bl = b.parent_scopes[bi].encode_utf16().count();
        if al != bl {
            return bl.cmp(&al);
        }
        ai += 1;
        bi += 1;
    }
    b.parent_scopes.len().cmp(&a.parent_scopes.len())
}

#[derive(Debug)]
struct TrieElement {
    main_rule: TrieRule,
    rules_with_parent_scopes: Vec<TrieRule>,
    children: HashMap<String, TrieElement>,
}

fn split_head(scope: &str) -> (&str, &str) {
    match scope.find('.') {
        Some(i) => (&scope[..i], &scope[i + 1..]),
        None => (scope, ""),
    }
}

impl TrieElement {
    fn new(main_rule: TrieRule, rules_with_parent_scopes: Vec<TrieRule>) -> Self {
        Self {
            main_rule,
            rules_with_parent_scopes,
            children: HashMap::new(),
        }
    }

    fn match_scope(&self, scope: &str) -> Vec<TrieRule> {
        if !scope.is_empty() {
            let (head, tail) = split_head(scope);
            if let Some(child) = self.children.get(head) {
                return child.match_scope(tail);
            }
        }
        let mut rules = self.rules_with_parent_scopes.clone();
        rules.push(self.main_rule.clone());
        rules.sort_by(cmp_by_specificity);
        rules
    }

    fn insert(
        &mut self,
        scope_depth: u32,
        scope: &str,
        parent_scopes: Option<&Vec<String>>,
        fs: i32,
        fg: u32,
        bg: u32,
    ) {
        if scope.is_empty() {
            self.insert_here(scope_depth, parent_scopes, fs, fg, bg);
            return;
        }
        let (head, tail) = split_head(scope);
        let main_rule = &self.main_rule;
        let rules = &self.rules_with_parent_scopes;
        let child = self
            .children
            .entry(head.to_string())
            .or_insert_with(|| TrieElement::new(main_rule.clone(), rules.clone()));
        child.insert(scope_depth + 1, tail, parent_scopes, fs, fg, bg);
    }

    fn insert_here(
        &mut self,
        scope_depth: u32,
        parent_scopes: Option<&Vec<String>>,
        mut fs: i32,
        mut fg: u32,
        mut bg: u32,
    ) {
        let Some(parent_scopes) = parent_scopes else {
            self.main_rule.accept_overwrite(scope_depth, fs, fg, bg);
            return;
        };
        for rule in &mut self.rules_with_parent_scopes {
            if rule.parent_scopes == *parent_scopes {
                rule.accept_overwrite(scope_depth, fs, fg, bg);
                return;
            }
        }
        // A new rule inherits from the main rule.
        if fs == font_style::NOT_SET {
            fs = self.main_rule.font_style;
        }
        if fg == 0 {
            fg = self.main_rule.foreground;
        }
        if bg == 0 {
            bg = self.main_rule.background;
        }
        self.rules_with_parent_scopes.push(TrieRule {
            scope_depth,
            parent_scopes: parent_scopes.clone(),
            font_style: fs,
            foreground: fg,
            background: bg,
        });
    }
}

/// `_matchesScope`.
fn matches_scope(scope_name: &str, pattern: &str) -> bool {
    scope_name == pattern
        || (scope_name.starts_with(pattern)
            && scope_name.as_bytes().get(pattern.len()) == Some(&b'.'))
}

/// `_scopePathMatchesParentScopes`.
fn scope_path_matches_parent_scopes(
    mut scope_path: Option<&AttributedScopeStack>,
    parent_scopes: &[String],
) -> bool {
    if parent_scopes.is_empty() {
        return true;
    }
    let mut index = 0;
    while index < parent_scopes.len() {
        let mut pattern = parent_scopes[index].as_str();
        let mut must_match = false;
        if pattern == ">" {
            if index == parent_scopes.len() - 1 {
                return false;
            }
            index += 1;
            pattern = parent_scopes[index].as_str();
            must_match = true;
        }
        while let Some(path) = scope_path {
            if matches_scope(path.name(), pattern) {
                break;
            }
            if must_match {
                return false;
            }
            scope_path = path.parent().map(|p| &**p);
        }
        let Some(path) = scope_path else {
            return false;
        };
        scope_path = path.parent().map(|p| &**p);
        index += 1;
    }
    true
}

/// vscode-textmate's `Theme`: resolved token color rules and the color map.
pub struct TokenTheme {
    colors: Vec<Color>,
    defaults: StyleAttributes,
    root: TrieElement,
    cache: RwLock<HashMap<String, Arc<Vec<TrieRule>>>>,
}

impl std::fmt::Debug for TokenTheme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenTheme")
            .field("colors", &self.colors.len())
            .field("defaults", &self.defaults)
            .finish_non_exhaustive()
    }
}

impl TokenTheme {
    /// `Theme.createFromRawTheme`: parses `rules` and resolves inheritance (`resolveParsedThemeRules`).
    #[must_use]
    pub fn new(rules: &[TokenColorRule]) -> Self {
        let mut parsed = parse_theme(rules);
        parsed.sort_by(|a, b| {
            a.scope
                .cmp(&b.scope)
                .then_with(|| str_arr_cmp(a.parent_scopes.as_ref(), b.parent_scopes.as_ref()))
                .then_with(|| a.index.cmp(&b.index))
        });

        let mut default_font_style = font_style::NONE;
        let mut default_front = "#000000".to_string();
        let mut default_back = "#ffffff".to_string();
        let first_rule = parsed.iter().take_while(|r| r.scope.is_empty()).count();
        for incoming in parsed.drain(..first_rule) {
            if incoming.font_style != font_style::NOT_SET {
                default_font_style = incoming.font_style;
            }
            if let Some(fg) = incoming.foreground {
                default_front = fg;
            }
            if let Some(bg) = incoming.background {
                default_back = bg;
            }
        }
        let mut color_map = ColorMap::new(&default_front, &default_back);
        let defaults = StyleAttributes {
            font_style: default_font_style,
            foreground_id: color_map.get_id(Some(&default_front)),
            background_id: DEFAULT_BACKGROUND_ID,
        };

        let mut root = TrieElement::new(
            TrieRule {
                scope_depth: 0,
                parent_scopes: Vec::new(),
                font_style: font_style::NOT_SET,
                foreground: 0,
                background: 0,
            },
            Vec::new(),
        );
        for rule in &parsed {
            let fg = color_map.get_id(rule.foreground.as_deref());
            let bg = color_map.get_id(rule.background.as_deref());
            root.insert(
                0,
                &rule.scope,
                rule.parent_scopes.as_ref(),
                rule.font_style,
                fg,
                bg,
            );
        }

        let colors = color_map
            .id2color
            .iter()
            .map(|c| Color::from_hex(c).unwrap_or(Color::rgb(0, 0, 0)))
            .collect();
        Self {
            colors,
            defaults,
            root,
            cache: RwLock::new(HashMap::new()),
        }
    }

    /// The color map: the color of every color id in token metadata. Index 0 is unused.
    #[must_use]
    pub fn color_map(&self) -> &[Color] {
        &self.colors
    }

    fn rules_for(&self, scope: &str) -> Arc<Vec<TrieRule>> {
        if let Some(r) = self
            .cache
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(scope)
        {
            return r.clone();
        }
        let rules = Arc::new(self.root.match_scope(scope));
        self.cache
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(scope.to_string(), rules.clone());
        rules
    }

    /// The style for font style bits and a foreground id of token metadata.
    #[must_use]
    pub fn style_of(&self, font_style_bits: u32, foreground_id: u32) -> (Color, FontStyle) {
        let color = self
            .colors
            .get(foreground_id as usize)
            .filter(|_| foreground_id != 0)
            .copied()
            .unwrap_or(self.colors[DEFAULT_FOREGROUND_ID as usize]);
        (color, FontStyle::from_bits(font_style_bits))
    }
}

impl ThemeProvider for TokenTheme {
    fn theme_match(&self, path: ScopePath<'_>) -> Option<StyleAttributes> {
        let rules = self.rules_for(path.scope_name());
        let rule = rules
            .iter()
            .find(|r| scope_path_matches_parent_scopes(path.parent(), &r.parent_scopes))?;
        Some(StyleAttributes {
            font_style: rule.font_style,
            foreground_id: rule.foreground,
            background_id: rule.background,
        })
    }

    fn defaults(&self) -> StyleAttributes {
        self.defaults
    }
}
