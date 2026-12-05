// Theme loading follows VS Code `colorThemeData.ts` (`_loadColorTheme`, `tokenColors`,
// `getColor`, `defines`, `getDefault`) (MIT, Copyright (c) Microsoft Corporation), 1.149.0.

//! Color themes: the built-in VS Code themes with their `include` chains, workbench colors with
//! color-registry defaults, and token colors resolved by vscode-textmate's theme matching.

mod defaults;
mod token_theme;

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use crate::color::{Color, FontStyle};
use crate::source::{AssetSource, BuiltinSource};
use crate::textmate::encoded::{font_style_of, foreground};
use crate::textmate::{ScopePath, StyleAttributes, ThemeProvider};

use defaults::ColorDefault;
pub use token_theme::{ScopeSpec, TokenColorRule, TokenTheme};

/// The default theme's label (VS Code 1.149 `workbench.colorTheme` default).
pub const DEFAULT_THEME: &str = "Dark 2026";

/// `ColorScheme`: how a theme's missing colors default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThemeType {
    Dark,
    Light,
    HcDark,
    HcLight,
}

impl ThemeType {
    /// From a `contributes.themes[].uiTheme` value.
    #[must_use]
    pub fn from_ui_theme(ui_theme: &str) -> Self {
        match ui_theme {
            "vs" => Self::Light,
            "hc-black" => Self::HcDark,
            "hc-light" => Self::HcLight,
            _ => Self::Dark,
        }
    }
}

/// One entry of `themes.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeInfo {
    /// The settings id (`workbench.colorTheme` value), such as `Visual Studio Dark`.
    pub id: String,
    /// The display label, such as `Dark (Visual Studio)`.
    pub label: String,
    pub ui_theme: String,
    /// The theme file name, such as `dark_vs.json`.
    pub path: String,
}

/// Why a theme could not be loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeError {
    /// No `themes.json` entry has this label or id.
    UnknownTheme(String),
    /// A theme file is missing or is not a JSON object.
    BadFile(String),
}

impl std::fmt::Display for ThemeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownTheme(n) => write!(f, "unknown color theme `{n}`"),
            Self::BadFile(n) => write!(f, "cannot read color theme file `{n}`"),
        }
    }
}

impl std::error::Error for ThemeError {}

fn themes_in(sources: &[Arc<dyn AssetSource>]) -> Vec<ThemeInfo> {
    let mut out = Vec::new();
    for source in sources {
        let Some(bytes) = source.themes() else {
            continue;
        };
        let Ok(Value::Array(items)) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        for item in &items {
            let text = |k: &str| item.get(k).and_then(Value::as_str).map(str::to_string);
            let (Some(path), Some(ui_theme)) = (text("path"), text("uiTheme")) else {
                continue;
            };
            let label = text("label").or_else(|| text("id"));
            let id = text("id").or_else(|| label.clone());
            if let (Some(id), Some(label)) = (id, label) {
                out.push(ThemeInfo {
                    id,
                    label,
                    ui_theme,
                    path,
                });
            }
        }
    }
    out
}

/// The built-in themes, in `themes.json` order.
#[must_use]
pub fn builtin_themes() -> Vec<ThemeInfo> {
    themes_in(&[Arc::new(BuiltinSource)])
}

/// A loaded color theme. Cloning copies the workbench color map and shares the token theme.
#[derive(Clone)]
pub struct ColorTheme {
    id: String,
    label: String,
    theme_type: ThemeType,
    /// Workbench colors set by some file of the include chain.
    colors: HashMap<String, Color>,
    token_theme: Arc<TokenTheme>,
}

impl std::fmt::Debug for ColorTheme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ColorTheme")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("theme_type", &self.theme_type)
            .finish_non_exhaustive()
    }
}

impl Default for ColorTheme {
    /// `Dark 2026`.
    ///
    /// # Panics
    /// If the built-in theme data is missing, which a test prevents.
    fn default() -> Self {
        Self::load(DEFAULT_THEME).expect("the built-in default theme loads")
    }
}

/// Collected while following the include chain.
#[derive(Default)]
struct Loaded {
    colors: HashMap<String, Color>,
    token_colors: Vec<Value>,
}

const MAX_INCLUDE_DEPTH: usize = 16;

fn load_file(
    sources: &[Arc<dyn AssetSource>],
    file: &str,
    depth: usize,
    out: &mut Loaded,
) -> Result<(), ThemeError> {
    let bad = || ThemeError::BadFile(file.to_string());
    if depth > MAX_INCLUDE_DEPTH {
        return Err(bad());
    }
    let name = file.strip_prefix("./").unwrap_or(file);
    let bytes = sources.iter().find_map(|s| s.theme(name)).ok_or_else(bad)?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| bad())?;
    let Value::Object(obj) = &value else {
        return Err(bad());
    };
    // Included themes first: the including file's colors override, its token colors append.
    if let Some(Value::String(include)) = obj.get("include") {
        load_file(sources, include, depth + 1, out)?;
    }
    if let Some(Value::Object(colors)) = obj.get("colors") {
        for (key, value) in colors {
            match value {
                // `DEFAULT_COLOR_CONFIG_VALUE`: reset to the registry default.
                Value::String(s) if s == "default" => {
                    out.colors.remove(key);
                }
                // `Color.fromHex` answers red for text it cannot parse.
                Value::String(s) => {
                    out.colors.insert(
                        key.clone(),
                        Color::from_hex(s).unwrap_or(Color::rgb(255, 0, 0)),
                    );
                }
                _ => {}
            }
        }
    }
    if let Some(Value::Array(rules)) = obj.get("tokenColors") {
        out.token_colors.extend(rules.iter().cloned());
    }
    Ok(())
}

/// `defaultThemeColors`: the `token.*-token` rules added when a theme has no
/// `token.info-token` rule (`colorThemeData.ts`).
fn default_token_rules(ty: ThemeType) -> [(&'static str, &'static str); 4] {
    match ty {
        ThemeType::Light | ThemeType::HcLight => [
            ("token.info-token", "#316bcd"),
            ("token.warn-token", "#cd9731"),
            ("token.error-token", "#cd3131"),
            ("token.debug-token", "#800080"),
        ],
        ThemeType::Dark => [
            ("token.info-token", "#6796e6"),
            ("token.warn-token", "#cd9731"),
            ("token.error-token", "#f44747"),
            ("token.debug-token", "#b267e6"),
        ],
        ThemeType::HcDark => [
            ("token.info-token", "#6796e6"),
            ("token.warn-token", "#008000"),
            ("token.error-token", "#FF0000"),
            ("token.debug-token", "#b267e6"),
        ],
    }
}

/// `addRule` of `ColorThemeData.tokenColors`: a rule without a scope is dropped, and colors
/// are normalized.
fn add_rule(rules: &mut Vec<TokenColorRule>, has_default_tokens: &mut bool, rule: TokenColorRule) {
    let keep = match &rule.scope {
        Some(ScopeSpec::One(s)) => !s.is_empty(),
        Some(ScopeSpec::Many(_)) => true,
        None => false,
    };
    if !keep {
        return;
    }
    if matches!(&rule.scope, Some(ScopeSpec::One(s)) if s == "token.info-token") {
        *has_default_tokens = true;
    }
    rules.push(TokenColorRule {
        foreground: rule
            .foreground
            .as_deref()
            .and_then(token_theme::normalize_color),
        background: rule
            .background
            .as_deref()
            .and_then(token_theme::normalize_color),
        ..rule
    });
}

impl ColorTheme {
    /// Loads a built-in theme by label or settings id (for example `Dark Modern`, or either
    /// `Dark (Visual Studio)` / `Visual Studio Dark`).
    ///
    /// # Errors
    /// [`ThemeError`] if the theme is unknown or a file of its include chain cannot be read.
    pub fn load(label: &str) -> Result<Self, ThemeError> {
        Self::load_from(&[Arc::new(BuiltinSource)], label)
    }

    /// Like [`ColorTheme::load`], over `sources` searched in order.
    ///
    /// # Errors
    /// See [`ColorTheme::load`].
    pub fn load_from(sources: &[Arc<dyn AssetSource>], label: &str) -> Result<Self, ThemeError> {
        let info = themes_in(sources)
            .into_iter()
            .find(|t| t.label == label)
            .or_else(|| themes_in(sources).into_iter().find(|t| t.id == label))
            .ok_or_else(|| ThemeError::UnknownTheme(label.to_string()))?;
        let mut loaded = Loaded::default();
        load_file(sources, &info.path, 0, &mut loaded)?;
        Ok(Self::build(
            info.id,
            info.label,
            ThemeType::from_ui_theme(&info.ui_theme),
            loaded,
        ))
    }

    /// A theme with no colors and no token rules: every color is the registry default for
    /// `theme_type` (VS Code's `createUnloadedThemeForThemeType`).
    #[must_use]
    pub fn unloaded(theme_type: ThemeType) -> Self {
        Self::build(String::new(), String::new(), theme_type, Loaded::default())
    }

    /// `ColorThemeData.tokenColors`: the default rule from `editor.foreground` and
    /// `editor.background` first, then the theme's rules, then the `token.*-token` defaults.
    fn build(id: String, label: String, theme_type: ThemeType, loaded: Loaded) -> Self {
        let mut theme = Self {
            id,
            label,
            theme_type,
            colors: loaded.colors,
            // Replaced below, once `color()` can answer for the default rule.
            token_theme: Arc::new(TokenTheme::new(&[])),
        };
        let fg = theme
            .color("editor.foreground")
            .and_then(|c| token_theme::normalize_color(&c.to_hex()));
        let bg = theme
            .color("editor.background")
            .and_then(|c| token_theme::normalize_color(&c.to_hex()));
        let mut rules = vec![TokenColorRule {
            scope: None,
            font_style: None,
            foreground: fg,
            background: bg,
        }];
        let mut has_default_tokens = false;
        for raw in &loaded.token_colors {
            if let Some(rule) = TokenColorRule::from_json(raw) {
                add_rule(&mut rules, &mut has_default_tokens, rule);
            }
        }
        if !has_default_tokens {
            for (scope, fg) in default_token_rules(theme_type) {
                add_rule(
                    &mut rules,
                    &mut has_default_tokens,
                    TokenColorRule {
                        scope: Some(ScopeSpec::One(scope.to_string())),
                        font_style: None,
                        foreground: Some(fg.to_string()),
                        background: None,
                    },
                );
            }
        }
        theme.token_theme = Arc::new(TokenTheme::new(&rules));
        theme
    }

    /// The settings id, such as `Dark Modern`.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The display label.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    #[must_use]
    pub fn theme_type(&self) -> ThemeType {
        self.theme_type
    }

    /// Whether some file in the include chain sets `key` (and none reset it to `default`).
    #[must_use]
    pub fn defines(&self, key: &str) -> bool {
        self.colors.contains_key(key)
    }

    /// The theme's color for `key`, or else the color-registry default for the theme's type.
    /// `None` if neither exists (a `null` default, or a key outside the defaults table).
    #[must_use]
    pub fn color(&self, key: &str) -> Option<Color> {
        if let Some(c) = self.colors.get(key) {
            return Some(*c);
        }
        let default = defaults::default_for(key, self.theme_type)?;
        match default {
            ColorDefault::Unset => None,
            ColorDefault::Ref(other) => self.color(other),
            ColorDefault::Transparent(other, factor) => {
                self.color(other).map(|c| c.transparent(factor))
            }
            ColorDefault::Hex(_) => default.constant(),
        }
    }

    /// The color and font style of token metadata (as produced by tokenizing with this theme).
    #[must_use]
    pub fn token_style(&self, metadata: u32) -> (Color, FontStyle) {
        self.token_theme.style_of(
            font_style_of(metadata).cast_unsigned(),
            foreground(metadata),
        )
    }

    /// The color map: the color of every foreground id in token metadata. Index 0 is unused,
    /// 1 is the default foreground and 2 the default background.
    #[must_use]
    pub fn color_map(&self) -> &[Color] {
        self.token_theme.color_map()
    }

    /// The default (no rule matched) foreground color.
    #[must_use]
    pub fn default_foreground(&self) -> Color {
        self.token_theme.color_map()[1]
    }

    /// The default background color.
    #[must_use]
    pub fn default_background(&self) -> Color {
        self.token_theme.color_map()[2]
    }

    /// The token theme to hand to `Registry::set_theme`.
    #[must_use]
    pub fn provider(&self) -> Arc<dyn ThemeProvider> {
        self.token_theme.clone()
    }
}

impl ThemeProvider for ColorTheme {
    fn theme_match(&self, path: ScopePath<'_>) -> Option<StyleAttributes> {
        self.token_theme.theme_match(path)
    }

    fn defaults(&self) -> StyleAttributes {
        self.token_theme.defaults()
    }
}
