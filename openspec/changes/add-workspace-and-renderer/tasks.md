# Tasks

## 1. Workspace scaffold

- [x] 1.1 Create the root `Cargo.toml` workspace with `[workspace.package]` (version `0.0.0`, edition 2024, `license = "MIT"`, `repository = "https://github.com/perfecto25/NUCE"`), `[workspace.dependencies]`, `[workspace.lints]` (clippy pedantic warn-level baseline) and the release profile from design.md. Verify that `cargo metadata` lists the three members.
- [x] 1.2 Add `rust-toolchain.toml` pinning the current stable toolchain with the `rustfmt` and `clippy` components. Verify that `cargo --version` inside the repo resolves to the pinned toolchain.
- [x] 1.3 Create the empty crates `crates/nuce-platform`, `crates/nuce-render` and `apps/nuce` (binary `nuce`), each with `version.workspace = true` and `lints.workspace = true`. Verify that `cargo build --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` succeed.
- [x] 1.4 Spike: build a release binary that opens a winit window, creates a wgpu device and clears to #1F1F1F. On Linux, measure the first-present time and the RSS 5 s later, with a real GPU and with lavapipe under Xvfb. Record the numbers in the implementer report. If the RSS is ≥ 60 MB, stop and escalate (see the design.md risk). *Outcome: lavapipe VmRSS 86 MB (RssAnon 31.5 MB), real GPU 59.9 MB (RssAnon 13.6 MB); lavapipe first frame 132 ms. Escalated; user chose to budget private memory (RssAnon < 50 MB) and app-controlled startup (`app_ms` < 60 ms, total < 150 ms on hardware). The performance spec delta was revised accordingly.*

## 2. Platform: window and CLI (`nuce-platform`, `apps/nuce`)

- [x] 2.1 Implement CLI parsing with lexopt (`[path]`, `--version`, `--help`, `--measure-startup`, exit code 2 on unknown flags). Verify with unit tests for each case.
- [x] 2.2 Implement window creation: title `Nuce` or `<dir> - Nuce`, 1200×800 default, 400×270 minimum, hidden until the first frame is presented, and a stderr warning for nonexistent paths. Verify by running `cargo run -p nuce -- .` and checking the title.
- [x] 2.3 Implement clean shutdown on close request (exit 0, nothing on stderr) and the resize/scale-factor change notifications that request a redraw. Verify with an integration test under Xvfb that sends a close request and asserts exit code 0 and empty stderr.
- [x] 2.4 Add tests for every `platform` scenario, each carrying `// spec: platform/<requirement-slug>`. Window-geometry tests run under Xvfb. Verify with `cargo test -p nuce-platform -p nuce`.

## 3. Rendering (`nuce-render`)

- [x] 3.1 Implement the GPU context: adapter selection with `LowPower`, software fallback, and the "no compatible graphics adapter" error with exit code 1. Support both surface and offscreen texture targets and RGBA8 readback. Verify with a headless unit test that renders a clear color offscreen and reads back the expected pixels.
- [x] 3.2 Implement the instanced quad pipeline (pixel-snapped fills and borders, alpha blending). Verify with offscreen pixel assertions for the 1px-border and alpha scenarios.
- [x] 3.3 Implement the font system (configured families plus the bundled codicon font, loaded on a worker thread; lazy fallback discovery) and the glyph atlas with subpixel bins. Vendor the codicon font with a NOTICE entry. Verify with a unit test that the shaped Latin/Arabic/combining samples produce the expected glyph counts.
- [x] 3.4 Implement the glyph pipeline (mask and color atlases) and the scene API (`rect`, `border`, `text`, `icon`). Verify by rendering the golden text and codicon scenes offscreen.
- [x] 3.5 Implement the golden-test harness (`tests/golden`, tolerance ±2 per channel / ≤0.1% of pixels, `NUCE_UPDATE_GOLDENS=1`). Generate the baseline PNGs at scale factors 1.0, 1.5 and 2.0 and include them in the report for review. Verify that `cargo test -p nuce-render` passes against the committed goldens under lavapipe.
- [x] 3.6 Implement on-demand redraw with a frame counter. Verify with a test that asserts the counter does not change over 2 s of idleness.
- [x] 3.7 Add tests for every `rendering` scenario, each carrying `// spec: rendering/<requirement-slug>`. The no-adapter scenario uses a forced-empty adapter list via a test-only env var. Verify with `cargo test -p nuce-render`.

## 4. Performance gate

- [x] 4.1 Implement `--measure-startup` in `apps/nuce`: time from process start to first present, with GPU initialization (instance, adapter, device, first surface configuration) timed separately. Print `first_frame_ms`, `gpu_init_ms`, `app_ms` and `adapter=hardware|software` (software when wgpu reports `DeviceType::Cpu`), then exit 0. Timing basis per design.md: on Linux, `Instant` at `main` entry plus the exec→main offset from `CLOCK_PROCESS_CPUTIME_ID`, in measure mode only; on other OSes, from the earliest point in `main`. *(Reworded: `/proc/self/stat` was too coarse.)* Verify with a test asserting the four lines and `app_ms = first_frame_ms - gpu_init_ms`.
- [x] 4.2 Write `scripts/perf/gate.sh`. It does a release build, then 3 warm-up runs plus 10 measured runs of `nuce --measure-startup`, taking medians of `app_ms` and `first_frame_ms` (no hyperfine dependency). It then samples memory (`RssAnon`, `VmRSS`, `RssFile`) and CPU 5 s after the first frame. Enforce `app_ms` < 60 everywhere, `first_frame_ms` < 150 only when `adapter=hardware`, `RssAnon` < 50 MB, and idle CPU < 50 ms per 5 s. Report everything (enforced and report-only) as Markdown to `$GITHUB_STEP_SUMMARY` or stdout, and exit non-zero on violation. Verify by running it locally on the real GPU and under Xvfb + lavapipe, and attach both summaries to the report.
- [x] 4.3 Add a `perf-gate` job to `.github/workflows/ci.yml` on ubuntu-24.04 with Xvfb and Mesa lavapipe (installed version recorded in the job summary), triggered on changes to Rust or Cargo files. Verify that the YAML parses and get a manual review (actionlint unavailable locally; run it in CI later), and confirm that a deliberately added 200 ms sleep makes the script fail locally.
- [x] 4.4 Add tests for every `performance` scenario, each carrying `// spec: performance/<requirement-slug>`. The script-level scenarios are covered by `scripts/perf/test_gate.sh` with stubbed measurements. Verify that both pass.

## 5. Integration

- [x] 5.1 Run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` and `openspec validate add-workspace-and-renderer --strict`. All must pass.
- [x] 5.2 Manually check on Linux Wayland and X11 (and on macOS/Windows if a machine is available): window opens, title, resize, HiDPI crispness, close. Record the results in the PR description. *(2026-12-03: user confirmed on Linux (Asahi) with a screenshot: title `nuce - Nuce`, placeholder scene, crisp codicon and text. Only one display backend was checked by hand; X11 behavior is also covered by the automated Xvfb tests.)*
