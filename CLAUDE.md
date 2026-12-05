# Nuce

Nuce is a native (Rust + GPU) reimplementation of VSCodium: same look, keybindings, commands, settings and behavior, and (post-M1) support for existing VS Code extensions. The goals are minimal resource use and maximal speed.

Full plan: [docs/plan-m1.md](docs/plan-m1.md)

- Repo: https://github.com/perfecto25/NUCE
- Default branch: **`master`**; PRs target `master`.
- License: MIT. Third-party assets (codicons, VSCodium data) are attributed in `NOTICE`.

## Model roles (always follow)
- **Opus** (main session): planning, orchestration, review gate. Does not write feature code itself.
- **Sonnet** (`implementer` agent): writes all code, one scoped task brief at a time.
- **Haiku** (`github-reader` agent): reads GitHub issues, PRs, review comments and CI logs, read-only.
- **Opus** (`reviewer` agent): reviews every implementer change before it is accepted.
- Run feature and fix work through the `/nuce-task` skill.
- Never commit, push or write to GitHub unless the user explicitly asks.

## Spec-driven workflow (OpenSpec)
- **Specs are the contracts.** `openspec/specs/<capability>/spec.md` is the source of truth for behavior. Capabilities: `text-buffer`, `syntax-highlighting`, `rendering`, `ui-framework`, `platform`, `commands`, `keybindings`, `configuration`, `editor-view`, `workbench`, `assets`, `message-bus`, `performance`.
- **Every change starts as a proposal:** `openspec/changes/<id>/` holds proposal.md, spec deltas (ADDED/MODIFIED/REMOVED requirements), design.md and tasks.md. It is created with `/opsx:propose` (or inside `/nuce-task`), validated with `openspec validate <id> --strict`, and approved by the user before any code is written.
- **Lifecycle:** propose → user approves → implement (implementer, one tasks.md group per brief) → review (reviewer checks spec conformance) → `openspec archive <id> --yes` as the final commit, which moves the deltas into `openspec/specs/`.
- **Never hand-edit `openspec/specs/`**; it changes only by archiving. Implementers never edit spec deltas; they report contract problems to the orchestrator, which revises the change with the user.
- **Contract rules:**
  - Requirements use SHALL/MUST.
  - Every requirement has ≥1 `#### Scenario:` written as WHEN/THEN.
  - VS Code parity requirements cite the command ID or setting they mirror.
  - Perf budgets live in the `performance` capability.
- **Traceability:** every scenario has an automated test, marked with `// spec: <capability>/<requirement-slug>` (the requirement name in kebab-case) on the line above it.
- Project-level OpenSpec context and rules are in `openspec/config.yaml`.

## Commits & releases
- **Conventional Commits** are required. PRs are squash-merged and the PR title becomes the commit, checked by `.github/workflows/pr-title.yml`. Format: `type(scope): lowercase subject`.
  - Types: feat, fix, perf, refactor, docs, test, ci, build, chore, revert.
  - Scopes: capability names, plus `ci`, `deps`, `openspec`, `release`.
  - Mark breaking changes with `!` or a `BREAKING CHANGE:` footer.
- **release-please** (`.github/workflows/release-please.yml`) keeps a release PR open that bumps the single workspace version (`[workspace.package].version` in the root Cargo.toml) and writes CHANGELOG.md. Merging that PR tags `vX.Y.Z`, creates the GitHub Release and attaches binaries for linux x64/arm64, macOS arm64/x64 and windows x64.
- Never hand-edit CHANGELOG.md, `.release-please-manifest.json` or the workspace version.
- While pre-1.0, `feat` bumps the minor version and `fix` bumps the patch.

## Crate map (Cargo workspace)
| Crate | Responsibility |
|---|---|
| `nuce-text` | rope buffer (ropey), edits, multi-cursor, undo/redo, EOL/encoding |
| `nuce-syntax` | TextMate tokenizer (onig), language identification, color themes, background tokenizer worker with per-line token store |
| `nuce-render` | wgpu, quad/glyph batching, glyph atlas, cosmic-text + swash |
| `nuce-ui` | retained widget tree, taffy layout, input/focus/IME, accesskit |
| `nuce-platform` | winit, clipboard, fs + watcher, dirs |
| `nuce-commands` | command registry (VS Code IDs), context keys, `when` evaluator |
| `nuce-keybindings` | chord resolver with VS Code semantics, user keybindings.json |
| `nuce-config` | layered JSONC settings (default ← user ← workspace), live reload |
| `nuce-editor` | editor view widget (viewport render, gutter, cursors, find/replace) |
| `nuce-workbench` | activity bar, side bar/Explorer, editor groups/tabs, status bar, quick input |
| `nuce-assets` | vendored VS Code data embedded with `include_bytes!` and handed out lazily (grammars, language data, language configurations, themes; keybindings/settings/codicons later). Regenerate with `tools/import-vscodium` |
| `nuce-bus` | serializable async message bus between services (future ext-host bridge) |
| `apps/nuce` | the binary: wiring, CLI, startup sequencing |

Dependency direction: `apps/nuce → workbench → editor/ui → render/text/syntax → platform`. Lower layers never depend on higher ones, and nothing depends on `apps`.

## Design rules
- Render only the viewport. Load everything lazily (grammars per language, themes and fonts on demand).
- Never block the UI thread. Tokenizing, I/O and fuzzy matching run on workers and post results via `nuce-bus`.
- Use VS Code command IDs and context keys verbatim (`workbench.action.quickOpen`, `editorTextFocus`, …) so imported keybindings work unchanged.
- `nuce-bus` messages must stay serializable, because the future Node extension host bridges to them.
- Reuse VSCodium data assets (MIT) and codicons (CC-BY-4.0, attributed in NOTICE); don't hand-reinvent them.
- Any new dependency must be justified (size, startup cost, license).
- Webviews, terminal, search, SCM, LSP and extensions are out of scope for M1.

## Performance budgets (CI-enforced)
- App-controlled startup (`app_ms` = first frame minus GPU driver init): **< 60 ms** everywhere, including CI on lavapipe
- Total cold start to first frame: **< 150 ms** on hardware GPUs (reported only on software adapters)
- Idle private memory (`RssAnon`) with an empty workspace, 5 s after first frame: **< 50 MB**. Total RSS is reported, not enforced, because about 50 MB of it is shared driver/library mappings.
- Measured by `nuce --measure-startup` and `scripts/perf/gate.sh`. The contract is `openspec/specs/performance`.
- 100 MB files must open and scroll without freezing

## Commands
- Build: `cargo build --workspace`
- Test: `cargo test --workspace`
- Lint: `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings`
- Run: `cargo run -p nuce -- <path>`
- Specs:
  - `openspec list` (in-flight changes) / `openspec list --specs` (current contracts)
  - `openspec show <id>`
  - `openspec validate --all --strict`

