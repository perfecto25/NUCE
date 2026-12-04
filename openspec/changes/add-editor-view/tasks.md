# Tasks

## 1. Platform: input, cursor icon, wakeups, clipboard, title (`nuce-platform`)

- [x] 1.1 Add the `input` module: `InputEvent`, `Key`/`NamedKey`, `Modifiers`, `MouseButton`, `WheelDelta`. Add a pure `translate(&WindowEvent, scale_factor, &ModifiersState) -> Option<InputEvent>` that converts physical to logical pixels and normalizes the wheel sign. Verify with unit tests on synthetic winit events.
- [x] 1.2 Extend the `App` trait with default methods `on_input`, `cursor_icon` and `next_wakeup`. Wire them into the event loop: input events trigger `on_input` and a redraw when it returns true; the cursor icon is applied only on change; `ControlFlow::WaitUntil` is set from `next_wakeup`, and a redraw is requested when it fires. Verify that the existing `apps/nuce/tests/window.rs` tests still pass, including the idle-frames test.
- [x] 1.3 Add the `clipboard` module: a lazily started thread owning `arboard::Clipboard` (`default-features = false`, `wayland-data-control`), with a write request, and a read request with a callback and a 1 s timeout. Add `arboard` to `[workspace.dependencies]`. Verify with tests: write-then-read round trip (skipped with a message when no display/clipboard is available), and a non-blocking start under 1 ms.
- [x] 1.4 Extend `title_for` for existing files (`<file name> - Nuce`).
- [x] 1.5 Add tests for every scenario of platform `input-event-delivery`, `mouse-cursor-icon`, `system-clipboard` and `window-title-reflects-opened-folder`, each tagged `// spec: platform/<requirement-slug>`. Verify with `cargo test -p nuce-platform`.

## 2. Editor core model (`nuce-editor`, no painting)

- [x] 2.1 Create `crates/nuce-editor` (workspace version and lints; depends on `nuce-text`, `nuce-render`, `nuce-platform`). Implement `options` (VS Code defaults, per-platform font size, effective line height), `metrics` (measured through `Fonts::shape_info`), and `layout` (`computeLayout` port, minimap disabled). Verify with unit tests.
- [x] 2.2 Implement `columns` (visible column ↔ byte column with tabs and full-width characters) and `view_model`, with the identity mapping when wrapping is off: view line count, model ↔ view conversion, visible range for a scroll position. Verify with unit tests.
- [x] 2.3 Implement `cursor`: per-cursor leftover visible columns kept parallel to `Document` selections, and every cursor command in the spec. Port these with attribution: `MoveOperations.moveLeft/moveRight/vertical/moveToBeginningOfLine/moveToEndOfLine`, `CursorMoveCommands._moveToLineStart/_moveToLineEnd`, `pageSize`, and `insertCursorAbove/Below`. Verify with unit tests, including ported VS Code `cursor.test.ts` movement cases as a table.
- [x] 2.4 Implement `scroll`: scroll height and width, clamping, wheel handling with the sensitivities and the Shift axis swap, minimal reveal, reveal-centered-if-outside, `scrollLineUp/Down`, and scrollbar geometry (slider length ≥ 20, drag mapping, track press centering). Verify with unit tests.
- [x] 2.5 Implement `goto_line::parse_position` (port of `parsePosition`, line/column part only). Verify with unit tests.
- [x] 2.6 Add tests for every scenario of `editor-options-and-font-metrics`, `editor-layout`, `cursor-movement-commands`, `scrolling`, `revealing-the-primary-cursor`, and the parsing scenarios of `go-to-line`, each tagged `// spec: editor-view/<requirement-slug>`. Verify with `cargo test -p nuce-editor`.

## 3. Word wrap (`nuce-editor`)

- [x] 3.1 Port `createLineBreaks` from `monospaceLineBreaksComputer.ts` (VS Code's default break-before/after sets, full-width rule, grapheme-safe hard breaks, `computeWrappedTextIndentLength` for `same`), plus the ASCII fast path. Verify with unit tests, including cases ported from VS Code `monospaceLineBreaksComputer.test.ts`.
- [x] 3.2 Implement `WrapMap` (Fenwick tree of per-line view-line counts, sparse break offsets), splice on edits, and the view model with wrapping. Cursor up/down/home/end must work on view lines. Verify with unit tests, and with a randomized test against a naive `Vec` model (3 seeds).
- [x] 3.3 Implement the large-document path: synchronous wrapping of the visible range ± 100 lines, the chunked worker on a rope snapshot with version tagging, applying results with edit rebasing, and the scroll-anchor adjustment. Also: the modes `off`/`on`/`wordWrapColumn`/`bounded`, `editor.action.toggleWordWrap`, and re-wrapping on resize. Verify with unit tests: a document of more than 20,000 lines produces results identical to synchronous wrapping, and edits during the worker run are not lost.
- [x] 3.4 Add tests for every scenario of `word-wrap`, and the wrapped-line scenarios of `line-numbers` and `cursor-movement-commands`, each tagged `// spec: editor-view/<requirement-slug>`. Verify with `cargo test -p nuce-editor`.

## 4. Painting (`nuce-editor`)

- [x] 4.1 Implement `colors` (the Dark Modern table in design.md) and `paint`: viewport-only lines, tab expansion, `stopRenderingLineAfter`, the shaped-line cache, and the line-number modes. Draw order: background, current-line border, selections (with the end-of-line extension and the inactive color), indent guides (`guides` module port, with the active guide), text, cursors (2 px bar, `cursorWidth` rule), scrollbar sliders (visibility and color states), Go to Line box and range highlight.
- [x] 4.2 Implement blink state: a 500 ms phase, restarted on any selection or text change, hidden and with no wakeups when unfocused, and `next_wakeup()`. Verify with unit tests using an injected clock.
- [x] 4.3 Add scene tests (draw-command inspection) and offscreen pixel tests (lavapipe) for every scenario of `viewport-only-text-rendering`, `line-numbers`, `cursor-rendering-and-blinking`, `selection-rendering`, `current-line-highlight`, `indent-guides` and `scrollbars`, each tagged `// spec: editor-view/<requirement-slug>`. Add one committed golden image of a default editor showing a sample file, with a multi-line selection and indent guides. Verify with `cargo test -p nuce-editor`.

## 5. Input, editing commands and Go to Line interaction (`nuce-editor`)

- [x] 5.1 Implement `Editor::handle_event`: pointer press, drag, Shift+press, Alt+press, line-number press, hit testing via the shaped lines, pointer icon (I-beam over the text area), wheel, scrollbar hover, drag and track press, and focus.
- [x] 5.2 Implement `Editor::execute` for the editing command IDs (`type`, `deleteLeft`, `deleteRight`, `undo`, `redo`, copy/cut/paste), with the reveal after each. Implement the clipboard requests in `Response`, and the in-process metadata rule (metadata is used only when the system text equals the last written text).
- [x] 5.3 Implement the Go to Line interaction: open, typed text and Backspace, live preview reveal and highlight, Enter places the cursor, Escape restores the scroll and selections.
- [x] 5.4 Add tests for every scenario of `mouse-interaction`, `editing-commands` and the interactive scenarios of `go-to-line`, each tagged `// spec: editor-view/<requirement-slug>`. Verify with `cargo test -p nuce-editor`.

## 6. App wiring (`apps/nuce`)

- [x] 6.1 Start loading a file argument in `NuceApp::new`. Hand the result to the UI thread through a slot plus the waker. Create the `Editor` filling the window, and paint an empty editor until loading completes. On a load error, print an error naming the path to stderr and keep the placeholder scene. A directory or no argument keeps the placeholder scene.
- [x] 6.2 Add `keys.rs` with the interim binding table (Linux, Windows, macOS) and the Escape rule. Route `on_input` to the key table, then to the editor. Perform clipboard requests through `nuce_platform::clipboard`. Forward `cursor_icon` and `next_wakeup`. Support `NUCE_TEST_ASSUME_FOCUS=1`.
- [x] 6.3 Add tests for every scenario of `interim-default-key-bindings` (table-driven) and platform `opening-a-file-from-the-command-line` (in `apps/nuce/tests/window.rs`, using `NUCE_TEST_REPORT` output and/or an offscreen hook), each tagged `// spec: <capability>/<requirement-slug>`. Verify with `cargo test -p nuce`.

## 7. Performance

- [x] 7.1 Write `crates/nuce-editor/tests/editor_perf.rs` (`#[ignore]`, release). It covers scroll jumps with wrap off and on, typing plus frame, and the wrap toggle on the 100 MB LF reference file. It prints `name=value` lines and fails on budget violations. Include the local numbers in the report.
- [x] 7.2 Extend `scripts/perf/gate.sh`:
  - run the editor benchmark;
  - run `--measure-startup` with the 100 MB file (median `app_ms` < 60);
  - run the focused-idle CPU sample with a small file and `NUCE_TEST_ASSUME_FOCUS=1` (< 250 ms CPU over 5 s);
  - count frames with `NUCE_TEST_REPORT` for the blink-only and unfocused scenarios.

  Add every value to the summary table. Extend `scripts/perf/test_gate.sh` with stubbed passing and failing cases.
- [x] 7.3 Add tests for every scenario of performance `editor-frame-preparation-budget`, `word-wrap-on-large-files`, `editor-idle-redraws` and `startup-with-a-large-file-argument`, each tagged `// spec: performance/<requirement-slug>` (`# spec:` in shell). Verify with `scripts/perf/test_gate.sh` and the release benchmark.

## 8. Integration

- [x] 8.1 Run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `openspec validate add-editor-view --strict` and `scripts/perf/gate.sh`. All must pass. Update the crate map in CLAUDE.md only if it no longer matches (it already lists `nuce-editor`).
