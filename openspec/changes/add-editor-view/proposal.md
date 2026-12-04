# Proposal

## Why

Nuce can draw shapes and text and holds documents correctly, but it can't yet show a file and let anyone move around in it. The editor view is the surface users spend nearly all their time in. Its feel comes from many small VS Code rules: gutter widths, line-height rounding, how cursors remember their column on Up/Down, where Home goes, how word wrap chooses break points, how far one wheel notch scrolls. They need to be written down and tested before syntax highlighting, settings and the workbench are built on top.

This is M1 step 3, part 1 (`docs/plan-m1.md`). The rest of step 3 (bracket matching, auto-closing and auto-indent, toggle comment, find/replace, word-based navigation) is split out into the follow-up change `add-editor-editing`.

## What Changes

- New crate `crates/nuce-editor` with the editor view widget over `nuce-text`'s `Document`:
  - **Layout:** VS Code's gutter layout (glyph margin, line numbers, line decorations) and its line-height and font-size defaults.
  - **Rendering:** viewport-only text with tabs at `editor.tabSize`, and `editor.stopRenderingLineAfter`.
  - **Gutter:** line numbers, with `editor.lineNumbers` modes `on`, `off`, `relative` and `interval`.
  - **Cursors and selections:** multiple cursors and selections, blinking cursor, and the current-line highlight.
  - **Indent guides:** VS Code's indent guides, with the active guide highlighted.
  - **Word wrap:** VS Code's `editor.wordWrap` modes, using its break-character rules.
  - **Scrolling:** mouse wheel scrolling with VS Code's sensitivities, `scrollBeyondLastLine`, and vertical and horizontal scrollbars.
  - **Cursor movement:** VS Code's core cursor commands (`cursorLeft/Right/Up/Down/Home/End/Top/Bottom/PageUp/PageDown`, their `…Select` variants, `editor.action.selectAll`, `editor.action.insertCursorAbove/Below`, `removeSecondaryCursors`, `cancelSelection`, `scrollLineUp/Down`, `editor.action.toggleWordWrap`). Up/Down remember the visible column.
  - **Mouse:** click, drag, Shift+click, Alt+click and line-number clicks.
  - **Editing:** the editing commands already defined in `text-buffer` (`type`, `deleteLeft`, `deleteRight`, `undo`, `redo`, clipboard copy/cut/paste), routed through the view.
  - **Go to Line** (`workbench.action.gotoLine`): VS Code's `line[,:#]col` parsing with live preview, shown in an interim in-editor input box.
- **Platform:** input events (keyboard, text, mouse, wheel, focus) are forwarded to the app. The mouse cursor icon can be set, and the system clipboard can be read and written off the UI thread. `nuce <file>` opens that file in a full-window editor, with the window title `<file name> - Nuce`.
- **Interim key bindings:** a fixed table of VS Code's default key bindings for the commands above, until `add-commands-keybindings` replaces it with the real resolver.
- **Performance:** new budgets for editor frame preparation on the 100 MB reference file, word wrap on large files, idle redraws with a blinking cursor, and startup with a large file argument.

## Capabilities

### New Capabilities
- `editor-view`: the editor widget's layout, rendering, cursors, selections, wrapping, scrolling, cursor commands, mouse handling, Go to Line, and interim key bindings.

### Modified Capabilities
- `platform`: input event delivery, mouse cursor icon, system clipboard, and opening a file from the command line (window title for a file).
- `performance`: editor frame preparation, large-file word wrap, idle blink redraws, and startup with a file argument.

## Non-goals

- **Moved to `add-editor-editing`:** bracket matching, auto-closing pairs, auto-indent, `tab`/`outdent`, toggle comment, find/replace, word-based navigation (`cursorWordLeft/Right`, double-click word selection, `editor.action.addSelectionToNextFindMatch`), column (box) selection, and indentation detection (`editor.detectIndentation`).
- **Syntax colors:** `add-syntax-highlighting`. All text uses `editor.foreground`.
- **Settings files and live reload:** `add-configuration`. Options come from an `EditorOptions` struct with VS Code's defaults.
- **Themes:** colors are a fixed Dark Modern table until themes arrive.
- **Save, Save As, Revert, dirty markers in the title, tabs, status bar (Ln/Col):** `add-workbench-shell`. Edits in this change can't be saved yet.
- **The real Quick Input widget** for Go to Line (`add-workbench-shell`), and Go to Line's `::offset` mode.
- **Not implemented, but their VS Code default space is reserved in the layout so later changes don't shift text:** folding (16 px) and glyph-margin decorations.
- **Not implemented, and no space reserved:**
  - minimap (VS Code's default is on), so this is a known layout difference until a minimap change;
  - sticky scroll;
  - the overview ruler;
  - code lens;
  - inlay hints;
  - `editor.renderWhitespace`;
  - `editor.renderFinalNewline`;
  - rounded selection corners;
  - smooth scrolling;
  - scrollbar fade animation and scroll shadow;
  - drag-to-scroll outside the viewport;
  - cursor styles other than `line`;
  - blink styles other than `blink`.
- **Wrapping single lines longer than 1 MB:** such lines stay unwrapped in this change. Incremental per-line wrapping is a follow-up.
- **IME composition and accessibility trees:** `add-accessibility-ime`.
- **Opening several files, and showing a folder's contents.** A directory argument keeps today's placeholder scene.

## Impact

- **New crate:** `crates/nuce-editor`, depending on `nuce-text`, `nuce-render` and `nuce-platform` (for input types).
- **`nuce-platform`:** new `input` and `clipboard` modules, and new `App` callbacks. This is not breaking, because they have default no-op implementations.
- **`apps/nuce`:** opens a file argument in the editor, and routes keys through the interim binding table.
- **New dependency:** `arboard` (system clipboard), justified in design.md.
- **CI:** the perf gate runs the editor benchmarks and the file-argument startup check.
