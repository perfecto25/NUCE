# Nuce

Nuce is a native reimplementation of [VSCodium](https://vscodium.com) in Rust, rendered on the GPU with [wgpu](https://wgpu.rs). It aims to look and behave like VSCodium (same layout, keybindings, commands and settings) while starting faster and using far less memory than an Electron app.

> **Status: early development.** The current build opens a native window and draws text and icons on the GPU. The editor and workbench are being built in milestone 1; see the [roadmap](docs/plan-m1.md).

## Goals
- Behave like VSCodium: VS Code command IDs, keybindings and `settings.json` semantics, so existing configuration carries over.
- Stay fast and light. CI enforces these budgets on every PR:
  - Startup time spent in Nuce's own code (`app_ms`): under 60 ms.
  - Cold start to first frame: under 150 ms on hardware GPUs.
  - Idle private memory: under 50 MB.
- Run on Linux (X11 and Wayland), macOS and Windows.
- Support existing VS Code extensions after milestone 1, through a Node.js extension host that starts only when needed.

## Building
Requires the Rust toolchain pinned in `rust-toolchain.toml`. `rustup` installs it automatically.

```sh
cargo build --release
cargo run --release -p nuce -- <folder>
```

Command-line options:

| Option | Effect |
|---|---|
| `<path>` | Open a folder; the window title shows its name |
| `--measure-startup` | Print startup timings after the first frame and exit |
| `--version`, `--help` | Print the version or usage |

On Linux, Nuce needs a Vulkan driver. Without a GPU, it falls back to a software renderer such as Mesa's lavapipe.

## Development
- **Contracts:** behavior is specified with [OpenSpec](https://github.com/Fission-AI/OpenSpec). The current contracts are in `openspec/specs/`. Each change starts as a proposal in `openspec/changes/`.
- **Checks:** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `scripts/perf/gate.sh`.
- **Commits:** PR titles follow [Conventional Commits](https://www.conventionalcommits.org) and are squash-merged. [release-please](https://github.com/googleapis/release-please) generates versions and the changelog from them.

See [CLAUDE.md](CLAUDE.md) for the full contributor workflow and crate map.

## License
MIT. See [LICENSE](LICENSE). Third-party assets (codicons, fonts) are attributed in [NOTICE](NOTICE).
