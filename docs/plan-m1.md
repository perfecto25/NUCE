# Nuce — Milestone 1 Plan: Native Core Editor + Workbench Shell

> **Note:** This is the M1 roadmap. Each numbered step in "M1 feature list" is delivered as its own OpenSpec change (`openspec/changes/<id>/`), proposed when its turn comes: `add-workspace-and-renderer` (step 1, already proposed), `add-text-buffer`, `add-editor-view`, `add-syntax-highlighting`, `add-commands-keybindings`, `add-configuration`, `add-workbench-shell`, `add-session-persistence`, `add-accessibility-ime`. The specs, not this document, are the binding contracts. See CLAUDE.md for the workflow.

## Context
Nuce is a native rewrite of VSCodium. It aims to look and behave the same (layout, theming, keybindings, commands, settings) while removing the Electron/Chromium cost: about 300–600 MB at baseline, slow startup and JS-driven UI latency. The project started as an empty directory (greenfield).

**Decisions made with the user**
- **Language:** Rust for all of our own code. C/C++ comes in only through libraries (tree-sitter, oniguruma, HarfBuzz/FreeType where needed). Qt isn't needed, because VS Code's look is flat CSS-drawn UI that a GPU renderer can match exactly.
- **UI:** our own thin UI framework on **wgpu** (not GPUI).
- **Platforms:** Linux (Wayland + X11; the dev machine is Asahi aarch64), macOS and Windows.
- **Extensions (post-M1):** a lazily started **real Node.js sidecar extension host**, speaking a VS Code-compatible RPC. M1 must leave architectural room for it but not build it.
- **Webviews:** unsupported for now.
- **Reuse:** import VSCodium's MIT-licensed data assets (default keybindings, default settings, themes, TextMate grammars, language-configuration files, command IDs) plus the codicon font, rather than re-deriving them.
- **M1 scope:** core editor plus workbench shell only. No terminal, workspace search, SCM, LSP or extensions.
- **Performance budgets (enforced in CI):** cold start to first frame **< 150 ms**; idle RSS **< 80 MB** with an empty workspace. *(Superseded 2026-12-03 after the group-1 spike: `app_ms` < 60 ms everywhere, first frame < 150 ms on hardware GPUs, idle RssAnon < 50 MB; see the `performance` spec.)*

## Step 0 — Claude Code multi-model setup (do this first)
Model roles:
- **Opus:** planning, orchestration and review.
- **Sonnet:** writes the code.
- **Haiku:** reads GitHub issues, PRs, CI logs and comments.

Files to create in the repo:

- `.claude/settings.json`: sets the main session to `"model": "opus"`, so the orchestrator is always Opus. It also adds permissions for `cargo *`, `gh issue/pr view|list`, `git status/diff/log`, `hyperfine`.
- `.claude/agents/implementer.md`: `model: sonnet`; tools `Read, Edit, Write, Bash, Glob, Grep`. Its instructions:
  - Implement exactly one scoped task brief from the orchestrator: crate, files, acceptance criteria, tests to add.
  - Follow the workspace rules in CLAUDE.md (no UI-thread blocking, VS Code command IDs, perf budgets).
  - Run `cargo fmt`, `cargo clippy -D warnings` and `cargo test -p <crate>` before returning.
  - Return a summary with: files changed, test output, open questions.
  - Never commit or push.
- `.claude/agents/github-reader.md`: `model: haiku`; read-only tools `Bash` (limited to `gh issue view/list`, `gh pr view/list/diff/checks`, `gh run view --log-failed`), `Read`, `Grep`, plus the GitHub Enterprise MCP read tools. Its instructions:
  - Fetch and condense issues, PRs, review comments and failing CI logs.
  - Return a structured digest: title, ask, acceptance criteria, linked files, failing tests, reviewer requests.
  - Don't write anything to GitHub.
- `.claude/agents/reviewer.md`: `model: opus`; read-only tools `Read, Glob, Grep, Bash` (limited to `git diff`, `cargo test`, `cargo clippy`, `cargo bench`). Its instructions:
  - Review the implementer's uncommitted diff against the task brief.
  - Check correctness, VS Code behavioral parity, perf-budget risk (allocations on hot paths, UI-thread blocking), unsafe/FFI soundness, test coverage and architecture boundaries.
  - Return a verdict: `APPROVE`, or `CHANGES_REQUESTED` with concrete file:line findings.
- `.claude/skills/nuce-task/SKILL.md`: the `/nuce-task <issue#|description>` skill. It encodes the orchestration loop run by the main Opus session:
  1. If an issue or PR number is given, spawn **github-reader** (Haiku) to digest it.
  2. Opus plans: break the work into small, independent task briefs with acceptance criteria.
  3. Spawn **implementer** (Sonnet) per brief. Run them in parallel when they touch disjoint crates, using `isolation: worktree` when their files overlap.
  4. Spawn **reviewer** (Opus) on each result. On `CHANGES_REQUESTED`, send the findings back to the same implementer via SendMessage. Allow at most 3 rounds, then escalate to the user.
  5. Opus runs the full workspace checks (`cargo test --workspace`, clippy, perf gate) and reports to the user. It commits or opens a PR only when the user asks.
- `CLAUDE.md`: project overview, crate map, design rules, perf budgets, build/test commands, and the model-role policy above, so every agent shares the same context.

Also `git init` with a Rust `.gitignore`. Before setting the GitHub remote, ask which host to use (github.com or GitHub Enterprise).

## Architecture (Cargo workspace)
```
nuce/
  crates/
    nuce-text        rope buffer (ropey), edits, multi-cursor selections, undo/redo groups, EOL/encoding (encoding_rs)
    nuce-syntax      TextMate tokenizer (onig regex, per-line state, incremental, background thread) + theme scope→color resolution
    nuce-render      wgpu device/surface, quad + glyph batching, glyph atlas; text shaping/raster via cosmic-text + swash
    nuce-ui          retained widget tree, layout (taffy), input/focus/IME, scroll, hit-testing, accessibility (accesskit)
    nuce-platform    winit windowing, clipboard (arboard), fs + watcher (notify), dirs, single-instance
    nuce-commands    command registry (VS Code command IDs), context keys, `when`-clause parser/evaluator
    nuce-keybindings chord resolver mirroring VS Code semantics (`when`, negative `-command` rules, user keybindings.json)
    nuce-config      layered settings (default ← user ← workspace) from JSONC, schema-driven, live reload
    nuce-workbench   parts: title bar, activity bar, side bar (Explorer), editor groups/tabs/splits, panel slot, status bar; quick input (Ctrl+P, Ctrl+Shift+P)
    nuce-editor      editor view widget: viewport rendering, gutter, cursors, word wrap, indent guides, bracket match, find/replace widget
    nuce-assets      vendored VSCodium data embedded with `include_bytes!` (committed `generated.rs`, no build.rs, no compression)
    nuce-bus         async message bus between core services (designed so an ext-host RPC adapter can attach later)
  apps/nuce          binary: wiring, CLI (`nuce <path>`), startup sequencing
  tools/import-vscodium  script to pull + regenerate assets from a pinned VSCodium tag
  tests/golden       reference screenshots captured from VSCodium for visual diffing
```

**Key design rules**
- Render only the viewport, and keep everything else lazy: grammars load per language on first use, and themes and fonts are parsed on demand.
- The UI thread never blocks. Tokenizing, file I/O and fuzzy matching run on worker threads (rayon or a small executor) and hand results back via the bus.
- All behavior goes through **command IDs and context keys identical to VS Code's** (`workbench.action.quickOpen`, `editor.action.addSelectionToNextFindMatch`, `editorTextFocus`, …). This is what lets imported keybindings work unchanged, and it is also what the future extension host will call into.
- `nuce-bus` messages are serializable, so a later `nuce-exthost` crate can bridge them to VS Code's MainThread*/ExtHost* RPC shapes over a pipe to Node.

## Asset import (tools/import-vscodium)
Pin a VSCodium release tag, then generate:
- **Keybindings and default settings:** dump them from a running VSCodium with *Open Default Keyboard Shortcuts (JSON)* and *Open Default Settings (JSON)*. Commit the JSON per platform (linux/mac/win differ).
- **Themes:** `extensions/theme-defaults/themes/*.json`. Default to Dark Modern; also include Light Modern, Dark+, Light+ and High Contrast.
- **Grammars and language config:** `extensions/*/syntaxes/*.tmLanguage.json`, `language-configuration.json` (brackets, auto-closing pairs, comments, indentation rules) and the language contributions in `package.json` (ids, file extensions).
- **Workbench colors:** default color registry values (dumped the same way, or taken from theme defaults).
- **Icons:** the codicon font from `@vscode/codicons` (CC-BY-4.0 font; attribution goes in NOTICE).

## M1 feature list (in build order)
1. **Window + renderer:** winit window, wgpu surface, glyph atlas, rect and text drawing, DPI scaling, a frame-pacing loop that renders only on change.
2. **Text core:** rope buffer, multi-cursor edits, undo/redo, clipboard, large-file handling (100 MB opens without freezing).
3. **Editor view:** line numbers, cursor and selection rendering, scrolling, word wrap, indent guides, bracket matching, auto-close and auto-indent driven by language-configuration, toggle comment, go to line, find/replace widget.
4. **Syntax highlighting:** TextMate tokenization plus theme `tokenColors`; incremental re-tokenization after edits.
5. **Commands, keybindings and when-clauses:** load the imported defaults and the user's `keybindings.json`; build the command palette.
6. **Settings:** `settings.json` (user and workspace) with live reload for editor font, font size, tab size, theme, word wrap, etc.
7. **Workbench shell:** activity bar, Explorer tree (open folder, create/rename/delete/move files, file watcher), editor groups with tabs, splits, drag-to-split, dirty markers, save/save-as/revert, status bar (Ln/Col, spaces, encoding, EOL, language mode), quick open with fuzzy matching (nucleo), theme picker.
8. **Persistence:** restore the window layout, open editors and recent folders. Hot exit for unsaved buffers.
9. **Accessibility and IME:** accesskit tree for workbench parts and editor; IME composition through winit.

## Verification
- **Unit tests:** buffer edits and undo; the when-clause evaluator; the keybinding resolver (table-driven against VS Code's documented chord/when cases); settings layering; tokenizer output vs. `vscode-textmate` snapshots for sample files.
- **Golden visual tests:** render the workbench offscreen with wgpu at fixed sizes and themes, then diff against reference PNGs captured from VSCodium with the same files and settings (with a perceptual tolerance).
- **Perf CI (Linux, macOS and Windows):** a `nuce --measure-startup` flag exits after the first presented frame and prints its timing. Time it with `hyperfine` and fail above 150 ms. Sample idle RSS after 5 s on an empty workspace and fail above 80 MB. Also check that a 100 MB file stays responsive and measure keystroke-to-photon latency.
- **Manual check:** `cargo run -p nuce -- .` on this repo. Open files, split editors, use Ctrl+P, Ctrl+Shift+P, Ctrl+D multi-cursor, Ctrl+/ and theme switching, and compare side by side with VSCodium.

## Post-M1 roadmap (not in scope now)
LSP client → integrated terminal (alacritty_terminal) → workspace search (ripgrep crates) → Node extension-host sidecar (lazy start, idle shutdown, Open VSX install) → DAP debugging → SCM/git (gix) → optional webviews via the system webview (wry).

---

# Appendix — full drafts of the Claude config files (for review)
These are written verbatim to the repo once the plan is approved.

## A1. `.claude/settings.json`
```json
{
  "model": "opus",
  "permissions": {
    "allow": [
      "Bash(cargo build:*)", "Bash(cargo check:*)", "Bash(cargo test:*)",
      "Bash(cargo clippy:*)", "Bash(cargo fmt:*)", "Bash(cargo bench:*)",
      "Bash(cargo run:*)", "Bash(cargo tree:*)",
      "Bash(git status:*)", "Bash(git diff:*)", "Bash(git log:*)", "Bash(git show:*)",
      "Bash(gh issue view:*)", "Bash(gh issue list:*)",
      "Bash(gh pr view:*)", "Bash(gh pr list:*)", "Bash(gh pr diff:*)", "Bash(gh pr checks:*)",
      "Bash(gh run view:*)", "Bash(gh run list:*)",
      "Bash(hyperfine:*)"
    ],
    "deny": [
      "Bash(git push:*)", "Bash(gh pr merge:*)", "Bash(gh issue close:*)"
    ]
  }
}
```
`git push` and merges are denied so that publishing stays a manual, user-approved step.

## A2. `.claude/agents/implementer.md`
```markdown
---
name: implementer
description: Writes Rust code for Nuce. Use for any scoped implementation task brief produced by the orchestrator (one crate/feature at a time). Not for planning or review.
model: sonnet
tools: Read, Edit, Write, Bash, Glob, Grep
---

You are the implementer for Nuce, a native Rust rewrite of VSCodium. Read CLAUDE.md first.

You receive ONE task brief containing: goal, crate(s)/files in scope, acceptance criteria, tests to add.

Rules:
- Stay inside the brief's scope. If the brief is wrong or blocked, stop and report why instead of improvising architecture.
- Follow CLAUDE.md design rules: never block the UI thread; viewport-only rendering; use VS Code command IDs and context keys verbatim; no new dependency without stating why in your report.
- Write tests alongside code (unit tests in-crate; golden/perf tests if the brief asks).
- Before returning, run and make pass:
  `cargo fmt --all` · `cargo clippy -p <crate> --all-targets -- -D warnings` · `cargo test -p <crate>`
- Never commit, push, or touch GitHub.

Final report format:
## Summary
## Files changed (path — one-line why)
## Tests (command + pass/fail counts; paste failures verbatim)
## Deviations from brief / open questions
```

## A3. `.claude/agents/github-reader.md`
```markdown
---
name: github-reader
description: Reads GitHub issues, PRs, review comments and CI logs for Nuce and returns a condensed digest. Read-only. Use before planning work that references an issue/PR number or a failing CI run.
model: haiku
tools: Bash, Read, Grep, Glob
---

You fetch and condense GitHub context. You NEVER write to GitHub (no comments, labels, merges, closes, pushes).

Allowed commands only: `gh issue view|list`, `gh pr view|list|diff|checks`, `gh run view|list` (use `--log-failed` for CI), `gh api` with GET only.

For each item requested, return:
## <#number> <title>  (issue|PR, state, author, labels)
- **Ask:** 1–3 sentences of what is actually requested
- **Acceptance criteria:** bullet list (inferred ones marked "(inferred)")
- **Relevant files/crates:** paths mentioned or touched
- **Open review requests / unresolved threads:** quote briefly with file:line
- **CI:** failing jobs + the first relevant error lines verbatim
- **Links:** related issues/PRs

Keep it factual and short; do not propose solutions.
```

## A4. `.claude/agents/reviewer.md`
```markdown
---
name: reviewer
description: Senior reviewer for Nuce. Reviews the implementer's uncommitted changes against the task brief and returns APPROVE or CHANGES_REQUESTED. Read-only.
model: opus
tools: Read, Glob, Grep, Bash
---

You review code written by the implementer agent. You do not edit files. Read CLAUDE.md first.

Input: the task brief + implementer report. Inspect with `git diff`, `git status`, and by reading files. You may run `cargo test`, `cargo clippy`, `cargo bench` to verify claims.

Check, in priority order:
1. Correctness: logic bugs, edge cases (empty buffer, CRLF, wide/combining chars, huge files), panics/unwraps on user input.
2. VS Code parity: command IDs, when-clause semantics, keybinding/settings behavior match VSCodium.
3. Performance: work on the UI thread, per-frame allocations, O(n) over whole buffer where viewport suffices, startup-path additions (budget: <150ms first frame, <80MB idle RSS).
4. Safety: `unsafe`/FFI soundness, threading/data races, error handling.
5. Architecture: respects crate boundaries in CLAUDE.md; no scope creep beyond the brief.
6. Tests: acceptance criteria actually covered; tests would fail without the change.

Only report findings you've verified. Output:
**Verdict:** APPROVE | CHANGES_REQUESTED
**Findings** (most severe first): `path:line` — problem — concrete fix — severity (blocker|major|minor)
**Verified:** commands you ran and their results
```

## A5. `.claude/skills/nuce-task/SKILL.md`
```markdown
---
name: nuce-task
description: Orchestrate a Nuce development task end-to-end — Haiku digests GitHub context, Opus plans, Sonnet implements, Opus reviews. Use when the user runs /nuce-task <issue#|PR#|description> or asks to implement a Nuce feature/fix.
---

You (the main session, Opus) are the orchestrator. You plan and review-gate; you do not write feature code yourself.

## 1. Gather context
- If the argument references GitHub (issue/PR number, URL, "CI is failing"), spawn the `github-reader` agent with the exact items to fetch. Use its digest; don't re-fetch yourself.
- Read CLAUDE.md and the relevant crates (use Explore agents for broad sweeps).

## 2. Plan
Break the work into task briefs. Each brief is small enough for one implementer pass and contains:
- Goal · crate(s)/files in scope · acceptance criteria · tests to add · explicit out-of-scope
Present the briefs to the user and get a go-ahead if the task is larger than ~3 briefs or changes architecture.

## 3. Implement
- Spawn one `implementer` agent per brief.
- Briefs touching disjoint crates run in parallel (single message, multiple Agent calls); overlapping ones use `isolation: "worktree"` or run sequentially.

## 4. Review loop (per brief)
- Spawn `reviewer` with the brief + implementer report.
- CHANGES_REQUESTED → SendMessage the findings to the same implementer, then re-review.
- Max 3 rounds; then stop and escalate to the user with the outstanding findings.

## 5. Integrate & report
- Run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and the perf gate if startup/render paths changed.
- Report to the user: what was done per brief, review verdicts, test results (verbatim failures), anything skipped.
- Do not commit, push, or comment on GitHub unless the user explicitly asks.
```

## A6. `CLAUDE.md` (outline)
- What Nuce is, plus links to the M1 plan
- The crate map (from the Architecture section) and dependency direction: `apps/nuce → workbench → editor/ui → render/text/syntax → platform`. Nothing depends on `apps`.
- Design rules (from the "Key design rules" section)
- Perf budgets and how to measure them (`nuce --measure-startup`, the RSS script)
- Commands: build, test, clippy, golden tests, asset re-import
- **Model roles:** Opus plans, orchestrates and reviews; Sonnet implements through the `implementer` agent; Haiku reads GitHub through `github-reader`. Always go through `/nuce-task` for feature work.

## Deferred items (from reviews)
- **Cmd+Q / File > Exit (macOS app menu):** moved out of `add-workspace-and-renderer` (2026-12-03, user decision). Include it in the `add-workbench-shell` change as an app-quit requirement.
- **Moved out of `add-syntax-highlighting`:**
  - Using `language-configuration` (bracket matching, auto-closing pairs, auto-indent, toggle comment) goes to `add-editor-editing`; this change only vendors the files.
  - The `workbench.colorTheme`, `files.associations` and `editor.maxTokenizationLineLength` settings, the theme picker and changing the language mode come with the settings and workbench changes. Until then the theme is Dark 2026 and the line limit is 20,000.
  - The status bar language indicator comes with the workbench shell.
