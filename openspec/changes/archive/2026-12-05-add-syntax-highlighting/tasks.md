# Tasks

## 1. Asset import tool and `nuce-assets` crate

- [x] 1.1 Write `tools/import-vscodium/import.mjs` (Node ≥ 20, no npm dependencies) with a `README.md`. The tool sparse-clones `microsoft/vscode` at `--tag` (default `1.149.0`) into a temp directory, then:
  - walks `extensions/*/package.json` in alphabetical folder order;
  - writes everything listed in design.md "Asset pipeline": grammars (JSON minified, plist converted), `languages.json`, `themes.json`, per-language `language-configuration` and themes (JSONC normalized to strict JSON), `SOURCE`, `licenses.json` (from `cgmanifest.json`) and `src/generated.rs`;
  - copies `vscode-colorize-tests/test/{colorize-fixtures,colorize-results}` to `crates/nuce-syntax/tests/data/colorize/`;
  - copies vscode-textmate `test-cases/{first-mate,suite1}` at a pinned commit (`--textmate-ref`) to `crates/nuce-syntax/tests/data/first-mate/`, recording that commit in `SOURCE`.
  - Implement `--check` (offline): re-derive `generated.rs` from `data/` and diff it.
- [x] 1.2 Create `crates/nuce-assets` (workspace version and lints, no workspace dependencies). Its public API:
  - `grammar(scope) -> Option<&'static [u8]>`
  - `language_configuration(language_id) -> Option<&'static [u8]>`
  - `theme(file) -> Option<&'static [u8]>`
  - `languages_json()`, `themes_json()`, `source()`
  - an access counter behind a `counters` cargo feature.
  - Run the import, and commit the data and test data.
- [x] 1.3 Generate the vendored-data section of `NOTICE` from `licenses.json` (the tool rewrites the section between markers). Add a CI step running `node tools/import-vscodium/import.mjs --check`.
- [x] 1.4 Add tests for every scenario of assets `vendored-vs-code-language-and-theme-data`, `embedded-assets-with-lazy-access` (the startup scenario's measurement lives in group 7, and the counter API is tested here) and `third-party-attribution-for-vendored-data`, each tagged `// spec: assets/<requirement-slug>`. Verify with `cargo test -p nuce-assets` and `node tools/import-vscodium/import.mjs --check`.

## 2. TextMate engine (`nuce-syntax::textmate`)

- [x] 2.1 Create `crates/nuce-syntax` (depends on `nuce-assets`, `nuce-text`, `onig`, `serde`, `serde_json`; add them to `[workspace.dependencies]`, with `onig` `default-features = false` (bundled Oniguruma, pre-generated bindings)). Add a `counters` feature that counts grammar parses, regex compiles and worker threads.
- [x] 2.2 Port the vscode-textmate core, with an attribution comment per file:
  - raw grammar types (serde);
  - `RuleFactory` and the compiled rules;
  - `RegExpSource`, with anchor-variant caching and back-reference substitution;
  - the scanner over `onig` (earliest match, lowest index on ties, `\G` via the search start);
  - `StateStack` (structural `Eq` + `Hash`) and `AttributedScopeStack`;
  - `EncodedTokenAttributes`;
  - `tokenizeString` with `while` handling and the time limit (checked every 64 iterations; tests can override it);
  - `stopped_early` semantics.
- [x] 2.3 Port `matcher.ts` (scope-selector parser and matcher) and injections: grammar `injections`, plus `injectTo` grammars resolved through a `Registry`. The `Registry` loads grammars lazily from `nuce-assets` by scope, parses each at most once, resolves `embeddedLanguages`/`tokenTypes` from the grammar contribution, and is `Send + Sync`.
- [x] 2.4 Add a first-mate/suite1 runner over `tests/data/first-mate`, plus a colorize-scope runner over `tests/data/colorize` that checks token text and scopes only. For the colorize runner, map each fixture's extension to a scope with a fixed table in the test; group 3 switches it to language identification. Every case must pass. A case that can't pass because of an Oniguruma UTF-8 vs UTF-16 difference is reported to the orchestrator; never skip one silently.
- [x] 2.5 Add tests for every scenario of `textmate-tokenization-semantics` and `lazy-grammar-loading`, plus the long-line and slow-line scenarios of `tokenization-limits`, each tagged `// spec: syntax-highlighting/<requirement-slug>`. Verify with `cargo test -p nuce-syntax`.

## 3. Themes and language identification (`nuce-syntax`)

- [x] 3.1 Port vscode-textmate `theme.ts` (`parseTheme`, `ThemeTrieElement`, the color map, `fontStyle`). Implement `ColorTheme`:
  - `load(label)` via `themes.json`, following the `include` chain;
  - `colors` override semantics;
  - `tokenColors` appended in order;
  - `defines(key)` and `color(key)`, with color-registry defaults per theme type for every key in editor-view `editor-colors-from-the-color-theme`. Each default is hand-evaluated and cites its registry line.
  - `token_style(metadata) -> (Color, FontStyle)`.
  - `ColorTheme::default()` is Dark 2026.
- [x] 3.2 Implement `languages`:
  - the registry built from `languages.json` on first use (`OnceLock`);
  - the glob matcher (VS Code `glob.ts` subset);
  - `identify(path, first_line: impl FnOnce() -> Option<String>) -> LanguageId`, with the precedence and last-registered-wins rules;
  - `grammar_scope(language_id)`.
- [x] 3.3 Extend the colorize runner: choose the language with `identify`, and compare every token's resolved foreground against all ten themes' `r` entries.
- [x] 3.4 Add tests for every scenario of `language-identification` and `color-themes-and-token-colors`, each tagged `// spec: syntax-highlighting/<requirement-slug>`. Verify with `cargo test -p nuce-syntax`.

## 4. Tokenized documents and the background worker (`nuce-syntax::tokens`)

- [x] 4.1 Implement the token store: per-line `Box<[u32]>` `(start_byte, metadata)` pairs, `Arc<StateStack>` end states, and the first-invalid-line tracking (`TrackingTokenizationStateStore`). Port `ContiguousTokensStore.acceptEdit` for `accept_edit(buffer, &[(Range, String)])` (validated pre-edit ranges of one batch), in O(edited lines) plus one line-table move.
- [x] 4.2 Implement `TokenizedDocument`:
  - `open(language, &TextBuffer, waker, WorkerMode) -> Option<Self>`: `None` for no grammar or too large (VS Code's thresholds, with UTF-16 length);
  - `accept_edit`, `set_viewport(range)`, `poll()` (applies results whose version matches), and `line_tokens(line) -> (&[u32], heuristic: bool)`;
  - the worker thread, which loads the grammar itself and runs forward batches (2 ms or 1,000 lines) with the convergence stop;
  - viewport priority via `tokenizeHeuristically`/`findLikelyRelevantLines` (port);
  - the long-line rule;
  - `WorkerMode::Manual` with `run_worker_step()`.
- [x] 4.3 Add tests for every scenario of `background-tokenization`, `retokenization-after-edits` and `viewport-tokenization-ahead-of-the-frontier`, plus the large-file scenario of `tokenization-limits`, each tagged `// spec: syntax-highlighting/<requirement-slug>`. Add a randomized test (3 seeds): random edits interleaved with worker steps give the same final tokens as a fresh tokenization. Verify with `cargo test -p nuce-syntax`.

## 5. Styled text runs (`nuce-render`)

- [x] 5.1 Add `SpanStyle` and `Item::StyledText`, and `Scene::styled_text(...)`. Shape the run once with a cosmic-text `AttrsList` (weight 700 for bold, `Style::Italic` for italic, the regular face as fallback). Draw glyphs in their span's color. Draw underline and strikethrough rectangles (at least 1 device pixel thick) from swash metrics.
- [x] 5.2 Add a `Fonts::shape_clusters_styled` (or equivalent) so the editor can get cluster positions for a styled run.
- [x] 5.3 Add tests for every scenario of rendering `styled-text-runs` (scene/position inspection and offscreen goldens using the vendored golden-test fonts; add the subset fonts' italic/bold faces if a golden needs them, with NOTICE entries), each tagged `// spec: rendering/<requirement-slug>`. Verify with `cargo test -p nuce-render`.

## 6. Editor integration (`nuce-editor`)

- [x] 6.1 Replace `EditorColors::dark_modern()`/`GotoBoxColors` constants with `from_theme(&ColorTheme)`, defaulting to Dark 2026. Implement the modified current-line highlight (background, inactive background, and the conditional border with 1 px for high-contrast themes).
- [x] 6.2 Hold an optional `TokenizedDocument` in `Editor`:
  - `Editor::set_language(LanguageId)` or a constructor parameter;
  - edits call `accept_edit`;
  - each frame calls `set_viewport` and `poll`;
  - `shaped_view_line` builds spans from tokens through tab expansion and wrap segments, with span styles part of the cache key;
  - `build_scene` emits `StyledText`;
  - the waker is shared with wrap.
- [x] 6.3 Regenerate the existing editor goldens for Dark 2026, and add the highlighted Rust golden.
- [x] 6.4 Add tests for every scenario of editor-view `viewport-only-text-rendering` (the new and existing ones), `current-line-highlight` and `editor-colors-from-the-color-theme`, each tagged `// spec: editor-view/<requirement-slug>`. Update existing tests that asserted Dark Modern constants. Verify with `cargo test -p nuce-editor`.

## 7. App wiring, performance and CI (`apps/nuce`, `scripts/perf`, `.github`)

- [x] 7.1 In `apps/nuce`:
  - load `ColorTheme::default()` at startup;
  - when opening a file, identify its language (the first line is read only if needed) and pass it to the editor;
  - the empty workspace touches no syntax code beyond the theme.
- [x] 7.2 Add the syntax benchmarks (release, `--ignored` or the perf harness used by the existing editor perf tests):
  - the reference TypeScript file (`test.ts` repeated to 50,000 lines);
  - time to colored viewport, top and middle;
  - retokenization latency;
  - full-tokenization time, frame maxima and token-store heap (counting allocator).
- [x] 7.3 Extend `scripts/perf/gate.sh` and the perf workflow:
  - the counters run for the empty startup;
  - `--measure-startup <reference TS file>`;
  - the new benchmarks.
  - Confirm the release workflow still builds `onig_sys` for every target (linux x64/arm64, macOS arm64/x64, windows x64), and fix the toolchain setup if not.
- [x] 7.4 Add tests for every scenario of the performance requirements `lazy-syntax-loading-at-startup`, `time-to-colored-viewport`, `retokenization-latency` and `background-tokenization-throughput-and-memory`, and for the startup scenario of assets `embedded-assets-with-lazy-access`, each tagged `// spec: <capability>/<requirement-slug>`. Verify with `cargo test --workspace`, the benchmarks and `scripts/perf/gate.sh`.
- [x] 7.5 Update `CLAUDE.md`'s crate map if anything differs, and `docs/plan-m1.md`'s deferred items.
