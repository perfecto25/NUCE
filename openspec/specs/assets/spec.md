# assets Specification

## Purpose
Defines how Nuce vendors and embeds VS Code's built-in data: the `tools/import-vscodium` import of a pinned VS Code release's TextMate grammars, language contributions, language configurations and default color themes; embedding that data in the binary and handing it out lazily on request; and recording third-party attribution and license texts. Reusing VS Code's own data, instead of reinventing it, is what makes languages and colors match VS Code, and the later settings, keybindings and theme features build on the same pipeline.

## Requirements

### Requirement: Vendored VS Code language and theme data
Nuce SHALL vendor, unmodified apart from JSONC→JSON normalization, minification and plist→JSON conversion, the following data from the built-in `extensions/` folder of VS Code at a pinned release tag (initially `1.149.0`):
- every TextMate grammar contributed through `contributes.grammars`;
- every language contribution (`contributes.languages`: `id`, `aliases`, `extensions`, `filenames`, `filenamePatterns`, `firstLine`, `configuration`);
- every grammar contribution's `language`, `scopeName`, `embeddedLanguages`, `tokenTypes`, `injectTo`, `balancedBracketScopes` and `unbalancedBracketScopes`;
- every `language-configuration.json`;
- the color themes and theme list of `theme-defaults`.

The data SHALL be produced by the import tool `tools/import-vscodium`. The tool SHALL record the source tag and commit in `crates/nuce-assets/data/SOURCE`. Language and grammar contributions SHALL be kept in VS Code's built-in registration order (extension folders in alphabetical order, contributions in manifest order).

#### Scenario: Source is recorded
- **WHEN** `crates/nuce-assets/data/SOURCE` is read by a unit test
- **THEN** it names the VS Code tag `1.149.0` and a 40-character commit hash

#### Scenario: Every grammar contribution resolves
- **WHEN** a unit test walks every grammar contribution in the vendored language data
- **THEN** contributions that share a `scopeName` (one grammar contributed for several languages, such as `source.ini` for `ini` and `properties`) all point at the same grammar file, there is exactly one vendored grammar per distinct `scopeName`, and each one's bytes are available from `nuce-assets` and parse as JSON with a matching top-level `scopeName`

#### Scenario: Every language configuration resolves
- **WHEN** a unit test walks every language contribution that declares a `configuration`
- **THEN** `nuce-assets` returns that language's configuration bytes, and they parse as strict JSON

#### Scenario: Generated index is consistent
- **WHEN** `tools/import-vscodium --check` runs in CI without network access
- **THEN** it exits 0 if `crates/nuce-assets/src/generated.rs` lists exactly the files under `crates/nuce-assets/data/`, and exits non-zero with the differing names otherwise

### Requirement: Embedded assets with lazy access
`nuce-assets` SHALL embed the vendored data in the binary as static bytes. It SHALL expose lookups by grammar scope name, by language id (language configuration) and by theme file name, plus the language data, theme list and source record. Each lookup SHALL return `&'static [u8]` without parsing, decompressing or copying. No asset SHALL be read, parsed or copied at startup unless a caller asks for it.

#### Scenario: Lookup returns static bytes without parsing
- **WHEN** a unit test asks `nuce-assets` for the grammar `source.rust`
- **THEN** it receives a `&'static [u8]` equal to the vendored file, and an unknown scope name returns `None`

#### Scenario: No asset access at empty-workspace startup
- **WHEN** `nuce --measure-startup` runs with an empty workspace, with the asset access counter enabled (test build feature)
- **THEN** no grammar or language-configuration lookup is recorded, and the only theme lookups are the default theme's `include` chain

### Requirement: Third-party attribution for vendored data
Every vendored grammar SHALL have an entry in `crates/nuce-assets/data/licenses.json` giving its upstream source, license and copyright, taken from the extension's `cgmanifest.json`, or MIT with Microsoft copyright when the grammar has no upstream entry. Each entry SHALL carry a non-empty copyright line: the upstream's own notice where its license file or `cgmanifest.json` provides one, otherwise `Copyright (c) <upstream owner> and contributors`. A grammar derived from a second upstream (recorded in `cgmanifest.json` or the extension's grammar update script) SHALL list that upstream too. `NOTICE` SHALL contain a section for the vendored VS Code data that lists every license occurring in `licenses.json` and the grammars under each, with their copyright lines. The full text of every license that occurs SHALL be vendored under `crates/nuce-assets/data/licenses/`, together with any upstream `NOTICE` content required by Apache-2.0, and `NOTICE` SHALL reference those files.

#### Scenario: Every grammar is attributed
- **WHEN** a unit test compares the vendored grammar files with `licenses.json`
- **THEN** every grammar file has exactly one license entry with non-empty `license` and `source` fields

#### Scenario: NOTICE covers every license
- **WHEN** a unit test reads `NOTICE` and `licenses.json`
- **THEN** every distinct license name in `licenses.json` appears in `NOTICE`'s VS Code data section

#### Scenario: License texts and copyright lines are present
- **WHEN** a unit test reads `licenses.json`, `NOTICE` and `crates/nuce-assets/data/licenses/`
- **THEN** every entry has a non-empty copyright line, every distinct license has a non-empty text file there, and `NOTICE` names each of those files
