# Design

## Context

This is a greenfield repo. The decisions in this change set the startup path every later feature inherits, so the two budgets (see `specs/performance`) shape most of the choices below. The motivation is in proposal.md; the contracts are in `specs/`.

## Goals / Non-Goals

**Goals:**
- A minimal, fast startup path: window → GPU device → first present, with nothing else on the critical path.
- One renderer that serves both on-screen and offscreen (golden-test) targets with the same code.
- A measurable perf gate from the first commit.

**Non-Goals:**
- A widget/layout framework (`nuce-ui`, a later change). This change exposes a flat "scene" API: a list of rects, borders, text runs and glyphs.
- Damage-region / partial redraw. A full redraw on demand is cheap at this stage; revisit when profiling says so.

## Decisions

### Crates and layering
- `crates/nuce-platform`: winit event loop, window creation, CLI parsing, process exit codes. Has no GPU code.
- `crates/nuce-render`: the wgpu context, surface or offscreen target, pipelines, glyph atlas, text shaping and the scene API. Has no windowing code. It takes a raw window handle (`raw-window-handle`), so it doesn't depend on winit.
- `apps/nuce`: wires the two together and owns `--measure-startup`.
- The workspace root holds `[workspace.package] version`, which is the only place the version lives (updated by release-please). Every crate uses `version.workspace = true`, and shared dependency versions go in `[workspace.dependencies]`.

### Dependencies (justified)
| Dependency | Why | Alternatives rejected |
|---|---|---|
| `winit` 0.30 | The standard cross-platform windowing library, including IME (needed later) and Wayland/X11 | SDL3 (C dependency, weaker Wayland IME); hand-rolled per-OS code (too much work) |
| `wgpu` (current stable) | One API over Vulkan/Metal/DX12/GL, offscreen-capable, pure Rust | Raw Vulkan (no Metal/DX12); Skia (large C++ dependency, slower to build, ~10 MB) |
| `cosmic-text` + `swash` | Pure-Rust shaping (harfrust), font fallback, high-quality rasterization | `glyphon` (wraps the same libraries but gives less control over the atlas and subpixel positioning); FreeType+HarfBuzz via FFI (C dependency, kept as a fallback if quality is short of Chromium's) |
| `pollster` | Blocks on wgpu's async adapter/device requests at startup | tokio (far too heavy for this) |
| `lexopt` | A tiny CLI parser (no proc macros), so binary size and compile time stay low | `clap` (adds about 300 KB and startup work) |

Licenses: all MIT/Apache-2.0. The codicon font (CC-BY-4.0) is vendored under `crates/nuce-render/assets/` with attribution in `NOTICE`.

### Startup sequencing (critical path)
1. `main` parses the CLI. `--version` and `--help` return before any windowing work.
2. In parallel:
   - Main thread: create the event loop and the window (still hidden), then create the wgpu instance, adapter and device. Use `PowerPreference::LowPower` to avoid waking a discrete GPU, and request only the features we need.
   - Worker thread: build the font system. Load the bundled codicon font, and resolve the default UI and monospace families (see the rendering spec "Default fonts") by **targeted lookup**: fontconfig `FcFontMatch`-style family queries on Linux, CoreText on macOS, DirectWrite on Windows. Load only the matched files. If a family isn't found, use the bundled **Droid Sans Mono** (Apache-2.0, embedded with `include_bytes!`). Discover system fallback fonts lazily, on the first missing glyph, rather than scanning every installed font at startup. *(Decided with the user during group 3.)*
3. Join the font worker. Configure the surface, render the first frame, present, then show the window. This avoids a blank flash.
4. If `--measure-startup` is set: print `first_frame_ms`, then exit.

### Threading
- Main thread: event loop, scene building, encoding and presenting frames.
- Font worker: font system construction at startup, and later fallback discovery.
- Nothing else in this change. A general worker pool arrives with `nuce-bus`.

### Rendering approach
- Two instanced pipelines:
  - Quads (rect fill and border via SDF edge math, pixel-snapped).
  - Glyphs (sampling an atlas: an R8 mask atlas for text, plus an RGBA atlas for color emoji).
- Glyph cache key: (font id, glyph id, size in physical px, 1/4-px horizontal subpixel bin). Atlas pages grow on demand; atlas eviction is deferred to a later change.
- Blend in **sRGB-encoded space**, as CSS/Chromium do, so `rgba(255,0,0,0.5)` over black gives `#800000` (see the rendering spec). The render target is the non-sRGB (`*Unorm`) twin of the surface format, and its bytes are sRGB-encoded. Linear blending would give about `#BC0000` and diverge from VS Code. Gamma and contrast tuning to match Chromium's text appearance is tracked against the goldens. *(Corrected during group 3; the original text said "linear blending", which contradicted the spec.)*
- Redraw on demand: `request_redraw` is called only from change notifications (scene dirty, resize, scale change, occlusion change). A frame counter is exposed for the idle scenario test.

### Offscreen and golden tests
- `nuce-render` can target a texture and read it back to RGBA8. Golden tests live in `tests/golden/`, with PNGs committed under `tests/golden/expected/`.
- Comparison: per-pixel tolerance of ±2 per channel, with ≤0.1% of pixels allowed to exceed it, to absorb rasterizer differences between GPU drivers.
- Update goldens with `NUCE_UPDATE_GOLDENS=1 cargo test -p nuce-render`. The reviewer must inspect updated PNGs.
- CI runs goldens on Linux with Mesa lavapipe for determinism. Other OSes run them as non-blocking checks.

### Performance gate
- `scripts/perf/gate.sh`: builds the release profile, runs `nuce --measure-startup` 3 + 10 times and takes the medians of `app_ms` and `first_frame_ms` (no hyperfine needed), then launches `nuce` and samples `RssAnon`, `VmRSS`, `RssFile` and CPU time from `/proc/<pid>` 5 s after the first frame. It compares the results with the budgets and writes a Markdown table to `$GITHUB_STEP_SUMMARY`.
- The reference CI environment is `ubuntu-24.04` with Xvfb and Mesa lavapipe from the runner's apt archive. The installed `mesa-vulkan-drivers` version is recorded in the job summary; it isn't pinned, because Ubuntu removes old package versions and an exact pin would eventually break the job.
- Timing basis (decided in group 4): `main` takes `Instant::now()` as its first statement. In measure mode only, the exec→main offset is added from `CLOCK_PROCESS_CPUTIME_ID` (Linux, via `libc`; already a transitive dependency of winit). `/proc/self/stat` starttime is too coarse (10 ms). `app_ms` is computed from the rounded values so that `app_ms = first_frame_ms - gpu_init_ms` holds exactly.
- Memory units: "MB" in the performance spec means MiB (1024² bytes), matching `/proc` kB = KiB.
- Measured runs are spaced 0.7 s apart. Back-to-back launches on Xvfb otherwise measure the X server tearing down the previous client (event-loop build went from about 20 ms to about 80 ms), which isn't Nuce's own startup cost.
- CI: a `changes` job (dorny/paths-filter) gates `perf-gate`, so the required check always reports a status.
- Release profile: `lto = "thin"`, `codegen-units = 1`, `panic = "abort"`, `strip = true`, `opt-level = 3`.

## Risks / Trade-offs

- [GPU driver mappings inflate RSS] → **Confirmed by the group-1 spike** (lavapipe VmRSS 86 MB, of which RssFile was 50 MB; real GPU 60 MB). Resolved with the user: enforce private memory (`RssAnon` < 50 MB) and report total RSS only.
- [Driver init dominates startup on software adapters: lavapipe first frame 132 ms with an empty scene] → Resolved with the user: enforce `app_ms` (startup excluding GPU init) < 60 ms everywhere, and enforce total < 150 ms only on hardware adapters.
- [Software rendering in CI is slower than real GPUs, so the gate may be pessimistic] → That is acceptable because it errs on the safe side. If it is too noisy, add a self-hosted runner with a real GPU for the gate.
- [cosmic-text/swash text may not match Chromium's look] → The goldens make any difference visible. Fallback: a FreeType/HarfBuzz backend behind the same glyph-cache interface.
- [Window-geometry scenarios (size, min size, title) are hard to assert under Wayland, where clients can't query the compositor's final geometry] → Assert them through winit's reported inner size on X11 (Xvfb in CI), macOS and Windows. On Wayland, verify manually as part of group 5.

### Project metadata (decided)
- License: **MIT** (`LICENSE` at the repo root; `license = "MIT"` in `[workspace.package]`). Third-party assets are attributed in `NOTICE`.
- Repository: `https://github.com/perfecto25/NUCE`. Default branch: `master`.
