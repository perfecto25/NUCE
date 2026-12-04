# Design

## Context

This change is part 1 of M1 step 3. It turns `nuce-text`'s `Document` into something you can see, scroll and move around in. The behavior it mirrors was read from VS Code's sources (`main` branch, December 2026), and the spec cites each source where it applies:
- `editorOptions.ts` (`EditorLayoutInfoComputer.computeLayout` and the option defaults);
- `fontInfo.ts` (`GOLDEN_LINE_HEIGHT_RATIO`);
- `monospaceLineBreaksComputer.ts`;
- `cursorMoveOperations.ts` and `cursorMoveCommands.ts`;
- `cursorCommon.ts` (`pageSize`);
- `scrollableElement.ts` (`SCROLL_WHEEL_SENSITIVITY`);
- `viewLayout.ts` (`_getContentHeight`);
- `viewCursors.ts` (blink) and `viewCursor.ts`;
- `currentLineHighlight.ts`;
- `lineNumbers.ts`;
- `gotoLineQuickAccess.ts`;
- the color registries.

Copies of those files, for implementers to port from, are in the orchestrator's scratchpad, and the paths are given in each task brief. VS Code is MIT-licensed; ported logic carries an attribution comment.

There is no widget framework (`nuce-ui`) yet. The editor is the only surface, so it is a self-contained struct that the app drives directly. When the workbench arrives, it will host the editor as a widget, and the editor's public API (input in, scene out) is shaped so that this is a wrapper rather than a rewrite.

## Goals / Non-Goals

**Goals**
- Pixel-level parity with VS Code for gutter widths, line height, cursor, selection and current-line geometry under default options.
- Behavioral parity for cursor movement, wrap points, wheel scrolling and Go to Line.
- Frame cost independent of document size: only visible lines are touched.
- The UI thread never blocks on a whole-document pass.

**Non-goals:** see the proposal.

## Decisions

### Crate layout: `crates/nuce-editor`
Dependencies: `nuce-text`, `nuce-render`, `nuce-platform` (only for the `input` types).

| Module | Responsibility |
|---|---|
| `options` | `EditorOptions` (VS Code defaults, per-platform font size), effective line height. |
| `metrics` | `FontMetrics { line_height, typical_halfwidth, max_digit_width, space_width }` measured once per font/size/scale through `Fonts::shape_info`. |
| `layout` | `LayoutInfo` computation (pure function of options, metrics, size and line count): the `computeLayout` port. |
| `columns` | Visible-column math: char ↔ visible column with tabs and full-width characters (ports of `CursorColumns.visibleColumnFromColumn` / `columnFromVisibleColumn`). |
| `wrap` | Break computation for one line (the `MonospaceLineBreaksComputer` port), the `WrapMap` (model line ↔ view line), and the background wrap worker. |
| `view_model` | View lines, model ↔ view position conversion, visible-range queries. Identity when wrapping is off. |
| `cursor` | Per-cursor state `{ selection, leftover_visible_columns }`, kept parallel to the `Document`'s selections. Cursor commands are ports of `MoveOperations` / `CursorMoveCommands`. |
| `scroll` | Scroll state, scroll height and width, wheel handling, reveal logic, and scrollbar geometry and dragging. |
| `guides` | Indent-guide computation for the visible range: the `getLinesIndentGuides` and `getActiveIndentGuide` port. It scans outward from the viewport for context, bounded at 1,000 lines each way. |
| `goto_line` | Input state, `parse_position` port, preview and restore. |
| `paint` | Builds a `nuce_render::Scene` from the above, in this order: background, current-line border, selections, indent guides, text, cursors, scrollbars, Go to Line box. |
| `colors` | `EditorColors` with the Dark Modern values below. A theme change later replaces the constructor. |
| `editor` | `Editor`: owns the `Document`, cursors, view model and scroll. Has these methods (as implemented):
<br>• `handle_event(&InputEvent, &mut Fonts, now) -> Response`
<br>• `execute(command_id, &mut Fonts, now) -> Response`
<br>• `execute_type(text, &mut Fonts, now) -> Response`
<br>• `paste_text(Option<String>, &mut Fonts, now) -> Response` (delivers a clipboard read)
<br>• `paint(&mut Fonts, now) -> PaintResult { scene, needs_redraw }`
<br>• `set_size`, `set_focus`, `tick(now)`, `next_wakeup() -> Option<Instant>` (for blinking)
<br>• `is_goto_open()` |

`Response` says:
- whether the event or command was handled (`handled`; false for unknown command IDs, and for keys while Go to Line is closed, so the app falls back to its key table);
- whether a redraw is needed;
- which pointer icon to show;
- which clipboard request to make (a write of text, or a read). The editor never touches the system clipboard or the window itself; the app performs those requests. This keeps `nuce-editor` testable headless, and the requests map one-to-one onto future `nuce-bus` messages.

### Positions and widths
- Model positions are `nuce_text::Position` (byte columns). Cursor logic works in grapheme and char steps on the line's `&str`.
- x coordinates come from shaping each visible line: `Fonts::shape_info` gives per-glyph x and byte cluster, and column → x is a binary search over the clusters. Tabs are replaced by the right number of spaces before shaping, with a byte-offset map back to the original columns. This handles proportional fallback glyphs (CJK, emoji) without assuming monospace.
- Shaped visible lines are cached by (model line, text hash, segment). The cache is cleared when it exceeds 512 entries. Off-screen lines are never shaped.
- Hit testing (mouse → position) uses the same shaped data, picking the nearest cluster boundary.

### Word wrap and the background worker
- **Breaking one line** is a direct port of `createLineBreaks` (the classifier for break-before/after characters, full-width detection, and `computeWrappedTextIndentLength`). It has a fast path: a line whose byte length ≤ the wrapping column, ASCII-only and without tabs, cannot wrap, so the byte length check is enough.
- **`WrapMap`:** a per-model-line `u16` count of view lines, held in a Fenwick tree (prefix sums) so model → view and view → model conversion is O(log n). A sparse `HashMap<line, Vec<break offsets>>` holds only lines that actually wrap.
- **Small documents** (≤ 20,000 lines): all lines are wrapped synchronously when wrap turns on or the column changes.
- **Large documents:**
  1. The UI thread wraps the visible range plus 100 lines either side synchronously, and starts a worker on an O(1) rope snapshot (`Document::snapshot`) tagged with the document version.
  2. The worker posts results in chunks of 65,536 lines, and wakes the UI through the waker.
  3. The UI applies a chunk if the version is unchanged. Otherwise it re-wraps the lines changed since the snapshot synchronously (edits record their touched line ranges) and applies the rest of the chunk shifted by the line delta.
  4. Lines not yet computed count as one view line.
  5. When counts change above the viewport, `scroll_top` is adjusted by the delta, so the first visible model line stays fixed. This is the "no jump" rule in the performance spec.
- **Edits:** edited lines are re-wrapped synchronously, and the Fenwick tree is spliced for inserted or removed lines. A rebuild is O(n) only for multi-line pastes larger than 10% of the document, and it then goes through the worker path.

### Scrolling
- `scroll_top` and `scroll_left` are `f64` logical pixels. Scroll height and width follow the spec. `max_line_width` grows monotonically from the lines painted so far, and resets on wrap toggle or font change.
- Wheel: line delta × 50 × sensitivity (× `fastScrollSensitivity` with Alt); pixel delta × sensitivity. Shift swaps the axes except on macOS.
- Reveal: vertical reveal is minimal (VS Code `revealPosition`, `ScrollType.Immediate` with `cursorSurroundingLines` = 0). Horizontal reveal keeps the cursor x within `[scroll_left, scroll_left + contentWidth − 14]`. Go to Line always centers the line (VS Code `revealRangeInCenter`).

### Blinking without wasting frames
`Editor::next_wakeup()` returns the next blink toggle when focused, and `None` when unfocused. The app schedules a timer for it with winit's `ControlFlow::WaitUntil`, through a new optional `App::next_wakeup` hook in `nuce-platform`. That gives two redraws per second, and none when unfocused. Painting a frame re-uses shaped lines from the cache, so a blink frame is only a scene rebuild plus GPU submit. For the CI idle-CPU check, the env var `NUCE_TEST_ASSUME_FOCUS=1` makes the app treat the window as focused even when the WM never grants focus (Xvfb without a WM).

### Platform additions (`nuce-platform`)
- **`input` module:** `InputEvent` (`Key`, `PointerMoved`, `PointerLeft`, `Button`, `Wheel`, `Focus`), `Key` (`Named(NamedKey)` / `Character(SmolStr-like String)`), and `Modifiers` bitflags (a plain `u8` newtype; no `bitflags` dependency). `translate(&winit::WindowEvent, scale) -> Option<InputEvent>` is a pure function, so it is unit-testable.
- **`App` trait:** gets new default methods `on_input(&mut self, ev: &InputEvent) -> bool` (true means redraw), `cursor_icon(&self) -> CursorIcon`, and `next_wakeup(&self) -> Option<Instant>`. The platform caches the last icon it applied.
- **`clipboard` module:** one lazily spawned thread owning an `arboard::Clipboard`. It takes requests over an `mpsc` channel (`Write(String)`, `Read(callback)`), and delivers reads through a callback plus a waker. A read that takes over 1 s is reported as no text, and its late answer is dropped. The thread starts on the first clipboard use, so it costs nothing at startup.
- **Window title:** `title_for` learns the file case.

### App wiring (`apps/nuce`)
- **File argument:** `io::load` starts in `NuceApp::new`, before the event loop, in parallel with GPU init. The completion callback stores the document in a `Mutex<Option<…>>` slot and wakes the loop. The first frame paints an empty editor (background only), so `app_ms` is unaffected.
- **`keys.rs`:** the interim binding table from the spec. It is a pure function `(Key, Modifiers, platform) -> Option<&'static str>` with table-driven tests. It is deleted by `add-commands-keybindings`.
- **Event routing:** a directory or no argument keeps the placeholder scene and ignores input, exactly as today.

### Colors (Dark Modern, resolved through `dark_modern.json` → `dark_plus.json` → `dark_vs.json` → color registry defaults)
| Key | Value |
|---|---|
| `editor.background` | `#1F1F1F` |
| `editor.foreground` | `#CCCCCC` |
| `editorLineNumber.foreground` | `#6E7681` |
| `editorLineNumber.activeForeground` | `#CCCCCC` |
| `editorCursor.foreground` | `#AEAFAD` |
| `editor.selectionBackground` | `#264F78` |
| `editor.inactiveSelectionBackground` | `#3A3D41` |
| `editor.lineHighlightBorder` | `#282828` |
| `editorIndentGuide.background1` | `#404040` |
| `editorIndentGuide.activeBackground1` | `#707070` |
| `editor.rangeHighlightBackground` | `#FFFFFF0B` |
| `scrollbarSlider.background` | `#79797966` |
| `scrollbarSlider.hoverBackground` | `#646464B3` |
| `scrollbarSlider.activeBackground` | `#BFBFBF66` |

### Threads
| Work | Thread |
|---|---|
| Input handling, cursor commands, layout, shaping visible lines, scene building, small-document wrap | UI |
| File load | `nuce-text` I/O worker (existing) |
| Large-document wrap | wrap worker (one per editor, restarted on option or size change) |
| Clipboard reads and writes | clipboard thread |

### Dependencies (justified)
| Crate | Why | Cost |
|---|---|---|
| `arboard` 3.x, `default-features = false`, features `["wayland-data-control"]` | System clipboard on X11, Wayland (data-control protocol, with fallback to XWayland's X11 clipboard on compositors without it, such as GNOME), macOS and Windows. Default features are off to avoid the `image` dependency. Alternatives: `smithay-clipboard` + `x11-clipboard` is two crates with more glue; `copypasta` is less maintained. | MIT/Apache-2.0. Its X11 backend uses `x11rb`, which is already in the workspace; the Wayland backend adds `wayland-client` / `wl-clipboard-rs` (≈ 150 KB). No startup cost, because the clipboard thread starts lazily. |

No other new dependencies. Fenwick tree, Modifiers and the break classifier are small hand-written modules.

### Testing approach
- **Unit tests** (pure, no GPU): layout, line height, columns, wrap breaks, the wrap map, cursor commands, scroll math, guides, Go to Line parsing, key table, input translation, and the title.
- **Scene tests** (fonts, no GPU): `paint` output inspected as draw commands (which lines were drawn, rectangle geometry for cursors, selections, borders and guides).
- **Offscreen pixel tests** (lavapipe in CI): cursor, selection and current-line pixel scenarios, plus one golden image of a default editor showing a sample file.
- **Benchmarks:** an `#[ignore]` release test `crates/nuce-editor/tests/editor_perf.rs` for frame preparation, typing and wrap on the 100 MB file. It reuses the large-file generator from `nuce-text` (moved to a shared `dev-dependency`-only test-support module, or duplicated if small).
- **Perf gate:** runs the editor benchmark, `--measure-startup <100 MB file>`, and the focused-idle CPU sample.

## Risks / Trade-offs

- **The minimap is not reserved** in the layout, so text starts and wraps at different columns than VS Code with default settings. This is accepted and documented in the non-goals; the minimap change will restore parity.
- **Shaping cost on very wide viewports** of dense CJK text could approach the 4 ms median. Mitigation: the shaped-line cache, and `stopRenderingLineAfter`.
- **Wayland clipboard on GNOME** depends on XWayland being present. Pure-Wayland GNOME without XWayland gets no clipboard. This is documented, and revisited with the workbench.
- **The interim key table** duplicates what `add-commands-keybindings` will load from VS Code's data. It is kept deliberately tiny and isolated in `apps/nuce/src/keys.rs`, so deleting it is trivial.
