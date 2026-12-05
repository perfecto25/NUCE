//! Color themes: include chains, registry defaults, token colors and font styles.

mod common;

use std::borrow::Cow;
use std::sync::Arc;

use common::MemorySource;
use nuce_syntax::theme::{ThemeType, builtin_themes};
use nuce_syntax::{AssetSource, Color, ColorTheme, FontStyle, Registry};

fn hex(theme: &ColorTheme, key: &str) -> Option<String> {
    theme.color(key).map(Color::to_hex)
}

// spec: syntax-highlighting/color-themes-and-token-colors
#[test]
fn all_ten_built_in_themes_load_by_label() {
    let labels = [
        "Dark 2026",
        "Dark Modern",
        "Dark+",
        "Light 2026",
        "Light Modern",
        "Light+",
        "Visual Studio Dark",
        "Visual Studio Light",
        "Default High Contrast",
        "Default High Contrast Light",
    ];
    for label in labels {
        let theme = ColorTheme::load(label).unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!(theme.id(), label);
    }
    assert_eq!(builtin_themes().len(), 10);
    // The display labels load too.
    assert_eq!(
        ColorTheme::load("Dark (Visual Studio)").unwrap().id(),
        "Visual Studio Dark"
    );
    assert!(ColorTheme::load("No such theme").is_err());
    assert_eq!(ColorTheme::default().id(), "Dark 2026");
    assert_eq!(
        ColorTheme::load("Default High Contrast")
            .unwrap()
            .theme_type(),
        ThemeType::HcDark
    );
    assert_eq!(
        ColorTheme::load("Light+").unwrap().theme_type(),
        ThemeType::Light
    );
    assert_eq!(
        ColorTheme::load("Default High Contrast Light")
            .unwrap()
            .theme_type(),
        ThemeType::HcLight
    );
}

// spec: syntax-highlighting/color-themes-and-token-colors
#[test]
fn include_chain() {
    let theme = ColorTheme::load("Dark 2026").unwrap();
    // From `2026-dark.json`, which overrides `dark_modern.json`'s `#1F1F1F`.
    assert_eq!(hex(&theme, "editor.background").as_deref(), Some("#121314"));
    assert!(theme.defines("editor.background"));
    // Set only in `dark_modern.json`.
    assert_eq!(
        hex(&theme, "button.secondaryForeground").as_deref(),
        Some("#CCCCCC")
    );
    assert!(theme.defines("button.secondaryForeground"));
    // The default foreground and background come from `editor.foreground`/`editor.background`.
    assert_eq!(theme.default_foreground().to_hex(), "#BBBEBF");
    assert_eq!(theme.default_background().to_hex(), "#121314");
    // Not set in any file of the chain.
    assert!(!theme.defines("editor.lineHighlightBorder"));
}

// spec: syntax-highlighting/color-themes-and-token-colors
#[test]
fn registry_default_for_a_missing_key_in_loaded_themes() {
    // (key, theme, expected): none of these keys is set by any file of the theme's chain.
    let cases = [
        ("editorCursor.foreground", "Dark Modern", "#AEAFAD"),
        ("editor.selectionBackground", "Dark Modern", "#264F78"),
        // Half of the theme's own selection color (`#FFFFFF`, hcDark factor 0.7).
        (
            "editor.inactiveSelectionBackground",
            "Default High Contrast",
            "#FFFFFFB3",
        ),
        // Through the deprecated key to the theme's own `editorWhitespace.foreground`.
        ("editorIndentGuide.background", "Dark 2026", "#8C8C8C4D"),
        ("editor.lineHighlightBorder", "Dark Modern", "#282828"),
        (
            "editor.rangeHighlightBackground",
            "Dark Modern",
            "#FFFFFF0B",
        ),
        ("scrollbarSlider.background", "Dark Modern", "#79797966"),
        ("editorCursor.foreground", "Light Modern", "#000000"),
        ("editor.selectionBackground", "Light Modern", "#ADD6FF"),
        ("editor.lineHighlightBorder", "Light Modern", "#EEEEEE"),
        (
            "scrollbarSlider.activeBackground",
            "Light Modern",
            "#00000099",
        ),
        (
            "editorCursor.foreground",
            "Default High Contrast",
            "#FFFFFF",
        ),
        (
            "editor.lineHighlightBorder",
            "Default High Contrast",
            "#F38518",
        ),
        (
            "editorCursor.foreground",
            "Default High Contrast Light",
            "#0F4A85",
        ),
        (
            "scrollbarSlider.hoverBackground",
            "Default High Contrast Light",
            "#0F4A85CC",
        ),
    ];
    for (key, label, want) in cases {
        let theme = ColorTheme::load(label).unwrap();
        assert!(!theme.defines(key), "{label} must not define {key}");
        assert_eq!(hex(&theme, key).as_deref(), Some(want), "{key} in {label}");
    }
}

// spec: syntax-highlighting/color-themes-and-token-colors
#[test]
fn registry_defaults_reference_the_themes_own_colors() {
    // `input.foreground` defaults to the theme's `foreground`, `quickInput.background` to its
    // `editorWidget.background`, and the inactive selection to half of the theme's selection.
    let hc_light = ColorTheme::load("Default High Contrast Light").unwrap();
    assert_eq!(
        hex(&hc_light, "editorIndentGuide.activeBackground1").as_deref(),
        Some("#CCCCCC")
    );
    assert_eq!(
        hex(&hc_light, "quickInput.background").as_deref(),
        Some("#FFFFFF")
    );
    // Dark Modern sets `editorWidget.background`, which `quickInput.background` follows only
    // when it does not set its own.
    let dark_modern = ColorTheme::load("Dark Modern").unwrap();
    assert_eq!(
        hex(&dark_modern, "quickInput.background").as_deref(),
        Some("#222222")
    );
    assert_eq!(
        hex(&dark_modern, "editorCursor.foreground").as_deref(),
        Some("#AEAFAD")
    );
    // A theme's own `foreground` shows through `input.foreground` when the theme does not set
    // `input.foreground`.
    let hc = ColorTheme::load("Default High Contrast").unwrap();
    assert!(!hc.defines("input.foreground"));
    assert_eq!(hex(&hc, "input.foreground"), hex(&hc, "foreground"));
    let custom = ColorTheme::unloaded(ThemeType::Dark);
    assert_eq!(hex(&custom, "foreground").as_deref(), Some("#CCCCCC"));
    assert_eq!(hex(&custom, "no.such.key"), None);
}

/// Every key the editor reads, with its registry default per theme type, evaluated by hand from
/// the VS Code 1.149.0 color registry: `[dark, light, hcDark, hcLight]`. `None` is a `null`
/// default.
const EDITOR_DEFAULTS: &[(&str, [Option<&str>; 4])] = &[
    (
        "editor.background",
        [
            Some("#1E1E1E"),
            Some("#FFFFFF"),
            Some("#000000"),
            Some("#FFFFFF"),
        ],
    ),
    (
        "editor.foreground",
        [
            Some("#BBBBBB"),
            Some("#333333"),
            Some("#FFFFFF"),
            Some("#292929"),
        ],
    ),
    (
        "editorLineNumber.foreground",
        [
            Some("#858585"),
            Some("#237893"),
            Some("#FFFFFF"),
            Some("#292929"),
        ],
    ),
    (
        "editorLineNumber.activeForeground",
        [
            Some("#C6C6C6"),
            Some("#0B216F"),
            Some("#F38518"),
            Some("#006BBD"),
        ],
    ),
    (
        "editorCursor.foreground",
        [
            Some("#AEAFAD"),
            Some("#000000"),
            Some("#FFFFFF"),
            Some("#0F4A85"),
        ],
    ),
    (
        "editor.selectionBackground",
        [
            Some("#264F78"),
            Some("#ADD6FF"),
            Some("#F3F518"),
            Some("#0F4A85"),
        ],
    ),
    (
        "editor.inactiveSelectionBackground",
        [
            Some("#264F7880"),
            Some("#ADD6FF80"),
            Some("#F3F518B3"),
            Some("#0F4A8580"),
        ],
    ),
    (
        "editor.lineHighlightBorder",
        [
            Some("#282828"),
            Some("#EEEEEE"),
            Some("#F38518"),
            Some("#0F4A85"),
        ],
    ),
    ("editor.lineHighlightBackground", [None, None, None, None]),
    (
        "editor.inactiveLineHighlightBackground",
        [None, None, None, None],
    ),
    (
        "editorIndentGuide.background1",
        [
            Some("#E3E4E229"),
            Some("#33333333"),
            Some("#E3E4E229"),
            Some("#CCCCCC"),
        ],
    ),
    (
        "editorIndentGuide.activeBackground1",
        [
            Some("#E3E4E229"),
            Some("#33333333"),
            Some("#E3E4E229"),
            Some("#CCCCCC"),
        ],
    ),
    (
        "editor.rangeHighlightBackground",
        [Some("#FFFFFF0B"), Some("#FDFF0033"), None, None],
    ),
    (
        "scrollbarSlider.background",
        [
            Some("#79797966"),
            Some("#64646466"),
            Some("#6FC3DF99"),
            Some("#0F4A8566"),
        ],
    ),
    (
        "scrollbarSlider.hoverBackground",
        [
            Some("#646464B3"),
            Some("#646464B3"),
            Some("#6FC3DFCC"),
            Some("#0F4A85CC"),
        ],
    ),
    (
        "scrollbarSlider.activeBackground",
        [
            Some("#BFBFBF66"),
            Some("#00000099"),
            Some("#6FC3DF"),
            Some("#0F4A85"),
        ],
    ),
    (
        "quickInput.background",
        [
            Some("#252526"),
            Some("#F3F3F3"),
            Some("#0C141F"),
            Some("#FFFFFF"),
        ],
    ),
    (
        "widget.border",
        [None, None, Some("#6FC3DF"), Some("#0F4A85")],
    ),
    (
        "input.background",
        [
            Some("#3C3C3C"),
            Some("#FFFFFF"),
            Some("#000000"),
            Some("#FFFFFF"),
        ],
    ),
    (
        "input.border",
        [None, None, Some("#6FC3DF"), Some("#0F4A85")],
    ),
    (
        "input.foreground",
        [
            Some("#CCCCCC"),
            Some("#616161"),
            Some("#FFFFFF"),
            Some("#292929"),
        ],
    ),
];

// spec: syntax-highlighting/color-themes-and-token-colors
#[test]
fn registry_defaults_for_every_editor_key_and_theme_type() {
    let types = [
        ("dark", ThemeType::Dark),
        ("light", ThemeType::Light),
        ("hcDark", ThemeType::HcDark),
        ("hcLight", ThemeType::HcLight),
    ];
    assert_eq!(EDITOR_DEFAULTS.len(), 21);
    for (key, expected) in EDITOR_DEFAULTS {
        for (i, (name, ty)) in types.iter().enumerate() {
            let theme = ColorTheme::unloaded(*ty);
            assert!(!theme.defines(key));
            assert_eq!(
                hex(&theme, key).as_deref(),
                expected[i],
                "{key} for the {name} theme type"
            );
        }
    }
}

/// An in-memory theme and grammar source for the font style scenario.
struct FontStyleSource {
    base: MemorySource,
}

impl AssetSource for FontStyleSource {
    fn grammar(&self, scope: &str) -> Option<Cow<'static, [u8]>> {
        self.base.grammar(scope)
    }
    fn language_configuration(&self, _: &str) -> Option<Cow<'static, [u8]>> {
        None
    }
    fn theme(&self, file: &str) -> Option<Cow<'static, [u8]>> {
        (file == "t.json").then(|| {
            Cow::Borrowed(
                &br##"{"colors":{"editor.foreground":"#111111","editor.background":"#EEEEEE"},
                "tokenColors":[
                  {"scope":"markup.bold","settings":{"fontStyle":"bold","foreground":"#FF0000"}},
                  {"scope":"markup.bold markup.italic","settings":{"fontStyle":"italic"}},
                  {"scope":"markup.reset","settings":{"fontStyle":""}},
                  {"scope":"markup.ul","settings":{"fontStyle":"underline strikethrough"}},
                  {"scope":"markup.late, markup.late","settings":{"foreground":"#00FF00"}},
                  {"scope":"markup.late","settings":{"foreground":"#0000FF"}},
                  {"scope":"kw","settings":{"foreground":"#010101"}},
                  {"scope":"outer kw","settings":{"foreground":"#020202"}},
                  {"scope":"outer > kw","settings":{"foreground":"#030303"}}
                ]}"##[..],
            )
        })
    }
    fn languages(&self) -> Option<Cow<'static, [u8]>> {
        self.base.languages()
    }
    fn themes(&self) -> Option<Cow<'static, [u8]>> {
        Some(Cow::Borrowed(
            &br#"[{"id":"T","label":"T","uiTheme":"vs-dark","path":"t.json"}]"#[..],
        ))
    }
}

/// Tokenizes one line `name text` where each word's token takes the scopes of the grammar rule
/// named after it, and returns the style of the token with `text`.
fn style_of_scopes(scope_names: &str) -> (Color, FontStyle) {
    let grammar =
        format!(r#"{{"scopeName":"text.t","patterns":[{{"match":"x","name":"{scope_names}"}}]}}"#);
    let mut base = MemorySource::default();
    base.grammars.insert("text.t".into(), grammar.into_bytes());
    base.languages = Some(
        br#"{"languages":[{"id":"t"}],"grammars":[{"language":"t","scopeName":"text.t","path":"x"}]}"#
            .to_vec(),
    );
    let source: Arc<dyn AssetSource> = Arc::new(FontStyleSource { base });
    let theme = ColorTheme::load_from(std::slice::from_ref(&source), "T").unwrap();
    let registry = Registry::new(vec![source]);
    registry.set_theme(theme.provider());
    let g = registry.grammar_for_scope("text.t").unwrap();
    let r = g.tokenize_line2("x", &g.initial_state(), None);
    // The token at offset 0.
    theme.token_style(r.tokens[1])
}

// spec: syntax-highlighting/color-themes-and-token-colors
#[test]
fn font_style_resolution() {
    // `markup.bold markup.italic` matches the second rule, whose fontStyle replaces bold.
    let (_, style) = style_of_scopes("markup.bold markup.italic");
    assert_eq!(style, FontStyle::ITALIC);
    // `markup.bold` alone is bold, and keeps its color.
    let (color, style) = style_of_scopes("markup.bold");
    assert_eq!(style, FontStyle::BOLD);
    assert_eq!(color.to_hex(), "#FF0000");
    // The italic rule does not match without its parent.
    let (_, style) = style_of_scopes("markup.italic");
    assert_eq!(style, FontStyle::NONE);
}

// spec: syntax-highlighting/color-themes-and-token-colors
#[test]
fn font_style_reset_flags_and_rule_order() {
    // `""` resets an inherited style.
    let (_, style) = style_of_scopes("markup.bold markup.reset");
    assert_eq!(style, FontStyle::NONE);
    // Underline and strikethrough combine.
    let (_, style) = style_of_scopes("markup.ul");
    assert!(style.underline() && style.strikethrough() && !style.bold() && !style.italic());
    // The last rule wins on equal specificity, and the default foreground is the fallback.
    let (color, _) = style_of_scopes("markup.late");
    assert_eq!(color.to_hex(), "#0000FF");
    let (color, style) = style_of_scopes("other.thing");
    assert_eq!(color.to_hex(), "#111111");
    assert_eq!(style, FontStyle::NONE);
}

// spec: syntax-highlighting/color-themes-and-token-colors
#[test]
fn parent_scope_specificity() {
    // A bare scope, a descendant selector and a child combinator, most specific first.
    assert_eq!(style_of_scopes("kw").0.to_hex(), "#010101");
    assert_eq!(style_of_scopes("outer mid kw").0.to_hex(), "#020202");
    assert_eq!(style_of_scopes("outer kw").0.to_hex(), "#030303");
    // The parent must be an ancestor: `kw` inside something else is the bare rule.
    assert_eq!(style_of_scopes("other kw").0.to_hex(), "#010101");
}

// spec: syntax-highlighting/color-themes-and-token-colors
#[test]
fn token_colors_of_a_built_in_theme() {
    let theme = ColorTheme::load("Dark+").unwrap();
    let registry = Registry::new(vec![Arc::new(nuce_syntax::BuiltinSource)]);
    registry.set_theme(theme.provider());
    let g = registry.grammar_for_language("rust").unwrap();
    let r = g.tokenize_line2("fn main() {}", &g.initial_state(), None);
    // `fn` (storage.type) and `main` (entity.name.function) get different colors.
    let color_at = |pos: u32| {
        let mut meta = 0;
        for pair in r.tokens.chunks(2) {
            if pair[0] <= pos {
                meta = pair[1];
            }
        }
        theme.token_style(meta).0
    };
    assert_ne!(color_at(0), color_at(3));
    assert_eq!(color_at(3).to_hex(), "#DCDCAA");
}

#[test]
fn colors_that_are_reset_to_default_are_not_defined() {
    let source: Arc<dyn AssetSource> = Arc::new(ResetSource);
    let theme = ColorTheme::load_from(&[source], "R").unwrap();
    // `default` in the including theme removes the included value, back to the registry default.
    assert!(!theme.defines("editor.background"));
    assert_eq!(hex(&theme, "editor.background").as_deref(), Some("#1E1E1E"));
    assert_eq!(hex(&theme, "editor.foreground").as_deref(), Some("#ABCDEF"));
    // The overriding file's colors override key by key.
    assert_eq!(
        hex(&theme, "editorCursor.foreground").as_deref(),
        Some("#222222")
    );
}

struct ResetSource;

impl AssetSource for ResetSource {
    fn grammar(&self, _: &str) -> Option<Cow<'static, [u8]>> {
        None
    }
    fn language_configuration(&self, _: &str) -> Option<Cow<'static, [u8]>> {
        None
    }
    fn theme(&self, file: &str) -> Option<Cow<'static, [u8]>> {
        match file {
            "base.json" => Some(Cow::Borrowed(
                &br##"{"colors":{"editor.background":"#101010","editor.foreground":"#ABCDEF","editorCursor.foreground":"#111111"}}"##[..],
            )),
            "top.json" => Some(Cow::Borrowed(
                &br##"{"include":"./base.json","colors":{"editor.background":"default","editorCursor.foreground":"#222222"}}"##[..],
            )),
            _ => None,
        }
    }
    fn languages(&self) -> Option<Cow<'static, [u8]>> {
        None
    }
    fn themes(&self) -> Option<Cow<'static, [u8]>> {
        Some(Cow::Borrowed(
            &br#"[{"id":"R","label":"R","uiTheme":"vs-dark","path":"top.json"}]"#[..],
        ))
    }
}

// spec: syntax-highlighting/color-themes-and-token-colors
#[test]
fn default_token_rules_apply_unless_the_theme_defines_info_token() {
    let color_of = |theme: &ColorTheme, scope: &str| {
        let grammar =
            format!(r#"{{"scopeName":"text.t","patterns":[{{"match":"x","name":"{scope}"}}]}}"#);
        let mut base = MemorySource::default();
        base.grammars.insert("text.t".into(), grammar.into_bytes());
        let registry = Registry::new(vec![Arc::new(base)]);
        registry.set_theme(theme.provider());
        let g = registry.grammar_for_scope("text.t").unwrap();
        let r = g.tokenize_line2("x", &g.initial_state(), None);
        theme.token_style(r.tokens[1]).0.to_hex()
    };
    let dark = ColorTheme::load("Dark+").unwrap();
    let light = ColorTheme::load("Light+").unwrap();
    assert_eq!(color_of(&dark, "token.info-token"), "#6796E6");
    assert_eq!(color_of(&light, "token.info-token"), "#316BCD");
    assert_eq!(color_of(&dark, "token.error-token"), "#F44747");
    // A theme that defines `token.info-token` itself gets none of the four defaults.
    let source: Arc<dyn AssetSource> = Arc::new(FontStyleSource {
        base: MemorySource::default(),
    });
    let t = ColorTheme::load_from(std::slice::from_ref(&source), "T").unwrap();
    assert_eq!(color_of(&t, "token.warn-token"), "#CD9731");
    let src2: Arc<dyn AssetSource> = Arc::new(InfoSource);
    let t2 = ColorTheme::load_from(std::slice::from_ref(&src2), "I").unwrap();
    assert_eq!(color_of(&t2, "token.info-token"), "#123456");
    assert_eq!(color_of(&t2, "token.warn-token"), "#111111");
}

struct InfoSource;

impl AssetSource for InfoSource {
    fn grammar(&self, _: &str) -> Option<Cow<'static, [u8]>> {
        None
    }
    fn language_configuration(&self, _: &str) -> Option<Cow<'static, [u8]>> {
        None
    }
    fn theme(&self, _: &str) -> Option<Cow<'static, [u8]>> {
        Some(Cow::Borrowed(
            &br##"{"colors":{"editor.foreground":"#111111"},"tokenColors":[{"scope":"token.info-token","settings":{"foreground":"#123456"}}]}"##[..],
        ))
    }
    fn languages(&self) -> Option<Cow<'static, [u8]>> {
        None
    }
    fn themes(&self) -> Option<Cow<'static, [u8]>> {
        Some(Cow::Borrowed(
            &br#"[{"id":"I","label":"I","uiTheme":"vs-dark","path":"i.json"}]"#[..],
        ))
    }
}
