//! Text shaping, font loading and fallback tests (no golden pixels; see `golden.rs`).

#![allow(clippy::unreadable_literal)] // 0xRRGGBB colors read best unseparated

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use nuce_render::{
    Color, FontConfig, FontLoader, FontSource, Fonts, GpuOptions, Rect, Renderer, RendererOptions,
    Scene, SystemFallback, TextStyle, codicon,
};

fn fonts(config: FontConfig) -> Fonts {
    FontLoader::spawn(config).join(None)
}

/// Configuration with only the UI font loaded; CJK etc. exist only in the "system" directory.
fn sans_only_with_fake_system() -> FontConfig {
    FontConfig {
        sources: vec![FontSource::Path(common::main_fonts()[0].clone())],
        defaults: None,
        sans_family: common::SANS.to_owned(),
        monospace_family: common::MONO.to_owned(),
        system_fallback: SystemFallback::Dir(common::extra_fonts_dir()),
    }
}

// spec: rendering/shaped-text-rendering
#[test]
fn shaped_samples_produce_expected_glyph_counts() {
    let mut f = fonts(common::golden_fonts());
    // Latin: one glyph per letter.
    let latin = f.shape_info("Hello", common::SANS, 14.0);
    assert_eq!(latin.len(), 5);
    // Ligature: "ffi" in "office" becomes a single glyph (6 characters, 4 glyphs).
    assert_eq!(f.shape_info("office", common::SANS, 14.0).len(), 4);
    // Arabic: shaped by the Arabic font; the joining and dot-mark substitutions make the
    // glyph count differ from the 5 characters.
    let arabic = f.shape_info("\u{645}\u{631}\u{62d}\u{628}\u{627}", common::SANS, 14.0);
    assert_eq!(arabic.len(), 6);
    assert!(
        arabic
            .iter()
            .all(|g| g.family == "Noto Sans Arabic" && g.glyph_id != 0)
    );
    // Combining marks: e + U+0301 composes to one glyph; o + two marks stays base + 1 mark
    // glyph composed with the other (2 glyphs).
    assert_eq!(f.shape_info("e\u{301}", common::SANS, 14.0).len(), 1);
    assert_eq!(f.shape_info("o\u{302}\u{323}", common::SANS, 14.0).len(), 2);
}

// spec: rendering/shaped-text-rendering
#[test]
fn missing_glyph_resolves_to_a_fallback_font() {
    let mut f = fonts(common::golden_fonts());
    // U+4F60 is absent from the requested UI font but present in another loaded font.
    let g = f.shape_info("\u{4f60}", common::SANS, 14.0);
    assert_eq!(g.len(), 1);
    assert_ne!(
        g[0].family,
        common::SANS,
        "must not come from the requested font"
    );
    assert_eq!(g[0].family, "Droid Sans Fallback");
    assert_ne!(g[0].glyph_id, 0, "must not be the .notdef box");
}

// spec: rendering/shaped-text-rendering
#[test]
fn system_fallback_is_discovered_lazily_on_first_missing_glyph() {
    let mut f = fonts(sans_only_with_fake_system());
    // Startup loaded only the configured family and the bundled codicon font.
    assert_eq!(f.face_count(), 2);
    assert!(!f.discovery_started());
    // Text the configured font covers never triggers a scan.
    assert_eq!(f.shape_info("plain text", common::SANS, 14.0).len(), 10);
    assert!(!f.discovery_started());
    // The first missing glyph starts discovery (off the calling thread)...
    let before = f.shape_info("\u{4f60}", common::SANS, 14.0);
    assert_eq!(before[0].glyph_id, 0);
    assert!(f.discovery_started());
    // ...and once it completes the glyph resolves to the discovered system font.
    f.wait_for_discovery();
    assert!(f.face_count() > 2);
    let after = f.shape_info("\u{4f60}", common::SANS, 14.0);
    assert_eq!(after[0].family, "Droid Sans Fallback");
    assert_ne!(after[0].glyph_id, 0);
}

// spec: rendering/shaped-text-rendering
#[test]
fn discovery_wakes_the_app_and_the_next_frame_draws_the_fallback() {
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = wakes.clone();
    let options = RendererOptions {
        gpu: GpuOptions {
            force_software: true,
        },
        waker: Some(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        })),
    };
    let _gpu = common::gpu_lock();
    let loader = FontLoader::spawn(sans_only_with_fake_system());
    let Ok(mut r) = Renderer::new_offscreen(loader, options) else {
        eprintln!("skipping: no graphics adapter");
        return;
    };
    let mut scene = Scene::new(Color::hex(0x1F1F1F));
    scene.text(
        4.0,
        24.0,
        "\u{4f60}\u{597d}",
        &TextStyle::new(common::SANS, 20.0, Color::hex(0xCCCCCC)),
    );
    let blank = r.render_offscreen(&scene, (64, 32), 1.0).unwrap();
    assert!(
        blank.pixels().all(|p| p == [0x1F, 0x1F, 0x1F, 255]),
        "no tofu is drawn while discovery is pending"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while wakes.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "waker never called");
        std::thread::sleep(Duration::from_millis(5));
    }
    let drawn = r.render_offscreen(&scene, (64, 32), 1.0).unwrap();
    assert!(
        drawn.pixels().any(|p| p != [0x1F, 0x1F, 0x1F, 255]),
        "fallback glyphs are drawn after discovery"
    );
}

// spec: rendering/icon-font-glyphs
#[test]
fn codicon_mapping_and_font_are_bundled() {
    assert_eq!(codicon::code_point("files"), Some('\u{eaf0}'));
    assert_eq!(codicon::code_point("no-such-icon"), None);
    let mut f = fonts(FontConfig::default());
    let g = f.shape_info("\u{eaf0}", codicon::FAMILY, 24.0);
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].family, codicon::FAMILY);
    assert_ne!(g[0].glyph_id, 0);
}

#[test]
fn startup_timings_are_exposed() {
    let _gpu = common::gpu_lock();
    let loader = FontLoader::spawn(common::golden_fonts());
    let options = RendererOptions {
        gpu: GpuOptions {
            force_software: true,
        },
        waker: None,
    };
    let Ok(mut r) = Renderer::new_offscreen(loader, options) else {
        eprintln!("skipping: no graphics adapter");
        return;
    };
    assert!(r.timings().gpu.gpu_init > Duration::ZERO);
    // Fonts are joined only when text is first needed.
    assert!(r.timings().font_init.is_none());
    let mut scene = Scene::new(Color::hex(0));
    scene.rect(Rect::new(0.0, 0.0, 4.0, 4.0), Color::hex(0xFFFFFF));
    r.render_offscreen(&scene, (8, 8), 1.0).unwrap();
    assert!(r.timings().font_init.is_none());
    let _ = r.fonts();
    assert!(r.timings().font_init.is_some());
}
