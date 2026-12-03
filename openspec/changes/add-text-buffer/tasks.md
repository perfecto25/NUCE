# Tasks

## 1. Buffer core and codecs (`nuce-text`)

- [x] 1.1 Create `crates/nuce-text` (`version.workspace = true`, `lints.workspace = true`) and add it to the workspace members. Add `ropey = { version = "1.6", default-features = false, features = ["simd"] }` and `unicode-segmentation = "1"` to `[workspace.dependencies]`. Verify that `cargo build -p nuce-text` passes and that `cargo tree -p nuce-text` shows only these two direct dependencies.
- [x] 1.2 Implement `position` (`Position`, `Range`, `Selection`, ordering) and `TextBuffer`:
  - line count and line content without the EOL;
  - `validate_position` clamping;
  - text/range extraction;
  - `apply_edits` (atomic multi-range replace returning inverse edits);
  - conversion to and from VS Code UTF-16 positions.

  Verify with unit tests.
- [x] 1.3 Implement `codec`: BOM detection, UTF-8 (strict, falling back to lossy with the `lossy` flag), UTF-16 LE/BE decode/encode, CR/LF/CRLF counting, VS Code EOL choice, and normalization (skipped when already uniform). Verify with unit tests, including VS Code `textModel.test.ts` EOL cases ported as a table.
- [x] 1.4 Add tests for every scenario of `line-and-position-addressing`, `vs-code-position-conversion`, `file-decoding` and `line-ending-detection-and-normalization`, each tagged `// spec: text-buffer/<requirement-slug>`. Verify with `cargo test -p nuce-text`.

## 2. Selections, editing, undo and versions (`nuce-text`)

- [x] 2.1 Implement `Selections` with VS Code's `CursorCollection` merge rule and primary tracking. Verify with unit tests.
- [x] 2.2 Implement `Document`:
  - `type_text` (`"\n"` inserts the buffer EOL);
  - `delete_left` (port of VS Code `getLeftDeleteOffset`, including the emoji tables, with attribution);
  - `delete_right` (grapheme clusters);
  - `set_selections`.

  Verify with unit tests.
- [x] 2.3 Implement undo/redo groups with VS Code's grouping rules (the `EditOperationType` state machine), selection restoration, redo clearing, version id and alternative version id, `mark_saved`/`is_dirty`, and `set_eol` as an undoable group. Verify with unit tests, including VS Code `cursor.test.ts` undo-grouping cases ported as a table.
- [x] 2.4 Add a seeded randomized test: 10 000 random edit/undo/redo steps checked against a `String` model. Undoing everything must restore the original text and alternative version id. Verify that it passes with three different seeds.
- [x] 2.5 Add tests for every scenario of `multiple-selections`, `typing-and-line-breaks-at-every-selection`, `delete-left-and-delete-right`, `undo-grouping`, `undo-and-redo-restore-text-and-selections`, `version-ids-and-dirty-state` and `change-end-of-line-sequence`, each tagged `// spec: text-buffer/<requirement-slug>`. Verify with `cargo test -p nuce-text`.

## 3. Clipboard text (`nuce-text`)

- [x] 3.1 Implement `ClipboardData`, `Document::copy`, `Document::cut` (VS Code `DeleteOperations.cut` line rules) and `Document::paste` (multi-cursor text, spread, paste-on-new-line, EOL normalization, own undo group). Verify with unit tests.
- [x] 3.2 Add tests for every scenario of `copy-and-cut-text` and `paste-distribution`, each tagged `// spec: text-buffer/<requirement-slug>`. Verify with `cargo test -p nuce-text`.

## 4. Background load and save (`nuce-text`)

- [x] 4.1 Implement `io::load(path, default_eol, on_done)` and `io::save(snapshot, path, on_done)` on spawned threads, plus `Document::snapshot()` (rope clone with encoding/BOM/EOL and the alternative version id). Errors name the path. Verify with unit tests using temp files.
- [x] 4.2 Add tests for every scenario of `saving-preserves-encoding-bom-and-eol` and `background-file-loading-and-saving`, each tagged `// spec: text-buffer/<requirement-slug>`. The 100 MB non-blocking scenario generates its file in a temp dir. Also add the dirty-state scenarios that involve saving. Verify with `cargo test -p nuce-text`.

## 5. Large-file performance gate

- [x] 5.1 Write `crates/nuce-text/tests/large_file.rs` (`#[ignore]` tests, release mode). It generates the LF and CRLF reference files and measures load, edit latency, line access, retained/peak heap (counting global allocator in the test binary) and undo growth. It prints `name=value` lines and fails on any budget violation. Verify by running `cargo test --release -p nuce-text --test large_file -- --ignored --nocapture` locally, and include the numbers in the report.
- [x] 5.2 Extend `scripts/perf/gate.sh` to run the large-file benchmark, add its values to the summary table (with budgets and pass/fail), and fail on violation. Extend `scripts/perf/test_gate.sh` with stubbed large-file output (one pass case and one failing case). Verify that both scripts pass locally.
- [x] 5.3 Add tests for every `large-file-budgets` scenario, each tagged `// spec: performance/large-file-budgets` (in Rust, or `# spec:` in the shell tests). Verify with `scripts/perf/test_gate.sh` and the release benchmark.

## 6. Integration

- [x] 6.1 Run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `openspec validate add-text-buffer --strict` and `scripts/perf/gate.sh`. All must pass.
