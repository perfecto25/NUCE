//! Offscreen rendering tests: GPU context, quads and borders, headless operation.

#![allow(clippy::unreadable_literal)] // 0xRRGGBB colors read best unseparated

mod common;

use nuce_render::{Color, FontConfig, Rect, Scene};

const BG: Color = Color::hex(0x1F1F1F);

fn rgba(c: Color) -> [u8; 4] {
    [c.r, c.g, c.b, c.a]
}

// spec: rendering/offscreen-rendering
#[test]
fn clear_color_reads_back() {
    let Some(mut r) = common::renderer(FontConfig::default()) else {
        return;
    };
    let img = r
        .render_offscreen(&Scene::new(Color::hex(0x336699)), (16, 8), 1.0)
        .unwrap();
    assert_eq!((img.width, img.height), (16, 8));
    assert_eq!(img.rgba.len(), 16 * 8 * 4);
    for y in 0..8 {
        for x in 0..16 {
            assert_eq!(img.pixel(x, y), [0x33, 0x66, 0x99, 255], "({x},{y})");
        }
    }
}

// spec: rendering/solid-rectangles-and-borders
#[test]
fn one_pixel_border_is_pixel_exact() {
    let Some(mut r) = common::renderer(FontConfig::default()) else {
        return;
    };
    let border = Color::hex(0x2B2B2B);
    let mut scene = Scene::new(BG);
    scene.border(Rect::new(10.0, 10.0, 100.0, 50.0), 1.0, border);
    let img = r.render_offscreen(&scene, (140, 90), 1.0).unwrap();
    for x in 10..110 {
        assert_eq!(img.pixel(x, 10), rgba(border), "top edge x={x}");
        assert_eq!(img.pixel(x, 59), rgba(border), "bottom edge x={x}");
        assert_eq!(img.pixel(x, 9), rgba(BG), "above top x={x}");
        assert_eq!(img.pixel(x, 60), rgba(BG), "below bottom x={x}");
    }
    for y in 10..60 {
        assert_eq!(img.pixel(10, y), rgba(border), "left edge y={y}");
        assert_eq!(img.pixel(109, y), rgba(border), "right edge y={y}");
        assert_eq!(img.pixel(9, y), rgba(BG), "left of left y={y}");
        assert_eq!(img.pixel(110, y), rgba(BG), "right of right y={y}");
    }
    // The inside of a border-only rectangle is untouched.
    assert_eq!(img.pixel(11, 11), rgba(BG));
    assert_eq!(img.pixel(60, 35), rgba(BG));
}

// spec: rendering/solid-rectangles-and-borders
#[test]
fn fractional_scale_edges_stay_on_device_pixels() {
    let Some(mut r) = common::renderer(FontConfig::default()) else {
        return;
    };
    let fill = Color::hex(0x252526);
    let border = Color::hex(0xFF0000);
    let mut scene = Scene::new(BG);
    scene.rect_with_border(Rect::new(10.3, 10.7, 40.2, 20.1), fill, 1.0, border);
    let img = r.render_offscreen(&scene, (90, 60), 1.5).unwrap();
    // Only exact palette colors appear: no anti-aliased intermediate values.
    for y in 0..img.height {
        for x in 0..img.width {
            let p = img.pixel(x, y);
            assert!(
                [rgba(BG), rgba(fill), rgba(border)].contains(&p),
                "({x},{y}) = {p:?}"
            );
        }
    }
    // A 1 logical px border at 1.5x is 2 device pixels wide (round(1.5)).
    let row = 20;
    let reds: Vec<u32> = (0..img.width)
        .filter(|&x| img.pixel(x, row) == rgba(border))
        .collect();
    assert_eq!(
        reds.len(),
        4,
        "two border pixels per vertical edge: {reds:?}"
    );
}

// spec: rendering/solid-rectangles-and-borders
#[test]
fn filled_rect_with_border_draws_both() {
    let Some(mut r) = common::renderer(FontConfig::default()) else {
        return;
    };
    let mut scene = Scene::new(BG);
    scene.rect_with_border(
        Rect::new(4.0, 4.0, 10.0, 10.0),
        Color::hex(0x00FF00),
        1.0,
        Color::hex(0x0000FF),
    );
    let img = r.render_offscreen(&scene, (20, 20), 1.0).unwrap();
    assert_eq!(img.pixel(4, 4), [0, 0, 255, 255]);
    assert_eq!(img.pixel(5, 5), [0, 255, 0, 255]);
    assert_eq!(img.pixel(13, 13), [0, 0, 255, 255]);
    assert_eq!(img.pixel(14, 14), rgba(BG));
}

// spec: rendering/solid-rectangles-and-borders
#[test]
fn alpha_blending_over_black() {
    let Some(mut r) = common::renderer(FontConfig::default()) else {
        return;
    };
    let mut scene = Scene::new(Color::hex(0x000000));
    // rgba(255,0,0,0.5)
    scene.rect(Rect::new(2.0, 2.0, 8.0, 8.0), Color::rgba(255, 0, 0, 128));
    let img = r.render_offscreen(&scene, (12, 12), 1.0).unwrap();
    let p = img.pixel(5, 5);
    assert!(
        p[0].abs_diff(0x80) <= 1 && p[1] <= 1 && p[2] <= 1,
        "expected #800000 +-1, got {p:?}"
    );
    assert_eq!(img.pixel(0, 0), [0, 0, 0, 255]);
}

// spec: rendering/offscreen-rendering
#[test]
fn headless_render_creates_no_window() {
    const INNER: &str = "headless_inner";
    if std::env::var_os("NUCE_HEADLESS_INNER").is_some() {
        return;
    }
    // Re-run the inner test in a child process that has no display server at all.
    let exe = std::env::current_exe().unwrap();
    let out = std::process::Command::new(exe)
        .args(["--exact", INNER, "--nocapture"])
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("XAUTHORITY")
        .env("NUCE_HEADLESS_INNER", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("headless ok 64x48"));
}

#[test]
fn headless_inner() {
    if std::env::var_os("NUCE_HEADLESS_INNER").is_none() {
        return;
    }
    assert!(std::env::var_os("DISPLAY").is_none());
    assert!(std::env::var_os("WAYLAND_DISPLAY").is_none());
    let Some(mut r) = common::renderer(FontConfig::default()) else {
        println!("headless ok 64x48 (skipped: no adapter)");
        return;
    };
    let img = r.render_offscreen(&Scene::new(BG), (64, 48), 1.0).unwrap();
    assert_eq!((img.width, img.height), (64, 48));
    println!("headless ok {}x{}", img.width, img.height);
}
