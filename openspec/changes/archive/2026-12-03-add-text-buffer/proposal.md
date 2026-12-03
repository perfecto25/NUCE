# Proposal

## Why

The editor view, syntax highlighting, the workbench (dirty markers, save, status bar) and the future extension host all work on the document model. It needs to be right, and fast on large files, before anything draws text the user can edit. VS Code's editing feel comes mostly from small buffer-level rules: how undo groups keystrokes, how multi-cursor edits merge, how copy works with an empty selection, how line endings are detected and normalized. Nuce has to reproduce those rules exactly, so they are written down as a contract first.

## What Changes

- New crate `crates/nuce-text`: a rope-backed text buffer (ropey) with line/column addressing and conversion to and from VS Code's extension-API positions (0-based line, UTF-16 character).
- Loading and saving files:
  - Encodings: UTF-8, UTF-8 with BOM, and UTF-16 LE/BE with BOM. Invalid UTF-8 is decoded lossily and flagged.
  - Line endings: detected with VS Code's rule and normalized to one EOL on load.
  - Saving writes back the same encoding, BOM and EOL.
  - Load and save run on a background thread, so a 100 MB file never blocks the caller.
- Multi-selection editing: typing, newline, Delete Left/Right (VS Code's emoji and grapheme rules), and VS Code's merging of overlapping cursors. Each multi-cursor edit is one atomic change.
- Undo/redo with VS Code's grouping rules, restoring selections. Includes version ids and dirty tracking (undoing back to the saved state clears the dirty flag) and Change End of Line Sequence as an undoable edit.
- Copy, cut and paste computed by VS Code's rules: whole-line copy from an empty selection, paste-on-new-line, multi-cursor spread. Only the text side; the system clipboard comes later.
- Large-file performance budgets added to the `performance` capability and enforced in the CI perf gate.

## Capabilities

### New Capabilities
- `text-buffer`: document text storage, positions, file decoding/encoding, line endings, multi-selection edits, undo/redo, versioning/dirty state and clipboard text semantics.

### Modified Capabilities
- `performance`: adds large-file load, edit-latency and memory budgets for the text buffer, enforced by the perf gate.

## Non-goals

- **System clipboard access** (arboard, X11/Wayland selection ownership). It lands with `add-editor-view`, which wires the copy/cut/paste commands. This change only computes clipboard text and applies pastes.
- **Cursor movement and selection commands** (arrows, word movement, Ctrl+D, column selection). These belong to `add-editor-view`. This change accepts selections from the caller.
- **Auto-indent, auto-closing pairs, tab/indentation handling and comment toggling.** These are language-configuration driven and come in `add-editor-view`.
- **Encodings other than UTF-8/UTF-16, encoding guessing (`files.autoGuessEncoding`), "Reopen with Encoding"** and binary-file detection. Later workbench work.
- **`files.insertFinalNewline`, `files.trimTrailingWhitespace` and other save participants.** These come with `add-configuration`/`add-workbench-shell`.
- **IME composition edits** (`add-accessibility-ime`).
- **No UI change.** The binary doesn't open or show files yet.

## Impact

- New crate `crates/nuce-text` (added to the workspace). It depends on nothing else in Nuce, and nothing depends on it yet.
- New dependencies (justified in design.md): `ropey` 1.6, `unicode-segmentation` (already in the lockfile through cosmic-text).
- CI: the `perf-gate` job also runs the text-buffer large-file benchmarks in release mode.
