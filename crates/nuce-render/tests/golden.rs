//! Golden-image tests. Images live in `tests/golden/expected/`; regenerate them with
//! `NUCE_UPDATE_GOLDENS=1 cargo test -p nuce-render --test golden` (then inspect the PNGs).
//!
//! Goldens are rendered on a software adapter (Mesa lavapipe on Linux CI) with only the
//! vendored fonts under `tests/golden/fonts/`, so they do not depend on installed fonts or GPU.
//! Comparison tolerance: +-2 per channel, with at most 0.1% of pixels allowed beyond that.

#![allow(clippy::unreadable_literal)] // 0xRRGGBB colors read best unseparated

mod common;

use nuce_render::{Color, Image, Rect, Scene, SpanStyle, TextStyle, codicon};

const BG: Color = Color::hex(0x1F1F1F);
const FG: Color = Color::hex(0xCCCCCC);

const TOLERANCE: u8 = 2;
const MAX_BAD_FRACTION: f64 = 0.001;

fn compare(name: &str, actual: &Image) {
    // Goldens are Linux/lavapipe-only: elsewhere the comparison runs but is non-blocking (the
    // result is printed, never asserted).
    let blocking = common::GOLDENS_COMPARABLE;
    let path = common::golden_dir()
        .join("expected")
        .join(format!("{name}.png"));
    if blocking && std::env::var_os("NUCE_UPDATE_GOLDENS").is_some_and(|v| v == "1") {
        common::write_png(&path, actual);
        eprintln!("updated golden {}", path.display());
        return;
    }
    if !path.exists() {
        assert!(
            !blocking,
            "missing golden {}; run with NUCE_UPDATE_GOLDENS=1 to create it",
            path.display()
        );
        eprintln!("non-blocking golden {name}: missing {}", path.display());
        return;
    }
    let expected = common::read_png(&path);
    if (actual.width, actual.height) != (expected.width, expected.height) {
        assert!(!blocking, "{name}: size differs from golden");
        eprintln!("non-blocking golden {name}: size differs from golden");
        return;
    }
    let bad = actual
        .pixels()
        .zip(expected.pixels())
        .filter(|(a, e)| {
            a.iter()
                .zip(e.iter())
                .any(|(a, e)| a.abs_diff(*e) > TOLERANCE)
        })
        .count();
    #[allow(clippy::cast_precision_loss)] // pixel counts are small
    let fraction = bad as f64 / f64::from(actual.width * actual.height);
    if !blocking {
        let verdict = if fraction > MAX_BAD_FRACTION {
            "DIFFERS"
        } else {
            "matches"
        };
        eprintln!(
            "non-blocking golden {name}: {verdict} ({bad} pixels, {:.3}%, tolerance +-{TOLERANCE}) \
             on a non-lavapipe adapter",
            fraction * 100.0
        );
        return;
    }
    if fraction > MAX_BAD_FRACTION {
        let out = common::golden_dir().join("output");
        common::write_png(&out.join(format!("{name}.png")), actual);
        panic!(
            "{name}: {bad} pixels ({:.3}%) differ by more than {TOLERANCE}; actual image written to {}",
            fraction * 100.0,
            out.display()
        );
    }
}

/// The golden text scene: Latin, CJK, Arabic, combining-mark and emoji samples in the
/// monospace and UI fonts at 13 px and 14 px (logical).
fn text_scene() -> Scene {
    const SAMPLES: [&str; 5] = [
        "Latin: The quick brown fox, fi fl 0123 {}[]()",
        "CJK: \u{4f60}\u{597d}\u{4e16}\u{754c} \u{65e5}\u{672c}\u{8a9e}",
        "Arabic: \u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645}",
        "Marks: e\u{301} a\u{308} n\u{303} o\u{302}\u{323} u\u{308}\u{304}",
        "Emoji: \u{1f600} \u{1f680} \u{1f44d} end",
    ];
    let mut scene = Scene::new(BG);
    let mut y = 20.0;
    for family in [common::MONO, common::SANS] {
        for size in [13.0, 14.0] {
            let style = TextStyle::new(family, size, FG);
            for sample in SAMPLES {
                scene.text(8.0, y, sample, &style);
                y += 20.0;
            }
            y += 6.0;
        }
    }
    scene
}

const TEXT_LOGICAL: (u32, u32) = (420, 440);

fn physical(logical: (u32, u32), scale: f64) -> (u32, u32) {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // small positive sizes
    let f = |v: u32| (f64::from(v) * scale).round() as u32;
    (f(logical.0), f(logical.1))
}

// spec: rendering/shaped-text-rendering
#[test]
fn golden_text_scale_1_0() {
    let Some(mut r) = common::software_renderer(common::golden_fonts()) else {
        return;
    };
    let img = r
        .render_offscreen(&text_scene(), physical(TEXT_LOGICAL, 1.0), 1.0)
        .unwrap();
    compare("text_scale_1_0", &img);
}

// spec: rendering/shaped-text-rendering
#[test]
fn golden_text_scale_2_0() {
    let Some(mut r) = common::software_renderer(common::golden_fonts()) else {
        return;
    };
    let img = r
        .render_offscreen(&text_scene(), physical(TEXT_LOGICAL, 2.0), 2.0)
        .unwrap();
    compare("text_scale_2_0", &img);
}

// spec: rendering/icon-font-glyphs
#[test]
fn golden_codicon_files() {
    let Some(mut r) = common::software_renderer(common::golden_fonts()) else {
        return;
    };
    let files = codicon::code_point("files").expect("`files` in the codicon mapping");
    let mut scene = Scene::new(BG);
    scene.icon(files, Rect::new(0.0, 0.0, 48.0, 48.0), 24.0, FG);
    let img = r.render_offscreen(&scene, (48, 48), 1.0).unwrap();
    // The glyph is drawn (not blank) and centered within a pixel or two.
    let ink: Vec<(u32, u32)> = (0..48)
        .flat_map(|y| (0..48).map(move |x| (x, y)))
        .filter(|&(x, y)| img.pixel(x, y) != [0x1F, 0x1F, 0x1F, 255])
        .collect();
    assert!(ink.len() > 40, "icon not drawn: {} ink pixels", ink.len());
    let (min_x, max_x) = ink
        .iter()
        .fold((48, 0), |(lo, hi), p| (lo.min(p.0), hi.max(p.0)));
    let (min_y, max_y) = ink
        .iter()
        .fold((48, 0), |(lo, hi), p| (lo.min(p.1), hi.max(p.1)));
    assert!(min_x.abs_diff(47 - max_x) <= 2, "x {min_x}..{max_x}");
    assert!(min_y.abs_diff(47 - max_y) <= 2, "y {min_y}..{max_y}");
    compare("codicon_files", &img);
}

/// A small scene used at several scale factors.
fn hidpi_scene() -> Scene {
    let mut scene = Scene::new(BG);
    scene.rect_with_border(
        Rect::new(8.0, 8.0, 144.0, 84.0),
        Color::hex(0x252526),
        1.0,
        Color::hex(0x2B2B2B),
    );
    scene.icon(
        codicon::code_point("files").unwrap(),
        Rect::new(16.0, 16.0, 32.0, 32.0),
        16.0,
        FG,
    );
    scene.text(
        60.0,
        36.0,
        "Nuce 13px",
        &TextStyle::new(common::SANS, 13.0, FG),
    );
    scene.text(
        16.0,
        74.0,
        "fn main() { 42 }",
        &TextStyle::new(common::MONO, 14.0, Color::hex(0x569CD6)),
    );
    scene
}

const HIDPI_LOGICAL: (u32, u32) = (160, 100);

fn hidpi(scale: f64) -> Option<Image> {
    let mut r = common::software_renderer(common::golden_fonts())?;
    Some(
        r.render_offscreen(&hidpi_scene(), physical(HIDPI_LOGICAL, scale), scale)
            .unwrap(),
    )
}

// spec: rendering/scale-factor-correctness
#[test]
fn hidpi_scale_1_0() {
    let Some(img) = hidpi(1.0) else { return };
    assert_eq!((img.width, img.height), (160, 100));
    compare("hidpi_1_0", &img);
}

// spec: rendering/scale-factor-correctness
#[test]
fn hidpi_scale_1_5() {
    let Some(img) = hidpi(1.5) else { return };
    assert_eq!((img.width, img.height), (240, 150));
    compare("hidpi_1_5", &img);
}

// spec: rendering/scale-factor-correctness
#[test]
fn hidpi_scale_2_0() {
    let Some(img) = hidpi(2.0) else { return };
    assert_eq!((img.width, img.height), (320, 200));
    compare("hidpi_2_0", &img);
}

// spec: rendering/scale-factor-correctness
#[test]
fn hidpi_output_is_re_rasterized_not_resampled() {
    let (Some(one), Some(two)) = (hidpi(1.0), hidpi(2.0)) else {
        return;
    };
    // Nearest-neighbor upscale of the 1.0 image to 2.0 size.
    let mut differing = 0usize;
    for y in 0..two.height {
        for x in 0..two.width {
            let a = two.pixel(x, y);
            let b = one.pixel(x / 2, y / 2);
            if a.iter()
                .zip(b.iter())
                .any(|(a, b)| a.abs_diff(*b) > TOLERANCE)
            {
                differing += 1;
            }
        }
    }
    assert!(
        differing > 200,
        "2.0 output looks like a resampled 1.0 image ({differing} differing pixels)"
    );
}

/// Golden styled scene: regular, bold, italic, bold italic, underline and strikethrough in the
/// vendored fonts at 14 px (Noto Sans Mono has no italic, so its italic falls back to regular).
#[allow(clippy::too_many_lines)] // one declarative scene
fn styled_scene() -> Scene {
    let plain = SpanStyle::new(FG);
    let bold = SpanStyle {
        bold: true,
        ..plain
    };
    let italic = SpanStyle {
        italic: true,
        ..plain
    };
    let both = SpanStyle {
        bold: true,
        italic: true,
        ..plain
    };
    let under = SpanStyle {
        underline: true,
        color: Color::hex(0x4EC9B0),
        ..plain
    };
    let strike = SpanStyle {
        strikethrough: true,
        color: Color::hex(0xCE9178),
        ..plain
    };
    let all = SpanStyle {
        bold: true,
        italic: true,
        underline: true,
        strikethrough: true,
        color: Color::hex(0xDCDCAA),
    };
    let mut scene = Scene::new(BG);
    let sans = "Regular Bold Italic BoldItalic";
    scene.styled_text(
        8.0,
        20.0,
        sans,
        common::SANS,
        14.0,
        &[
            (0..8, plain),
            (8..13, bold),
            (13..20, italic),
            (20..30, both),
        ],
    );
    let mono = "regular bold italic both";
    scene.styled_text(
        8.0,
        44.0,
        mono,
        common::MONO,
        14.0,
        &[
            (0..8, plain),
            (8..13, bold),
            (13..20, italic),
            (20..24, both),
        ],
    );
    let deco = "plain under strike all";
    scene.styled_text(
        8.0,
        68.0,
        deco,
        common::SANS,
        14.0,
        &[
            (0..6, plain),
            (6..12, under),
            (12..19, strike),
            (19..22, all),
        ],
    );
    let code = "let x = \"hi\";";
    scene.styled_text(
        8.0,
        92.0,
        code,
        common::MONO,
        14.0,
        &[
            (
                0..3,
                SpanStyle {
                    color: Color::hex(0x569CD6),
                    ..plain
                },
            ),
            (3..8, plain),
            (
                8..12,
                SpanStyle {
                    color: Color::hex(0xCE9178),
                    ..plain
                },
            ),
            (12..13, plain),
        ],
    );
    scene
}

const STYLED_LOGICAL: (u32, u32) = (240, 104);

// spec: rendering/styled-text-runs
#[test]
fn golden_styled_text_scale_1_0() {
    let Some(mut r) = common::software_renderer(common::styled_golden_fonts()) else {
        return;
    };
    let img = r
        .render_offscreen(&styled_scene(), physical(STYLED_LOGICAL, 1.0), 1.0)
        .unwrap();
    compare("styled_text_1_0", &img);
}

// spec: rendering/styled-text-runs
#[test]
fn golden_styled_text_scale_2_0() {
    let Some(mut r) = common::software_renderer(common::styled_golden_fonts()) else {
        return;
    };
    let img = r
        .render_offscreen(&styled_scene(), physical(STYLED_LOGICAL, 2.0), 2.0)
        .unwrap();
    compare("styled_text_2_0", &img);
}
