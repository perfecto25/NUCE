# syntax-highlighting Specification

## Purpose
Defines how Nuce colors source text the way VS Code does: language identification (file name, file-name pattern, extension, first line), a TextMate engine ported from `vscode-textmate` with the same rule, injection and embedded-language semantics, color themes and their token-color matching, and background tokenization on a worker with VS Code's limits, edit rebasing and viewport-first heuristics. Using the same grammars, themes and matching rules gives identical token colors, and later language features (brackets, comments, language mode) build on the language and token information defined here.

## Requirements

### Requirement: Language identification
Nuce SHALL assign each opened document a language id the same way VS Code's `getLanguageIds` does for built-in associations (`languagesAssociations.ts`). Associations come from the vendored language contributions and are checked last-registered first. The first rule that matches decides:
1. **File name:** a file name equal to a contribution's `filenames` entry, compared case-insensitively.
2. **File-name pattern:** a `filenamePatterns` glob (VS Code glob syntax: `*`, `**`, `?`, `{…}`, `[…]`) that matches the file name, or the full path when the pattern contains `/`. The longest matching pattern wins.
3. **Extension:** a file name ending with an `extensions` entry, compared case-insensitively. The longest matching extension wins.
4. **First line:** the document's first line, truncated to its first 1000 characters and without a UTF-8 BOM (VS Code `getFirstLineText(1000)`), matching a contribution's `firstLine` regex. This rule is consulted only when the path matched nothing.
5. **Default:** otherwise the language is `plaintext`.

#### Scenario: Extension match
- **WHEN** the language is identified for `src/main.rs`, `index.d.ts` and `DATA.JSON`
- **THEN** the results are `rust`, `typescript` and `json`

#### Scenario: File name beats extension
- **WHEN** the language is identified for `tsconfig.json` and `settings.json`
- **THEN** both are `jsonc`

#### Scenario: Pattern beats extension
- **WHEN** the language is identified for `tsconfig.base.json` and `Dockerfile.dev`
- **THEN** the results are `jsonc` and `dockerfile`

#### Scenario: Exact file names
- **WHEN** the language is identified for `Makefile` and `GNUmakefile`
- **THEN** both are `makefile`

#### Scenario: First line decides when the path does not
- **WHEN** a file named `run` (no extension) has the first line `#!/usr/bin/env python3`
- **THEN** its language is `python`

#### Scenario: Only the first 1000 characters of the first line are tested
- **WHEN** a file named `data` (no extension) has a first line of 2,000 `a` characters followed by `<svg`, and another file named `data` has a first line of 10 `a` characters followed by `<svg`
- **THEN** the first is `plaintext` and the second is `xml`

#### Scenario: Unknown falls back to plaintext
- **WHEN** a file named `NOTES` has the first line `hello`
- **THEN** its language is `plaintext`

### Requirement: Lazy grammar loading
Nuce SHALL map a language id to the grammar contributed for it, and from there to a scope name. A grammar SHALL be parsed and compiled only when it is first needed: when a document of its language is tokenized, when another grammar includes it by scope name (embedded languages), or when it injects into a grammar being loaded (`injectTo`). Each grammar SHALL be parsed at most once per process. A language without a grammar (for example `plaintext`) SHALL get no tokenizer.

#### Scenario: Only the needed grammar is parsed
- **WHEN** a Rust document is opened and fully tokenized in a fresh process
- **THEN** the grammar parse counter lists `source.rust` and no grammar that `source.rust` neither includes nor receives injections from

#### Scenario: Embedded grammar loads on demand
- **WHEN** a Markdown document containing a fenced code block marked `ts` is tokenized
- **THEN** the `source.ts` grammar is loaded, and the code block's tokens carry that grammar's scopes (names ending in `.ts`, under `meta.embedded.block.typescript`), as in VS Code's colorize results for `md` fixtures

#### Scenario: Parsed once
- **WHEN** two TypeScript documents are opened one after the other
- **THEN** `source.ts` is parsed exactly once

### Requirement: TextMate tokenization semantics
Nuce SHALL tokenize lines with the semantics of vscode-textmate 9.x, covering these features:
- the rule kinds `match`, `begin`/`end` and `begin`/`while`;
- `captures`, `beginCaptures`, `endCaptures` and `whileCaptures`, including captures with nested `patterns`;
- `name` and `contentName` with capture substitutions (`$1`, `${1:/downcase}`, `${1:/upcase}`);
- back-references from `begin` into `end`/`while`;
- the `\A` and `\G` anchors;
- `applyEndPatternLast`;
- `include` of `$self`, `$base`, `#name`, `scope` and `scope#name`;
- grammar `injections`, and `injectionSelector` grammars that inject through `injectTo`, with `L:`/`R:` priorities and the full selector syntax (`-`, `|`, `,`, parentheses);
- `embeddedLanguages` and `tokenTypes` from the grammar contribution.

Regular expressions SHALL use Oniguruma semantics. Each token SHALL carry its scope list and VS Code's encoded metadata (language id, standard token type, font style and foreground color index), and each line SHALL produce an end state that is equal, by structural comparison, to any other end state reached in the same rule stack and scope context.

#### Scenario: vscode-textmate first-mate suite
- **WHEN** the vendored vscode-textmate `first-mate` and `suite1` test cases (including `whileTests.json`) run against the engine
- **THEN** every case's tokens (text and scopes per line) equal the expected tokens

#### Scenario: VS Code colorize fixtures: scopes
- **WHEN** each vendored `vscode-colorize-tests` fixture is tokenized line by line from the initial state, with the language chosen by `language-identification` from its file name
- **THEN** the token texts and scope lists equal those in its `colorize-results` file for every fixture, after merging adjacent tokens on a line that have identical scope lists and dropping empty tokens, which is how VS Code produces those results

#### Scenario: State equality enables convergence
- **WHEN** the same line is tokenized twice from equal start states
- **THEN** the two end states compare equal and have equal hashes

### Requirement: Color themes and token colors
Nuce SHALL load the built-in color themes by their `theme-defaults` id (and also by their display label) (`Dark 2026`, `Dark Modern`, `Dark+`, `Light 2026`, `Light Modern`, `Light+`, `Visual Studio Dark`, `Visual Studio Light`, `Default High Contrast`, `Default High Contrast Light`). Loading follows VS Code's `colorThemeData.ts`:
- **`include` chain:** included themes load first. The including theme's `colors` override them key by key, and its `tokenColors` are appended after theirs.
- **Token colors:** a token's foreground color and font style SHALL be resolved from `tokenColors` with vscode-textmate's theme matching. That covers scope prefix and parent-scope specificity, the last rule winning on equal specificity, `fontStyle` values `italic`/`bold`/`underline`/`strikethrough` with `""` resetting them, and the default foreground and background from `editor.foreground` and `editor.background`.
- **Workbench colors:** `defines(key)` SHALL report whether some file in the include chain sets the key. `color(key)` SHALL return the theme's value for a color key, or else VS Code's color-registry default for the theme's type (`dark`, `light`, `hcDark`, `hcLight`), for at least every key the editor uses.
- **Default theme:** `Dark 2026` (VS Code 1.149 `workbench.colorTheme` default).

#### Scenario: VS Code colorize fixtures: colors in every built-in theme
- **WHEN** each vendored colorize fixture is tokenized and every token's foreground is resolved in each of the ten built-in themes
- **THEN** every token's color equals the color in that theme's entry of the fixture's `colorize-results` (the `#RRGGBB` part of the `r` value)

#### Scenario: Include chain
- **WHEN** `Dark 2026` is loaded
- **THEN** `color("editor.background")` is `#121314` (from `2026-dark.json`), and a key set only in `dark_modern.json` returns `dark_modern.json`'s value

#### Scenario: Registry default for a missing key
- **WHEN** a key the editor uses is defined by no file in a theme's include chain
- **THEN** `color(key)` returns the registry default for that theme's type, and the unit test lists the key, the theme and the expected value

#### Scenario: Font style resolution
- **WHEN** a theme has the rules `{scope: "markup.bold", fontStyle: "bold"}` and `{scope: "markup.bold markup.italic", fontStyle: "italic"}`, and a token's scopes end in `markup.bold markup.italic`
- **THEN** the token's font style is italic only, as in vscode-textmate

### Requirement: Tokenization limits
Nuce SHALL apply VS Code's tokenization limits:
- **Large files:** a document whose text length is over 20 MB (20 × 1024 × 1024 UTF-16 code units) or that has more than 300,000 lines when it is opened SHALL never be tokenized (VS Code `TextModel.LARGE_FILE_SIZE_THRESHOLD` / `LARGE_FILE_LINE_COUNT_THRESHOLD`). The decision is made at open and SHALL NOT change later.
- **Long lines:** a line of 20,000 or more UTF-16 code units SHALL be emitted as one token with the language's default metadata, and its end state SHALL equal its start state (VS Code `editor.maxTokenizationLineLength`, default 20,000).
- **Slow lines:** tokenizing one line SHALL stop after 500 ms. The tokens produced so far are kept, and the line's end state equals its start state (VS Code `tokenizeLine2(…, 500)` with the stopped-early rule).

#### Scenario: Large file is not tokenized
- **WHEN** a 300,001-line TypeScript document is opened
- **THEN** no tokenizer worker is started and every line is drawn in `editor.foreground`

#### Scenario: Long line is one token
- **WHEN** a TypeScript line contains `"` followed by 19,999 more characters (20,000 UTF-16 code units)
- **THEN** that line has a single token with the default metadata, and the next line is tokenized from the same state as if the long line were absent

#### Scenario: Slow line stops early
- **WHEN** a test grammar with a catastrophically backtracking pattern tokenizes a line, with the time limit lowered to 50 ms for the test
- **THEN** the call returns within 150 ms, marks the result `stopped_early`, keeps the tokens produced before the stop, and returns the start state as the end state

### Requirement: Background tokenization
For each document with a grammar and within the size limits, Nuce SHALL tokenize on a worker thread, never on the UI thread, using a snapshot of the text. It SHALL keep per-line tokens and end states, and SHALL tokenize forward from the first line whose end state is invalid. Results SHALL carry the document version they were computed for, and results for an older version SHALL be discarded. Until a line has tokens, it SHALL be drawn in `editor.foreground`.

#### Scenario: Whole document is tokenized in the background
- **WHEN** a 5,000-line TypeScript document is opened (worker in manual mode, stepped to completion)
- **THEN** every line's tokens equal those of a straight top-to-bottom tokenization, and the UI-thread calls involved never invoke the tokenizer

#### Scenario: Stale results are dropped
- **WHEN** the worker posts results for version 3 after the document has moved to version 4
- **THEN** the results are not applied, and the worker's next results are for version 4

### Requirement: Retokenization after edits
On each edit, Nuce SHALL rebase the stored tokens on the UI thread in time proportional to the edited lines, plus at most one move of the per-line table when lines are inserted or deleted (VS Code `ContiguousTokensStore.acceptEdit`, which splices its line array the same way). Tokens on unchanged text keep their metadata, inserted text inside a token takes that token's metadata, and the first edited line becomes the first invalid line. The worker SHALL then retokenize from the first invalid line and SHALL stop advancing once a recomputed end state equals the stored end state for that line (the convergence rule), if no later line is invalid.

#### Scenario: Typing keeps colors until retokenized
- **WHEN** the character `x` is typed inside a string token in the middle of a fully tokenized line, before the worker runs again
- **THEN** the line's tokens show `x` with the string token's metadata, and the tokens before and after keep theirs

#### Scenario: Local edit converges after one line
- **WHEN** a character is inserted inside an identifier on line 2,500 of a fully tokenized 5,000-line TypeScript document
- **THEN** the worker retokenizes exactly one line and the document is fully valid again

#### Scenario: Opening a block comment retokenizes to the end
- **WHEN** `/*` is inserted at the start of line 9 (0-based) of a fully tokenized 5,000-line TypeScript document that contains no `*/`
- **THEN** the worker retokenizes lines 9 through 4,999 (4,991 lines), and every token on them carries a `comment.block` scope

### Requirement: Viewport tokenization ahead of the frontier
When the visible range starts past the first invalid line, the worker SHALL first tokenize the visible lines that are still invalid. It does so from a guessed start state, using VS Code's `tokenizeHeuristically` with `findLikelyRelevantLines`, and SHALL mark those tokens as heuristic. Heuristic tokens SHALL be drawn, and SHALL be replaced by accurate tokens when the forward pass reaches those lines.

#### Scenario: Jumping far ahead shows colors before the frontier arrives
- **WHEN** a 50,000-line TypeScript document is opened and immediately scrolled so line 40,000 is the first visible line (worker in manual mode)
- **THEN** the first worker step posts heuristic tokens for the visible lines while the forward frontier is still before line 40,000, and once the frontier passes the visible lines their tokens are accurate and equal a straight top-to-bottom tokenization
