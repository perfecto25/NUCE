# Design

## Context

M1 step 4. Sources mirrored (VS Code tag `1.149.0`, vscode-textmate `main` = 9.x, December 2026; copies for implementers are in the orchestrator's scratchpad and cited in each brief):
- `vscode-textmate/src/`:
  - `grammar/grammar.ts`, `grammar/tokenizeString.ts`
  - `rule.ts`, `matcher.ts`, `theme.ts`, `encodedTokenAttributes.ts`, `registry.ts`
  - the injection code in `grammar/grammar.ts`
- `vscode/src/vs/editor/common/model/textModel.ts`: the large-file thresholds.
- `vscode/src/vs/editor/common/model/textModelTokens.ts`: `TokenizerWithStateStore`, `TrackingTokenizationStateStore`, `tokenizeHeuristically`, `findLikelyRelevantLines`, `DefaultBackgroundTokenizer`.
- `vscode/src/vs/editor/common/tokens/contiguousTokensStore.ts`: `acceptEdit`.
- `vscode/src/vs/workbench/services/textMate/browser/tokenizationSupport/*`: line length limit, 500 ms limit, the stopped-early state rule.
- `vscode/src/vs/editor/common/services/languagesAssociations.ts`, `languagesRegistry.ts`: language identification.
- `vscode/src/vs/workbench/services/themes/common/colorThemeData.ts`: theme loading and the include chain.
- `vscode/src/vs/platform/theme/common/colors/*.ts`, `vscode/src/vs/editor/common/core/editorColorRegistry.ts`: the color defaults.
- `vscode/extensions/vscode-colorize-tests`: the conformance fixtures.

VS Code and vscode-textmate are MIT. Ported code carries an attribution comment.

## Goals / Non-Goals

**Goals**
- The same scopes and the same colors as VS Code for every built-in language and theme, proven by VS Code's own colorize tests.
- Nothing syntax-related at startup with an empty workspace. A grammar is parsed only when a document of that language, or one embedding it, is opened.
- The UI thread never tokenizes. Typing never shows a flash of uncolored text.

**Non-goals:** see proposal.

## Decisions

### Crates and dependency direction
```
apps/nuce → nuce-editor → nuce-syntax → nuce-assets
                       ↘ nuce-render, nuce-text
```
`nuce-syntax` depends on `nuce-text` (rope snapshots, `LineEdit`) and `nuce-assets`. `nuce-assets` depends on nothing in the workspace.

### Asset pipeline
- `tools/import-vscodium/import.mjs` is a Node script with no npm dependencies. Node is only needed by people who re-import, not by builds.
- It does a sparse clone of `microsoft/vscode` at the pinned tag (`--tag 1.149.0` by default) and writes these files:
  - `crates/nuce-assets/data/grammars/<scopeName>.json`: one file per grammar, minified, with plist grammars converted to JSON.
  - `crates/nuce-assets/data/languages.json`, in extension-folder order (alphabetical, the same as VS Code's built-in scan order), holding:
    - every language contribution: `id`, `aliases`, `extensions`, `filenames`, `filenamePatterns`, `firstLine`, `configuration`;
    - every grammar contribution: `language`, `scopeName`, `path`, `embeddedLanguages`, `tokenTypes`, `injectTo`, `balancedBracketScopes`, `unbalancedBracketScopes`.
  - `crates/nuce-assets/data/language-configuration/<languageId>.json`: normalized from JSONC to JSON. Where several languages share one file, it is copied per language id.
  - `crates/nuce-assets/data/themes/<file>.json`: normalized JSON, with each theme's `include` kept as a file name.
  - `crates/nuce-assets/data/themes.json`: the `theme-defaults` `contributes.themes` list (`id`/`label`, `uiTheme`, `path`).
  - `crates/nuce-assets/data/SOURCE`: the tag, the commit and the import date.
  - `crates/nuce-assets/data/licenses.json`: for every vendored grammar, its upstream repository, license and copyright, from the extension's `cgmanifest.json` (MIT for files without an upstream entry).
  - `crates/nuce-assets/src/generated.rs`: a static table `(&str name, &[u8] include_bytes!(…))` per category. It is committed, so building needs no build script.
  - Test data, for tests only and not embedded:
    - `crates/nuce-syntax/tests/data/colorize/{fixtures,results}` from `extensions/vscode-colorize-tests/test/`;
    - `crates/nuce-syntax/tests/data/first-mate/` from vscode-textmate `test-cases/first-mate` and `suite1`, at a recorded commit.
- `--check` re-derives `generated.rs` from the data directory without network access and fails on a difference. CI runs it.
- NOTICE gains a "VS Code built-in grammars, language data and themes" section, generated from `licenses.json` and grouped by license.
- Embedding with `include_bytes!` puts about 5.2 MB of grammars (84 files, measured at import) and about 0.2 MB of configurations and themes in read-only data. These pages are file-backed and paged in only when read, so `RssAnon` and startup are unaffected. Compressing the data was rejected because it would add a decompression dependency, and decompressing would cost private memory.

### TextMate engine (`nuce-syntax::textmate`)
- A port of vscode-textmate's `Registry`, `Grammar`, `RuleFactory`, the compiled rule kinds (`MatchRule`, `IncludeOnlyRule`, `BeginEndRule`, `BeginWhileRule`, `CaptureRule`), `RegExpSource` (the anchor variants `\A`/`\G` with the four cached compilations, and back-reference substitution for `end`/`while`), the scope-selector matcher (`matcher.ts`: `L:`/`R:` priorities, `-`, `|`, `,`, parentheses), injections (grammar `injections` and external `injectTo` grammars), `StateStack` (structural equality and a hash), `AttributedScopeStack`, and `EncodedTokenAttributes`.
- **Regex:** `onig` (bundled Oniguruma, Ruby syntax plus the options vscode-oniguruma uses, `ONIG_OPTION_CAPTURE_GROUP`). One `OnigScanner` equivalent per compiled rule set is a list of `onig::Regex`, searched with `search_with_param` from the position. The earliest match wins, ties go to the lowest index, the same as `OnigScanner.findNextMatchSync`. A rule set whose total pattern count is large may use `onig::RegSet` when the conformance tests are identical; that choice is left to measurement.
- **Offsets:** Oniguruma runs on UTF-8 here, while vscode-oniguruma runs on UTF-16. Token start offsets are produced in UTF-8 byte offsets, the rope's native unit. The colorize tests compare token text, not offsets, so they are unit-agnostic. `editor.maxTokenizationLineLength` is compared in UTF-16 code units (computed while scanning the line), to keep the 20,000 limit identical to VS Code's.
- **Time limit:** the tokenize loop checks `Instant::elapsed()` every 64 iterations. It stops after 500 ms with `stopped_early`. VS Code's rule then applies: tokens produced so far are kept, the remainder of the line stays in the last token's scopes, and the line's end state is its start state.
- Grammars are parsed from JSON with `serde_json` into `RawGrammar` on first request, through `nuce-assets`. Rules compile lazily, as in vscode-textmate: `getCompiledRuleId` on first use, and regexes compile on first scan.

### Language identification (`nuce-syntax::languages`)
- Built once on first use from `languages.json`.
- Associations are registered in file order. Lookups walk them in reverse, so the last registration wins, and the order of precedence is:
  1. exact file name (case-insensitive);
  2. the longest `filenamePattern` glob (on the full path when the pattern contains `/`);
  3. the longest extension (case-insensitive suffix);
  4. `firstLine` (an Oniguruma regex on the first line, without a BOM);
  5. otherwise `plaintext`.
- The glob subset is VS Code's `glob.ts`: `*`, `**`, `?`, `{a,b}` and `[…]`, in a small hand-written matcher.
- Only the first line of the document is read, and only when the path gives no match.

### Themes (`nuce-syntax::theme`)
- `ColorTheme::load(file)` follows `include` recursively. Included themes come first; the including file's `colors` override them key by key, and its `tokenColors` are appended. Built-in theme names are mapped to files by `themes.json` (`Dark 2026` → `2026-dark.json`, and so on).
- Token colors are a port of vscode-textmate's `Theme`/`ParsedThemeRule`/`ThemeTrieElement`:
  - matching scopes with parent-scope specificity;
  - `fontStyle` (`italic`, `bold`, `underline`, `strikethrough`; `""` resets);
  - a color map;
  - the default rule from `editor.foreground`/`editor.background`.
- Workbench colors: `ColorTheme::color(key)` returns the theme's value, or else the color-registry default for the theme type (`dark`, `light`, `hcDark`, `hcLight`). The defaults table covers every key `EditorColors` reads, ported from the registry files. As in VS Code's `resolveColorValue`, a default is either a constant (hand-evaluated, including constant `transparent(...)` results), unset, a reference to another key, or `transparent(key, f)` of another key. References are resolved against the active theme at lookup time, so a theme's own values show through (e.g. Dark Modern's `quickInput.background` follows its `editorWidget.background`). Each entry cites its 1.149.0 registry line.
- Dark 2026 is loaded at startup because the editor background needs it. This means parsing four JSON files totalling about 60 KB. The startup budget test proves the cost stays within `app_ms`.

### Tokenized documents (`nuce-syntax::tokens`)
- **UI-side store:** like VS Code's `ContiguousTokensStore`, a `Box<[u32]>` of `(start_byte, metadata)` pairs per line (plus a trailing sentinel), and an empty box for lines not yet tokenized, with a per-line `heuristic` flag. **Line end states live only in the worker** (`Arc<StateStack>` per line, shared via the engine's state reuse); results don't carry states.
- **Edits (UI thread):** `accept_edit(buffer_after, edits: &[(Range, String)])` takes the validated pre-edit ranges and texts of one applied batch (a `LineEdit` has no columns, so it can't express "typed inside a token"). It ports `ContiguousTokensStore.acceptEdit`, applying edits last to first. Its cost is O(edited lines) plus one memmove of the line table when lines are inserted or removed, the same as upstream's array splice. Tokens on unchanged text keep their colors, and text inserted inside a token takes that token's metadata. So typing shows the old colors immediately and never flashes the foreground color. `nuce-text` must therefore expose each applied batch's content changes (pre-edit range plus inserted text, like VS Code's `IModelContentChange`), including for undo and redo.
- **Worker:** one thread per tokenized document, started at open when a grammar exists and the size limits allow (`TextBuffer::len_utf16`, O(1) from ropey's cached count, and the line count). The grammar is loaded on the worker's first step.
  - It tokenizes forward from the first invalid range in batches of up to 2 ms or 1,000 lines.
  - It stops when the end state converges (the `TrackingTokenizationStateStore` / `RangePriorityQueue` port) and no invalid range remains.
- **Versions and acknowledgement:**
  - Every message carries the document version.
  - Each accurate batch also carries a sequence number. Each edit message carries the highest sequence number the UI has applied.
  - Before applying an edit, the worker re-invalidates every batch the UI hasn't acknowledged. So a batch the UI drops as stale is recomputed, and no line is ever believed valid by the worker without its tokens having reached the UI.
  - `accept_edit` first drains and applies the results for the current version.
- **Viewport priority:** when the viewport starts past the first invalid line, the worker first tokenizes the still-invalid visible lines heuristically (a `findLikelyRelevantLines` state guess). It posts those tokens marked `heuristic`; they are drawn, and are replaced as the frontier passes. Heuristic states are never stored.
- **Limits:**
  - A document over 20 MB (UTF-16 length) or over 300,000 lines at open is permanently too large, and no worker is started.
  - A line of 20,000 or more UTF-16 code units gets one token with default metadata, and its state passes through unchanged.
- **UI guard:** the engine's tokenize and grammar-load paths are reachable only from the worker core, which runs under a thread-local scope (asserted). Tests also assert zero lines tokenized and zero grammars parsed across UI-side calls.
- `WorkerMode::Manual` mirrors word wrap's: in tests, `run_worker_step()` runs one step on the caller's thread.

### Threads
| Work | Thread |
|---|---|
| Language identification, theme load and match table, token rebase on edit, painting | UI |
| Grammar JSON parse, rule compilation, regex compilation, tokenization | tokenizer worker |
| Asset access | either (static bytes) |

The UI thread never parses a grammar. The worker loads the grammar (and any embedded grammar it hits) itself, from static bytes.

### Rendering: styled runs
- A new scene item, `Item::StyledText { x, baseline, text, family, size, spans: Vec<(Range<usize>, SpanStyle)> }`, where `SpanStyle = { color, bold, italic, underline, strikethrough }`.
- It is shaped once with a cosmic-text `AttrsList`: weight 700 for bold, `Style::Italic` for italic, and the face's own variants when the family has them, otherwise regular.
- Underline and strikethrough are drawn as rectangles 1 device pixel thick. The underline sits at the font's `underline_position` and the strikethrough at half the x-height, read from swash metrics.
- `Item::Text` stays as it is.
- The editor uses one styled run per visible line segment, so the editor's shaped-line cache key gains the line's font-style (bold/italic) runs. Colors and decorations are not part of any shaping key, so a color change never reshapes.

### Editor
- `EditorColors::from_theme(&ColorTheme)` replaces `dark_modern()`. Each field reads the key named in its doc comment.
- The editor holds an optional `TokenizedDocument`:
  - `prepare_frame` drains worker results and sends the viewport range;
  - `apply_edits` calls `accept_edit`;
  - `shaped_view_line` turns the line's tokens into spans, through the theme's color map.
- The goldens are regenerated with Dark 2026 colors. A new golden shows a highlighted Rust sample.

### Ready for declarative extensions (post-M1)
Extension themes, grammars and language contributions use the same formats as the built-ins. To avoid a refactor when they arrive:
- The grammar `Registry`, the language registry and `ColorTheme` read their inputs through an `AssetSource` trait, with these methods:
  - `grammar(scope)`
  - `language_configuration(id)`
  - `theme(file)`
  - `languages()`
  - `themes()`
- Each method returns `Option<Cow<'static, [u8]>>`, since a source may lack a file. Only the built-in source (`nuce-assets`) exists for now. Lookups walk the sources in order.
- Language contributions are registered per source in order, so later registrations win (the same rule as VS Code for extensions).
- Parsing JSONC and plist at runtime is not added now. External sources will need it later.

## New dependencies

| Crate | Why | Size / startup | License |
|---|---|---|---|
| `onig` 6.5 (`default-features = false`: no bindgen/libclang; `onig_sys` still bundles Oniguruma, using pre-generated bindings) | Oniguruma is the regex dialect every TextMate grammar is written for. `fancy-regex` and `regex` lack `\G`, possessive quantifiers, lookbehind variants and Oniguruma's Unicode property names, which would break grammars. | +~600 KB; nothing runs until the first grammar is used; builds with `cc` (C toolchain already present for wgpu/winit deps on CI) | MIT (crate), BSD-2-Clause (Oniguruma) |
| `serde` + `serde_json` | Parsing grammars, themes and language data. They are the de-facto standard and are already in the lock file transitively. | Small; only theme parsing (~60 KB) runs at startup | MIT OR Apache-2.0 |

## Risks / Trade-offs

- **The UTF-8 vs UTF-16 regex engine:** Oniguruma's behavior is the same apart from offsets, which are handled above. Any colorize fixture that still differs is reported to the orchestrator as a contract problem. Implementers don't skip it silently.
- **Repository size:** the test data adds about 14 MB (mostly colorize results). This is accepted, because these are the parity proofs.
- **Cross-compiling `onig_sys` for linux arm64 and windows in the release workflow:** the release CI job is checked in group 7.
