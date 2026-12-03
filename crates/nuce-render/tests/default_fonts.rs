#![allow(clippy::unreadable_literal)] // 0xRRGGBB colors read best unseparated

//! Default fonts without a full font scan. Each scenario runs in a child process so that the
//! environment (a private fontconfig setup, or the forced-lookup-failure hook) never leaks into
//! other tests of this binary.

mod common;

#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use nuce_render::{
    BUNDLED_DEFAULT_FAMILY, Color, ENV_FORCE_LOOKUP_FAILURE, FontConfig, FontLoader, FontOrigin,
    GpuOptions, Renderer, RendererOptions, Scene, TextStyle,
};

fn run_child(inner: &str, envs: &[(&str, &str)]) {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", inner, "--nocapture"])
        .env("NUCE_CHILD", "1")
        .envs(envs.iter().copied())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn in_child() -> bool {
    std::env::var_os("NUCE_CHILD").is_some()
}

#[cfg(target_os = "linux")]
fn lookup_fonts_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("NUCE_TEST_FONT_DIR").expect("set by the parent test"))
}

/// Render "Nuce" in the default monospace font and report whether anything was drawn.
fn text_is_drawn(r: &mut Renderer) -> bool {
    let mut scene = Scene::new(Color::hex(0x1F1F1F));
    scene.text(
        4.0,
        24.0,
        "Nuce",
        &TextStyle::new("monospace", 16.0, Color::hex(0xCCCCCC)),
    );
    let img = r.render_offscreen(&scene, (80, 32), 1.0).unwrap();
    img.pixels().any(|p| p != [0x1F, 0x1F, 0x1F, 255])
}

// spec: rendering/default-fonts-without-a-full-font-scan
#[cfg(target_os = "linux")]
#[test]
fn platform_default_is_found_by_targeted_lookup() {
    // A private fontconfig setup whose only font directory holds Droid Sans Mono, standing in
    // for a machine where the first Linux monospace default is installed.
    let dir = std::env::temp_dir().join(format!("nuce-fc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The only font in the directory is the bundled Droid Sans Mono, copied from the crate's
    // assets so the repository keeps a single copy.
    let fonts = dir.join("fonts");
    std::fs::create_dir_all(&fonts).unwrap();
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/DroidSansMono.ttf"),
        fonts.join("DroidSansMono.ttf"),
    )
    .unwrap();
    let conf = dir.join("fonts.conf");
    std::fs::write(
        &conf,
        format!(
            "<?xml version=\"1.0\"?>\n<fontconfig><dir>{}</dir><cachedir>{}</cachedir></fontconfig>\n",
            fonts.display(),
            dir.join("cache").display()
        ),
    )
    .unwrap();
    run_child(
        "installed_inner",
        &[
            ("FONTCONFIG_FILE", conf.to_str().unwrap()),
            ("NUCE_TEST_FONT_DIR", fonts.to_str().unwrap()),
        ],
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn installed_inner() {
    if !in_child() {
        return;
    }
    if nuce_render::lookup(&["monospace".to_owned()]).is_none() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must provide libfontconfig"
        );
        eprintln!("skipping: libfontconfig is not available");
        return;
    }
    // Lookup is exact for concrete family names: a closest-match substitute is not a hit.
    assert!(nuce_render::lookup(&["No Such Family 12345".to_owned()]).is_none());
    let hit = nuce_render::lookup(&["Droid Sans Mono".to_owned()]).expect("Droid Sans Mono");
    assert_eq!(hit.family, "Droid Sans Mono");
    assert!(hit.path.starts_with(lookup_fonts_dir()), "{:?}", hit.path);

    let Some(mut r) = common::renderer(FontConfig::default()) else {
        return;
    };
    assert!(text_is_drawn(&mut r));
    let fonts = r.fonts();
    match &fonts.defaults().monospace {
        FontOrigin::Installed { family, path } => {
            assert_eq!(family, "Droid Sans Mono");
            assert!(path.starts_with(lookup_fonts_dir()), "{path:?}");
        }
        other => panic!("expected the installed default, got {other:?}"),
    }
    let g = fonts.shape_info("Nuce", "monospace", 16.0);
    assert!(
        g.iter()
            .all(|g| g.family == "Droid Sans Mono" && g.glyph_id != 0)
    );
    // Only the codicon font and the matched file were loaded; nothing was enumerated.
    assert!(!fonts.full_enumeration_happened());
    assert!(!fonts.discovery_started());
    assert_eq!(fonts.face_count(), 2);
}

// spec: rendering/default-fonts-without-a-full-font-scan
#[test]
fn missing_default_uses_bundled_font_in_the_first_frame() {
    run_child("bundled_inner", &[(ENV_FORCE_LOOKUP_FAILURE, "1")]);
}

#[test]
fn bundled_inner() {
    if !in_child() {
        return;
    }
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = wakes.clone();
    let _gpu = common::gpu_lock();
    let options = RendererOptions {
        gpu: GpuOptions {
            force_software: true,
        },
        waker: Some(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        })),
    };
    let Ok(mut r) = Renderer::new_offscreen(FontLoader::spawn(FontConfig::default()), options)
    else {
        eprintln!("skipping: no graphics adapter");
        return;
    };
    // The very first frame already contains the text.
    assert!(text_is_drawn(&mut r), "first frame has no text");
    let fonts = r.fonts();
    assert_eq!(fonts.defaults().monospace, FontOrigin::Bundled);
    assert_eq!(fonts.defaults().ui, FontOrigin::Bundled);
    for family in ["monospace", "sans-serif"] {
        let g = fonts.shape_info("Nuce 123", family, 14.0);
        assert!(
            g.iter()
                .all(|g| g.family == BUNDLED_DEFAULT_FAMILY && g.glyph_id != 0),
            "{family}: {g:?}"
        );
    }
    // No missing glyphs, so no discovery and no deferred redraw for fonts.
    assert!(!fonts.discovery_started());
    assert!(!fonts.full_enumeration_happened());
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(wakes.load(Ordering::SeqCst), 0);
}

/// Shared by the macOS and Windows variants: the first monospace default is always installed
/// there, so it must be resolved as an installed font by the targeted lookup, without any
/// enumeration, and the first frame must contain the text.
#[cfg(any(target_os = "macos", windows))]
fn assert_platform_default_installed(family: &str) {
    let hit = nuce_render::lookup(&[family.to_owned()]).unwrap_or_else(|| panic!("{family}"));
    assert!(hit.family.eq_ignore_ascii_case(family), "{hit:?}");
    assert!(hit.path.exists(), "{}", hit.path.display());
    assert!(nuce_render::lookup(&["No Such Family 12345".to_owned()]).is_none());

    let Some(mut r) = common::renderer(FontConfig::default()) else {
        return;
    };
    assert!(text_is_drawn(&mut r));
    let fonts = r.fonts();
    match &fonts.defaults().monospace {
        FontOrigin::Installed { family: f, .. } => assert!(f.eq_ignore_ascii_case(family), "{f}"),
        other => panic!("expected the installed default, got {other:?}"),
    }
    assert!(!fonts.full_enumeration_happened());
    assert!(!fonts.discovery_started());
}

// spec: rendering/default-fonts-without-a-full-font-scan
#[cfg(target_os = "macos")]
#[test]
fn platform_default_is_found_by_targeted_lookup() {
    assert_platform_default_installed("Menlo");
}

// spec: rendering/default-fonts-without-a-full-font-scan
#[cfg(windows)]
#[test]
fn platform_default_is_found_by_targeted_lookup() {
    assert_platform_default_installed("Consolas");
}
