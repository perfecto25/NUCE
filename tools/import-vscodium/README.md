# import-vscodium

Vendors data from the built-in `extensions/` folder of VS Code into the repository. Node >= 20, no npm
dependencies. Only people who re-import need Node; builds do not.

```sh
node tools/import-vscodium/import.mjs                # import the pinned tag (default 1.149.0)
node tools/import-vscodium/import.mjs --tag 1.150.0 --textmate-ref <sha>
node tools/import-vscodium/import.mjs --check        # offline: src/generated.rs must match data/
```

Options: `--tag` (VS Code tag), `--textmate-ref` (vscode-textmate commit, default pinned in the script),
`--vscode-dir` / `--textmate-dir` (use existing checkouts instead of cloning; for offline development).

## What it writes

Under `crates/nuce-assets/`:
- `data/grammars/<scopeName>.json`: every grammar from `contributes.grammars`, minified; plist grammars converted.
- `data/languages.json`: `{ languages, grammars }`, all contributions in registration order (extension folders
  alphabetical, manifest order). The same grammar may be contributed for several languages.
- `data/language-configuration/<languageId>.json`: JSONC normalized to JSON, one copy per language id.
- `data/themes/<file>.json`, `data/themes.json`: the `theme-defaults` themes (`id`, resolved `label`, `uiTheme`, `path` = file name).
- `data/SOURCE`: tag, commit, textmate commit, import date.
- `data/licenses.json`: upstream, license and copyright per grammar, from each extension's `cgmanifest.json`
  (where an extension has several registrations, the table `GRAMMAR_UPSTREAM` in the script picks one,
  following the extension's `build/update-grammar` script; MIT/Microsoft when there is no entry).
- `data/licenses/<license>.txt`: full text of every license in `licenses.json`, plus `NOTICE-<upstream>.txt` for
  Apache-2.0 upstream NOTICE content. Texts come from cgmanifest `licenseDetail` where present, otherwise
  from the upstream's LICENSE file fetched at its pinned commit (so a re-import needs network access). MIT
  gets the standard text with the holder named per grammar.
- `licenses.json` entries: `scopeName`, `file`, `source`, `license`, `copyright`, `license_file`, and
  `derived_from` (further upstreams) where the grammar has more than one. A missing copyright falls back to
  the upstream's LICENSE copyright line, then `Copyright (c) <owner> and contributors`.
- `src/generated.rs`: static `include_bytes!` tables, sorted by key. Committed; no build script.

Also: the `NOTICE` section between the `BEGIN/END GENERATED SECTION: vscode-data` lines, and the test data
(not embedded) under `crates/nuce-syntax/tests/data/`: `colorize/{fixtures,results}` from
`vscode-colorize-tests` and `first-mate/{first-mate,suite1}` from vscode-textmate `test-cases`.

`--check` re-derives `generated.rs` from `data/` without network access and exits non-zero, naming the
differing files, when it does not match. CI runs it, plus `node --test tools/import-vscodium/import.test.mjs`.
