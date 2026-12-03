# Proposal

## Why

Nuce has no code yet. Every later M1 feature (text buffer, editor view, workbench) draws through a GPU renderer into a native window, and the agreed performance budgets (app startup < 60 ms excluding GPU driver init, first frame < 150 ms on hardware GPUs, idle private memory < 50 MB) are decided mostly by this foundation. So the Cargo workspace, the window, the renderer and the perf gate have to come first, and the budgets have to be measured from day one.

## What Changes

- Create the Cargo workspace with a single shared version (`[workspace.package]`), a pinned toolchain, and only the crates this change needs: `nuce-platform`, `nuce-render`, `apps/nuce`.
- Open a native window on Linux (Wayland and X11), macOS and Windows. Parse the command line `nuce [path]`, `--version` and `--measure-startup`.
- Add a GPU renderer that draws solid rectangles, 1-px borders, shaped text and codicon-style icon-font glyphs. It must be crisp at any display scale factor, redraw only when something changes, and render offscreen to an image for golden tests.
- Add the performance gate: a startup measurement mode, an idle-memory measurement, and a CI job that fails when a budget is exceeded.

## Capabilities

### New Capabilities
- `platform`: native window lifecycle, command-line interface and process exit behavior on all supported OSes.
- `rendering`: drawing primitives (rectangles, borders, text, icon glyphs), scale-factor handling, on-demand redraw, offscreen rendering and GPU fallback.
- `performance`: startup-time, idle-memory and idle-CPU budgets, and how they are measured and enforced.

### Modified Capabilities
- None (no specs exist yet).

## Non-goals

- No text buffer, editor, workbench UI, theming, settings or keybindings. Each comes in its own change.
- No layout engine or widget tree (`ui-framework` is a later change).
- No pixel comparison against VSCodium yet. That starts when workbench parts exist; goldens here are self-baselined.
- No packaging or installers beyond the raw binaries attached to releases.

## Impact

- New: root `Cargo.toml`, `rust-toolchain.toml`, `crates/nuce-platform`, `crates/nuce-render`, `apps/nuce`, `scripts/perf/`, `tests/golden/`.
- New dependencies (justified in design.md): winit, wgpu, cosmic-text, swash, pollster, and a small CLI parser.
- CI: adds build/test on the 3-OS matrix and a Linux perf-gate job.
