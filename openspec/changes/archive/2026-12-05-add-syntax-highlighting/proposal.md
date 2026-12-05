# Proposal

## Why

The editor shows every file in one color. Syntax highlighting is the single most visible difference between Nuce and VS Code, and the later language features (bracket matching, auto-close, toggle comment, language mode in the status bar) all depend on knowing each file's language and each token's type. VS Code colors text with TextMate grammars and theme `tokenColors`, tokenized in the background. Using the same grammars, the same theme files and the same matching rules is the only way to get identical colors.

This is M1 step 4 (`docs/plan-m1.md`). It also brings in the assets pipeline from the plan (`tools/import-vscodium`, the `nuce-assets` crate), which the later settings, keybindings and theme picker changes will reuse.

## What Changes

- **Assets:**
  - A new import tool, `tools/import-vscodium`, vendors data from VS Code **1.149.0**'s built-in `extensions/` folder:
    - every TextMate grammar;
    - every `contributes.languages` / `contributes.grammars` entry;
    - every `language-configuration.json`;
    - the `theme-defaults` color themes.
  - The tool normalizes JSONC files to strict JSON at import time and records the source tag and commit.
  - A new crate, `nuce-assets`, embeds the data in the binary and hands out bytes lazily on request.
  - Third-party licenses are recorded in `NOTICE`.
- **Syntax highlighting:** a new crate, `nuce-syntax`, with:
  - a TextMate engine ported from `vscode-textmate` 9.x, with the same rule semantics, injections, embedded languages and encoded token metadata (language, standard token type, font style, foreground);
  - language identification (VS Code's `getLanguageIds`: file name, then file-name pattern, then extension, then first line, else `plaintext`);
  - color theme loading (the `include` chain, `colors`, `tokenColors`) with VS Code's theme-rule matching;
  - a background tokenizer per document, with VS Code's limits:
    - `editor.maxTokenizationLineLength` 20,000;
    - a 500 ms limit per line;
    - no tokenization for files over 20 MB or 300,000 lines.
  - The tokenizer runs on a worker, never on the UI thread. It rebases the stored tokens on each edit, retokenizes until the line states converge, and tokenizes the viewport ahead of the frontier using VS Code's state heuristic.
- **Default theme: Dark 2026**, as in VS Code 1.149. Editor colors now come from the active theme (with VS Code's color-registry defaults for missing keys) instead of the hard-coded Dark Modern table. The existing editor golden images are regenerated.
- **Rendering:** text runs with per-range color and font style (bold, italic, underline, strikethrough), shaped once per run.
- **Editor view:** lines are drawn in token colors. Lines without tokens yet use `editor.foreground`.
- **Performance:**
  - No syntax work at startup with an empty workspace.
  - A budget for the first correctly colored viewport.
  - A budget for retokenizing after an edit.
  - Budgets for background throughput and token memory.

## Capabilities

### New Capabilities
- `assets`: vendored VS Code data, its import tool, embedding, lazy access and attribution.
- `syntax-highlighting`: language identification, the TextMate engine, color themes and token colors, and background tokenization.

### Modified Capabilities
- `rendering`: styled text runs.
- `editor-view`: token-colored text and theme-driven editor colors.
- `text-buffer`: per-batch content-change records (the tokenizer needs exact edit ranges, including for undo and redo).
- `performance`: budgets for lazy syntax loading, the first colored viewport, retokenization, throughput and token memory.

## Non-goals

- **Moved to `add-editor-editing`:** using `language-configuration` (bracket matching, auto-closing pairs, auto-indent, comments). This change only vendors and exposes the files.
- **Not in this change:**
  - Semantic highlighting.
  - Tree-sitter.
  - Theme `fontFamily`/`fontSize`/`lineHeight` token rules (the newer vscode-textmate `fonts` output).
  - Bracket pair colorization.
- **Theme picker, the `workbench.colorTheme` setting, `files.associations`, the `editor.maxTokenizationLineLength` setting, and changing language mode:** these come in the settings/workbench changes. This change uses fixed defaults: Dark 2026 and 20,000.
- **Status bar language indicator:** comes with the workbench shell.
- **`nuce-bus`:** the tokenizer worker uses channels of plain data messages, the same as the word-wrap worker. Moving it onto the bus is a later change.
- **Extension-contributed grammars and themes:** post-M1.
