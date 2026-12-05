//! Styled text run tests: positions, face selection and decoration geometry. Golden images are
//! in `golden.rs`.

#![allow(clippy::unreadable_literal)] // 0xRRGGBB colors read best unseparated

mod common;

use std::ops::Range;

use nuce_render::{Color, FontLoader, Fonts, Image, Item, Scene, SpanStyle};

const BG: Color = Color::rgb(0, 0, 0);
const RED: Color = Color::rgb(255, 0, 0);
const GREEN: Color = Color::rgb(0, 255, 0);
const BLUE: Color = Color::rgb(0, 0, 255);

fn fonts() -> Fonts {
    FontLoader::spawn(common::styled_golden_fonts()).join(None)
}

fn span(color: Color) -> SpanStyle {
    SpanStyle::new(color)
}

fn run(family: &str, text: &str, spans: &[(Range<usize>, SpanStyle)]) -> Scene {
    let mut scene = Scene::new(BG);
    scene.styled_text(10.0, 30.0, text, family, 14.0, spans);
    scene
}

fn render(config: nuce_render::FontConfig, scene: &Scene, scale: f64) -> Option<Image> {
    let mut r = common::renderer(config)?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // small sizes
    let size = ((160.0 * scale) as u32, (50.0 * scale) as u32);
    Some(r.render_offscreen(scene, size, scale).unwrap())
}

fn ink(img: &Image) -> Vec<(u32, u32, [u8; 4])> {
    (0..img.height)
        .flat_map(|y| (0..img.width).map(move |x| (x, y)))
        .map(|(x, y)| (x, y, img.pixel(x, y)))
        .filter(|(_, _, p)| *p != [0, 0, 0, 255])
        .collect()
}

/// Per-pixel coverage: the brightest channel, which equals the glyph alpha for pure colors.
fn coverage(img: &Image) -> Vec<u8> {
    img.pixels().map(|p| p[0].max(p[1]).max(p[2])).collect()
}

// spec: rendering/styled-text-runs
#[test]
fn ranges_colored_without_reshaping() {
    let text = "let x = \"hi\";";
    let spans = [
        (0..3, span(RED)),
        (3..8, span(BLUE)),
        (8..12, span(GREEN)),
        (12..13, span(BLUE)),
    ];
    let single = [(0..13, span(RED))];
    let config = common::styled_golden_fonts;
    let Some(multi_img) = render(config(), &run(common::MONO, text, &spans), 1.0) else {
        return;
    };
    let single_img = render(config(), &run(common::MONO, text, &single), 1.0).unwrap();
    // Same glyphs at the same positions: the coverage images are identical.
    assert_eq!(coverage(&multi_img), coverage(&single_img));
    assert!(
        coverage(&single_img).iter().any(|c| *c > 0),
        "nothing drawn"
    );

    // Each glyph's lit pixels are only in its own span's color (1 px tolerance at the edges).
    let mut f = fonts();
    for c in f.shape_clusters(text, common::MONO, 14.0) {
        let (_, color) = spans
            .iter()
            .map(|(r, st)| (r, st.color))
            .find(|(r, _)| r.contains(&c.start))
            .unwrap();
        let own = color.to_array_for_test();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // small pixel columns
        let (x0, x1) = ((10.0 + c.x) as u32 + 1, (10.0 + c.x + c.w) as u32);
        for x in x0..x1.max(x0) {
            for y in 0..multi_img.height {
                let p = multi_img.pixel(x, y);
                for ch in 0..3 {
                    assert!(
                        own[ch] != 0 || p[ch] == 0,
                        "glyph at byte {} has foreign color {p:?} at ({x},{y})",
                        c.start
                    );
                }
            }
        }
    }
    // The three colors are all present.
    let any = |ch: usize| multi_img.pixels().any(|p| p[ch] > 0);
    assert!(any(0) && any(1) && any(2));

    // The scene keeps the spans verbatim.
    let scene = run(common::MONO, text, &spans);
    assert!(matches!(&scene.commands()[0], Item::StyledText { spans, .. } if spans.len() == 4));
}

// spec: rendering/styled-text-runs
#[test]
fn colors_follow_the_span_covering_each_glyph() {
    let text = "ab";
    let spans = [(0..1, span(RED)), (1..2, span(BLUE))];
    let Some(img) = render(
        common::styled_golden_fonts(),
        &run(common::MONO, text, &spans),
        1.0,
    ) else {
        return;
    };
    let pixels = ink(&img);
    let reddish = pixels.iter().filter(|(_, _, p)| p[0] > 0 && p[2] == 0);
    let bluish = pixels.iter().filter(|(_, _, p)| p[2] > 0 && p[0] == 0);
    let max_red_x = reddish.map(|p| p.0).max().unwrap();
    let min_blue_x = bluish.map(|p| p.0).min().unwrap();
    assert!(max_red_x < min_blue_x + 2, "{max_red_x} {min_blue_x}");
    assert!(pixels.iter().all(|(_, _, p)| p[1] == 0));
}

// spec: rendering/styled-text-runs
#[test]
fn bold_and_italic_use_their_own_faces() {
    let mut f = fonts();
    let text = "Hamburg";
    let plain = f.shape_clusters(text, common::SANS, 14.0);
    let italic = SpanStyle {
        italic: true,
        ..span(RED)
    };
    let styled = f.shape_clusters_styled(text, common::SANS, 14.0, &[(0..text.len(), italic)]);
    // Noto Sans Italic has different advances than Noto Sans Regular.
    assert!(
        plain
            .iter()
            .zip(&styled)
            .any(|(a, b)| (a.w - b.w).abs() > 0.01),
        "italic did not select the italic face"
    );
    let regular_img = render(
        common::styled_golden_fonts(),
        &run(common::MONO, text, &[(0..7, span(RED))]),
        1.0,
    );
    let bold_img = render(
        common::styled_golden_fonts(),
        &run(
            common::MONO,
            text,
            &[(
                0..7,
                SpanStyle {
                    bold: true,
                    ..span(RED)
                },
            )],
        ),
        1.0,
    );
    if let (Some(a), Some(b)) = (regular_img, bold_img) {
        let weight = |i: &Image| ink(i).iter().map(|(_, _, p)| u32::from(p[0])).sum::<u32>();
        assert!(weight(&b) > weight(&a), "bold is not heavier than regular");
    }
}

// spec: rendering/styled-text-runs
#[test]
fn missing_italic_face_falls_back_to_regular() {
    // Noto Sans Mono has no italic face (the bold one is loaded, which must not matter).
    let text = "Hamburg {}";
    let italic = SpanStyle {
        italic: true,
        ..span(RED)
    };
    let mut f = fonts();
    let plain = f.shape_clusters(text, common::MONO, 14.0);
    let styled = f.shape_clusters_styled(text, common::MONO, 14.0, &[(0..text.len(), italic)]);
    assert_eq!(plain, styled);
    assert!(
        f.shape_info(text, common::MONO, 14.0)
            .iter()
            .all(|g| g.glyph_id != 0),
        "a glyph is missing"
    );
    let a = render(
        common::styled_golden_fonts(),
        &run(common::MONO, text, &[(0..text.len(), span(RED))]),
        1.0,
    );
    let b = render(
        common::styled_golden_fonts(),
        &run(common::MONO, text, &[(0..text.len(), italic)]),
        1.0,
    );
    if let (Some(a), Some(b)) = (a, b) {
        assert_eq!(a.rgba, b.rgba, "regular face expected");
        assert!(!ink(&a).is_empty(), "nothing drawn");
        assert!(
            ink(&b).iter().all(|(_, _, p)| p[1] == 0 && p[2] == 0),
            "pixels outside the range's color"
        );
    }
    // Bold in a configuration without any bold face also draws the regular face.
    let bold = SpanStyle {
        bold: true,
        ..span(RED)
    };
    let a = render(
        common::golden_fonts(),
        &run(common::MONO, text, &[(0..text.len(), span(RED))]),
        1.0,
    );
    let b = render(
        common::golden_fonts(),
        &run(common::MONO, text, &[(0..text.len(), bold)]),
        1.0,
    );
    if let (Some(a), Some(b)) = (a, b) {
        assert_eq!(a.rgba, b.rgba, "regular face expected");
    }
}

// spec: rendering/styled-text-runs
#[test]
fn bold_without_a_bold_face_does_not_pick_bold_italic() {
    // Noto Sans has Bold Italic here but no Bold; the regular face must be used.
    let mut config = common::golden_fonts();
    config.sources.push(nuce_render::FontSource::Path(
        common::golden_dir().join("fonts/NotoSans-BoldItalic-subset.ttf"),
    ));
    let text = "Hamburg {}";
    let bold = SpanStyle {
        bold: true,
        ..span(RED)
    };
    let a = render(
        config.clone(),
        &run(common::SANS, text, &[(0..text.len(), span(RED))]),
        1.0,
    );
    let b = render(
        config,
        &run(common::SANS, text, &[(0..text.len(), bold)]),
        1.0,
    );
    if let (Some(a), Some(b)) = (a, b) {
        assert_eq!(a.rgba, b.rgba, "regular face expected");
        assert!(!ink(&a).is_empty(), "nothing drawn");
    }
}

/// Rows (y) where every pixel of `x0..x1` is exactly `color`.
fn solid_rows(img: &Image, x0: u32, x1: u32, color: Color) -> Vec<u32> {
    (0..img.height)
        .filter(|&y| (x0..x1).all(|x| img.pixel(x, y) == color.to_array_for_test()))
        .collect()
}

trait ToArray {
    fn to_array_for_test(self) -> [u8; 4];
}
impl ToArray for Color {
    fn to_array_for_test(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

// spec: rendering/styled-text-runs
#[test]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)] // small pixel coordinates
fn underline_and_strikethrough_are_lines_at_font_positions() {
    // Noto Sans Mono: underline top 0.1 em below the baseline, x-height 0.536 em.
    let text = "xxxx";
    for scale in [1.0_f64, 2.0] {
        let deco = SpanStyle {
            underline: true,
            strikethrough: true,
            ..span(RED)
        };
        let Some(img) = render(
            common::styled_golden_fonts(),
            &run(common::MONO, text, &[(0..4, deco)]),
            scale,
        ) else {
            return;
        };
        let s = scale as f32;
        let baseline = 30.0 * s;
        // Four monospace glyphs of 0.6 em: the lines span the run; test an inner part.
        let (x0, x1) = (
            (10.0 * s) as u32 + 2,
            (10.0 * s + 4.0 * 14.0 * 0.6 * s) as u32 - 2,
        );
        let rows = solid_rows(&img, x0, x1, RED);
        assert!(!rows.is_empty(), "no solid lines at scale {scale}");
        let under: Vec<_> = rows
            .iter()
            .copied()
            .filter(|&y| y as f32 >= baseline)
            .collect();
        let strike: Vec<_> = rows
            .iter()
            .copied()
            .filter(|&y| (y as f32) < baseline)
            .collect();
        assert!(!under.is_empty(), "no underline at scale {scale}");
        assert!(!strike.is_empty(), "no strikethrough at scale {scale}");
        // Underline: the font's post table puts the top of the stroke 100/1000 em below the
        // baseline (Noto Sans Mono, 14 px), within one device pixel.
        let ux = under[0] as f32 - baseline;
        let expected = 0.1 * 14.0 * s;
        assert!(
            (ux - expected).abs() <= 1.0,
            "underline at {ux}, expected {expected}"
        );
        // Strikethrough: around half the x-height above the baseline.
        let sy = baseline - strike[0] as f32;
        let half = 0.536 * 14.0 * s / 2.0;
        assert!((sy - half).abs() <= 1.5 * s, "strike {sy} vs {half}");
    }
}

// spec: rendering/styled-text-runs
#[test]
fn decorations_are_at_least_one_device_pixel_thick() {
    // A tiny size makes the font's stroke thinner than one pixel.
    let mut scene = Scene::new(BG);
    let deco = SpanStyle {
        underline: true,
        ..span(RED)
    };
    scene.styled_text(10.0, 20.0, "xxxx", common::MONO, 6.0, &[(0..4, deco)]);
    let Some(img) = render(common::styled_golden_fonts(), &scene, 1.0) else {
        return;
    };
    let rows = solid_rows(&img, 12, 20, RED);
    assert!(!rows.is_empty(), "underline thinner than a device pixel");
}
