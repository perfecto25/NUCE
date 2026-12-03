# Design

## Context

This is the second M1 change (see `docs/plan-m1.md`, step 2). It builds the document model that `add-editor-view`, `add-syntax-highlighting`, `add-workbench-shell` and the post-M1 extension host will sit on. The rules it mirrors were read from VS Code's sources: `pieceTreeTextBufferBuilder.ts`, `cursorTypeEditOperations.ts`, `cursorDeleteOperations.ts`, `strings.ts` (`getLeftDeleteOffset`), `viewModelImpl.ts` (`getPlainTextToCopy`) and `cursorCollection.ts`. The spec cites each one where it applies. Nothing in the binary changes yet.

## Goals / Non-Goals

**Goals**
- A correct, well-tested buffer whose editing rules match VS Code's.
- O(log n) edits and line access, so a 100 MB file is as responsive as a small one.
- APIs the editor view can drive directly (selections in, selections out), and that stay serializable-friendly for `nuce-bus` later.

**Non-goals:** see the proposal. In short: no system clipboard, no cursor movement commands, no language-aware editing, no non-UTF encodings, no UI.

## Decisions

### Crate and module layout
`crates/nuce-text` (lib, no Nuce dependencies):

| Module | Responsibility |
|---|---|
| `buffer` | `TextBuffer`: rope, EOL, encoding, line/position API, VS Code position conversion, `apply_edits` (atomic multi-range replace). Low-level, no selection or undo knowledge. |
| `position` | `Position { line: u32, column: u32 }` (column = UTF-8 byte offset in line content), `Range`, `Selection { anchor, active }`, ordering and validation. |
| `selection` | `Selections`: sorted, merged set with a primary index (VS Code `CursorCollection` merge rule). |
| `edit` | `Document`: the editing state machine (buffer, selections, undo/redo, version ids, previous edit kind). Implements `type_text`, `delete_left`, `delete_right`, `set_selections`, `undo`, `redo`, `set_eol`, `copy`, `cut`, `paste`, `mark_saved`. |
| `undo` | Undo groups. Each stores the forward edits, the inverse edits, selections before and after, and the alternative version ids. |
| `clipboard` | `ClipboardData { text, multicursor_text: Option<Vec<String>>, from_empty_selection: bool }`, copy/cut computation and paste distribution. |
| `codec` | BOM detection, UTF-8/UTF-16 decode and encode, EOL counting and normalization. Pure functions over byte slices. |
| `io` | `load(path, default_eol, on_done)` and `save(snapshot, path, on_done)`, run on a spawned thread. |

`Document` is what the editor view will own. `TextBuffer` stays usable on its own for tests and benchmarks.

### Dependencies (justified)
| Crate | Why | Cost |
|---|---|---|
| `ropey` 1.6 (`default-features = false`, features `simd`) | A mature rope with O(log n) edits, char/byte/line indexing and cheap clones (shared chunks), so saving can work from a snapshot. Default features are off so that **only LF** counts as a line break: Unicode separators (U+2028, NEL, …) are not line breaks in VS Code, and the buffer holds a single normalized EOL. For CRLF buffers each line ends with `\r\n`; the line API strips it. | ~60 KB of code; MIT. No startup cost: nothing loads until a file opens. |
| `unicode-segmentation` 1.x | Grapheme clusters for `deleteRight` (VS Code moves right by grapheme). Already in `Cargo.lock` through cosmic-text, so it adds no new code. | MIT/Apache-2.0. |

The UTF-16 codecs use `std` (`char::decode_utf16`, `encode_utf16`), so `encoding_rs` is not needed until non-UTF encodings arrive. The emoji tables needed by `getLeftDeleteOffset` (`isEmojiImprecise`, emoji modifiers) are ported as small range tables from VS Code `strings.ts` (MIT), with attribution in the source file.

### Positions and offsets
- Columns are UTF-8 byte offsets, because the renderer (cosmic-text) and the future tokenizer both work in byte ranges within a line. Ropey indexes chars internally; conversions go through `line_to_byte`/`byte_to_char`, all O(log n).
- VS Code (UTF-16) conversion works per line: walk the line's chars up to the target. This is O(line length), acceptable because it is only used at the extension-host boundary.

### Loading pipeline (worker thread)
1. `std::fs::read` the whole file.
2. Detect the BOM. For UTF-8, `str::from_utf8` validates without copying. If validation fails, fall back to `String::from_utf8_lossy` and set `lossy`. UTF-16 decodes into a new `String`.
3. In one pass, count CR, LF and CRLF and choose the EOL per the spec. Normalize only if some line break differs from the chosen EOL; otherwise the text is reused as is.
4. Build the rope with `Rope::from_str` and drop the temporaries. Peak memory is roughly file bytes plus rope (≈ 2.1×); retained memory is the rope (≈ 1.1×). These are what the 2.5× and 1.5× budgets bound.
5. Call `on_done(Result<LoadedDocument, LoadError>)` on the worker thread. Callers bridge to their own event loop (the app will wake winit through its `EventLoopProxy`); `nuce-text` stays unaware of the UI.

Save: `Document::snapshot()` ends the current undo group (as VS Code does when a save starts) and clones the rope (O(1), shared chunks) plus the encoding, BOM and EOL. The worker encodes it chunk by chunk into a `BufWriter` over the target path and calls `on_done`. The UI marks the buffer saved with the alternative version id that the snapshot was taken at, so edits made during the save keep the buffer dirty. Writing is in-place truncate-and-write, matching VS Code's default. Atomic save and permission handling are workbench concerns.

### Edits and undo
- `apply_edits(&[(Range, String)])` validates and sorts the ranges and rejects overlaps (a programming error, since selections are already merged). It applies them from last to first so earlier offsets stay valid, and returns the inverse edits. New cursor positions are computed in pre-edit coordinates, then shifted by the cumulative deltas.
- Undo group: `Vec<Edit>` forward, `Vec<Edit>` inverse, `selections_before`, `selections_after`, `alt_version_before`, `alt_version_after`. Typing joined into an open group appends edits to the same group and updates `selections_after`.
- Version ids: `version_id` increments on every applied change. `alternative_version_id` takes a fresh value on new edits and is restored from the group on undo/redo. This is the same scheme VS Code's `TextModel` uses.
- The previous edit kind (`Other`, `DeletingLeft`, `DeletingRight`, `TypingOther`, `TypingFirstSpace`, `TypingConsecutiveSpace`) is tracked exactly like VS Code's `EditOperationType`. `set_selections` and `mark_saved` close the open group but keep the previous edit kind, as VS Code's `cursor.ts` does (it resets the kind only on external content changes). A delete with nothing to remove still closes the group when the rules say so, and updates the kind.

### Threading
- `Document` methods run on the caller's thread (the UI thread later). The perf budget keeps each operation under 1 ms even at 100 MB.
- Load and save run on a short-lived `std::thread` per operation. A thread pool or `nuce-bus` integration is deferred; the callback API won't change when they arrive.

### Testing
- Unit tests per module, one per spec scenario, tagged `// spec: text-buffer/<slug>`.
- VS Code parity: port the relevant cases from VS Code's own tests (`strings.test.ts` for `getLeftDeleteOffset`; `textModel.test.ts` for EOL detection; `cursor.test.ts` undo-grouping cases) as table-driven tests.
- Property test (no new dependency, a seeded xorshift loop): random edit/undo/redo sequences against a `String` model. The buffer text must always equal the model, and undoing everything must restore the original text and version state.
- Performance: `crates/nuce-text/tests/large_file.rs` with `#[ignore]` tests, run by the perf gate in release mode. It generates the reference files in a temp dir and installs a counting `#[global_allocator]` (test binary only) for the memory budgets. Results are printed as `name=value` lines that `scripts/perf/gate.sh` turns into summary rows.

## Risks / Trade-offs

- **Ropey 1.x vs 2.0-beta.** 2.0 indexes by bytes natively, but it is beta. We use 1.6 and wrap it in `TextBuffer`, so a later switch touches one module.
- **Runner variance.** The 1000 ms load budget has about 3× headroom over local estimates (≈ 200–300 ms). If CI proves noisier, the change author revises the budget through a spec change, not by loosening the test.
- **Lossy decode.** Saving a lossily decoded file writes U+FFFD and loses the original bytes, as VS Code does. The `lossy` flag exists so the workbench can warn before saving (`add-workbench-shell`).
- **Whole-file read.** Loading reads the entire file into memory before building the rope. Streaming chunks into a `RopeBuilder` would lower peak memory; it is kept as an option if the 2.5× peak budget is tight.
