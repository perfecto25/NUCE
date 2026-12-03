//! GPU selection: software fallback and the no-adapter error.

#![allow(clippy::unreadable_literal)] // 0xRRGGBB colors read best unseparated

mod common;

use nuce_render::{
    AdapterKind, ENV_FORCE_NO_ADAPTER, ENV_FORCE_SOFTWARE, FontConfig, FontLoader, RenderError,
    Renderer, RendererOptions,
};

fn offscreen() -> Result<Renderer, RenderError> {
    let _gpu = common::gpu_lock();
    Renderer::new_offscreen(
        FontLoader::spawn(FontConfig::default()),
        RendererOptions::default(),
    )
}

/// Re-run test `inner` in a child process with `var=1`, so the process environment of the
/// parent test run is never modified.
fn run_with_env(inner: &str, var: &str) {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", inner, "--nocapture"])
        .env(var, "1")
        .env("NUCE_CHILD", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "child test `{inner}` failed ({})\nstdout:\n{}\nstderr:\n{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

// spec: rendering/gpu-fallback
#[test]
fn no_adapter_is_a_typed_error_not_a_panic() {
    run_with_env("no_adapter_inner", ENV_FORCE_NO_ADAPTER);
}

#[test]
fn no_adapter_inner() {
    if std::env::var_os("NUCE_CHILD").is_none() {
        return;
    }
    let Err(e) = offscreen() else {
        panic!("expected an error with no adapter");
    };
    assert!(matches!(e, RenderError::NoAdapter), "{e:?}");
    assert!(e.to_string().contains("no compatible graphics adapter"));
}

// spec: rendering/gpu-fallback
#[test]
fn software_adapter_is_used_and_renders() {
    run_with_env("software_inner", ENV_FORCE_SOFTWARE);
}

#[test]
fn software_inner() {
    if std::env::var_os("NUCE_CHILD").is_none() {
        return;
    }
    match offscreen() {
        Ok(mut r) => {
            assert_eq!(r.adapter_kind(), AdapterKind::Software);
            let img = r
                .render_offscreen(
                    &nuce_render::Scene::new(nuce_render::Color::hex(0x1F1F1F)),
                    (8, 8),
                    1.0,
                )
                .unwrap();
            assert_eq!(img.pixel(3, 3), [0x1F, 0x1F, 0x1F, 255]);
        }
        Err(RenderError::NoAdapter) => {
            // Platform limitation: macOS (Metal) has no software adapter at all, so the
            // fallback scenario cannot be exercised there. Linux (lavapipe) and Windows (WARP)
            // CI must provide one.
            assert!(
                cfg!(target_os = "macos") || std::env::var_os("CI").is_none(),
                "CI must provide a software adapter"
            );
            eprintln!("skipping: no software adapter on this machine/platform");
        }
        Err(e) => panic!("{e}"),
    }
}
