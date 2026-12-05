# editor-view Specification

## Purpose
Defines Nuce's editor view: how a document is laid out, painted and navigated on screen. It covers the gutter and line numbers, viewport-only text rendering, cursors and selections, indent guides, word wrap, scrolling and scrollbars, cursor movement and editing commands, mouse interaction, Go to Line, and the interim key bindings. These rules mirror VS Code's editor widget (its layout computation, `CursorColumns`, `MoveOperations`, line-break computer and scrollbar behaviour), so moving around a file looks and feels identical, and later features (syntax colors, settings, the workbench) build on fixed, tested behaviour.

## Requirements

### Requirement: Editor options and font metrics
The editor SHALL take its options from an `EditorOptions` value whose defaults are VS Code's:

| Option | VS Code setting | Default |
|---|---|---|
| font family | `editor.fontFamily` | the rendering capability's platform monospace default |
| font size | `editor.fontSize` | 12 on macOS, 14 elsewhere |
| line height | `editor.lineHeight` | 0 |
| tab size | `editor.tabSize` | 4 |
| line numbers | `editor.lineNumbers` | `on` |
| line numbers min chars | `editor.lineNumbersMinChars` | 5 |
| glyph margin | `editor.glyphMargin` | true |
| folding | `editor.folding` | true |
| line decorations width | `editor.lineDecorationsWidth` | 10 |
| word wrap | `editor.wordWrap` | `off` |
| word wrap column | `editor.wordWrapColumn` | 80 |
| wrapping indent | `editor.wrappingIndent` | `same` |
| scroll beyond last line | `editor.scrollBeyondLastLine` | true |
| scroll beyond last column | `editor.scrollBeyondLastColumn` | 4 |
| wheel sensitivity | `editor.mouseWheelScrollSensitivity` | 1 |
| fast scroll sensitivity | `editor.fastScrollSensitivity` | 5 |
| stop rendering line after | `editor.stopRenderingLineAfter` | 10000 |
| render line highlight | `editor.renderLineHighlight` | `line` |
| indent guides | `editor.guides.indentation` | true |
| active indent guide | `editor.guides.highlightActiveIndentation` | true |
| cursor width | `editor.cursorWidth` | 0 |

The effective line height SHALL be computed like VS Code's `BareFontInfo._create`:
- When the line height is 0, it is the font size × 1.5 on macOS, or × 1.35 elsewhere (`GOLDEN_LINE_HEIGHT_RATIO`).
- A value below 8 (`MINIMUM_LINE_HEIGHT`) is a multiplier of the font size.
- The result is rounded to an integer and is at least 8.

The editor SHALL measure two widths from the editor font at the font size: `typicalHalfwidthCharacterWidth`, the advance of `x`; and `maxDigitWidth`, the largest advance of `0`–`9`.

#### Scenario: Default line height
- **WHEN** an editor is created with default options on Linux or Windows, and again on macOS
- **THEN** the effective line height is 19 (round(14 × 1.35)) and 18 (round(12 × 1.5)) respectively

#### Scenario: Line height multiplier and explicit value
- **WHEN** the font size is 14, and the line height option is 1.5, and then 22
- **THEN** the effective line height is 21 and 22 respectively

### Requirement: Editor layout
The editor SHALL compute its horizontal layout like VS Code's `EditorLayoutInfoComputer.computeLayout`, with the minimap disabled. All values are logical pixels, from left to right:
- `glyphMarginWidth` is the line height when `glyphMargin` is on, otherwise 0. `glyphMarginLeft` is 0.
- `lineNumbersLeft` = `glyphMarginWidth`.
- `lineNumbersWidth` = round(max(digit count of the line count, `lineNumbersMinChars`) × `maxDigitWidth`) when line numbers are not `off`, otherwise 0.
- `decorationsWidth` = `lineDecorationsWidth`, plus 16 when `folding` is on. `decorationsLeft` = `lineNumbersLeft` + `lineNumbersWidth`.
- `contentLeft` = `decorationsLeft` + `decorationsWidth`. `contentWidth` = editor width − `contentLeft`.
- `viewportColumn` = max(1, floor((`contentWidth` − 14 − 2) / `typicalHalfwidthCharacterWidth`)), where 14 is the vertical scrollbar width.

The layout SHALL be recomputed when the editor is resized, or when the line count's digit count changes.

#### Scenario: Default gutter
- **WHEN** an editor with default options (font size 14, line height 19) shows a 120-line document
- **THEN** `glyphMarginWidth` is 19, `lineNumbersLeft` is 19, `lineNumbersWidth` is round(5 × `maxDigitWidth`), `decorationsWidth` is 26, and `contentLeft` is 19 + `lineNumbersWidth` + 26

#### Scenario: Gutter grows with the line count
- **WHEN** a document grows from 99,999 lines to 100,000 lines
- **THEN** `lineNumbersWidth` changes from round(5 × `maxDigitWidth`) to round(6 × `maxDigitWidth`), and `contentLeft` grows by the same amount

#### Scenario: Gutter parts can be turned off
- **WHEN** `glyphMargin` and `folding` are false, and line numbers are `off`
- **THEN** `contentLeft` is 10

### Requirement: Viewport-only text rendering
The editor SHALL build draw commands only for the view lines that intersect the viewport. It SHALL draw each such line's text in the editor font, at `contentLeft` − `scrollLeft`, with each line `lineHeight` tall and the text vertically centered in it. Each line SHALL be drawn as one styled run whose ranges follow the line's tokens. Each token's range SHALL use the foreground color and font style that the active color theme resolves for it (see `syntax-highlighting`), whether the tokens are accurate or heuristic. Text on a line that has no tokens, or in a document without a tokenizer, SHALL be drawn in `editor.foreground`. Tab characters SHALL advance to the next multiple of `tabSize` visible columns, measured in the width of a space. Characters past `stopRenderingLineAfter` in a line SHALL NOT be shaped or drawn (VS Code `editor.stopRenderingLineAfter`); a value of −1 means no limit.

#### Scenario: Only visible lines are drawn
- **WHEN** a 1,000,000-line document is shown in an editor 800 logical pixels tall with line height 19, scrolled so line 500,000 is the first visible line
- **THEN** the frame contains text draws only for lines 500,000 through 500,042 (43 lines), and no other line is shaped

#### Scenario: Tabs expand to tab stops
- **WHEN** line 0 is `"a\tb"` with tab size 4
- **THEN** `b` is drawn starting at visible column 4, that is `contentLeft` + 4 × the width of a space

#### Scenario: Long lines stop rendering
- **WHEN** a line has 50,000 characters and `stopRenderingLineAfter` is 10000
- **THEN** only its first 10,000 characters are shaped and drawn

#### Scenario: Tokens are drawn in theme colors
- **WHEN** the Rust line `fn main() {}` is shown, fully tokenized, with the default theme
- **THEN** the styled run's ranges for `fn`, `main` and `()` carry the colors that `Dark 2026` resolves for their tokens, and these equal the colors in VS Code's colorize results for the same scopes

#### Scenario: Untokenized lines use the editor foreground
- **WHEN** a TypeScript document is shown before its worker has posted any tokens, and a `plaintext` document is shown
- **THEN** every visible line is drawn with a single range in `editor.foreground`

#### Scenario: Tab expansion keeps token ranges aligned
- **WHEN** the line `\tlet a = 1;` is tokenized and drawn with tab size 4
- **THEN** the `let` range starts at visible column 4 and is drawn in the keyword color

### Requirement: Line numbers
The editor SHALL draw line numbers right-aligned in the line-number area, in `editorLineNumber.foreground`. The line of the primary cursor uses `editorLineNumber.activeForeground`. Continuation segments of wrapped lines get no number. The modes mirror VS Code's `editor.lineNumbers` (`LineNumbersOverlay._getLineRenderLineNumber`):
- `on`: the 1-based line number.
- `off`: no numbers.
- `relative`: the distance to the primary cursor's line, except that line itself shows its 1-based number.
- `interval`: the number only on the primary cursor's line, on every line whose 1-based number is a multiple of 10, and on the last line.

#### Scenario: Relative line numbers
- **WHEN** line numbers are `relative` and the primary cursor is on line index 4 (line 5)
- **THEN** line indexes 2, 4 and 7 show `2`, `5` and `3`

#### Scenario: Interval line numbers
- **WHEN** line numbers are `interval` in a 25-line document with the primary cursor on line 3
- **THEN** exactly lines 3, 10, 20 and 25 show a number

#### Scenario: Wrapped continuation has no number
- **WHEN** model line 0 wraps into three view lines
- **THEN** only the first of those view lines shows `1`

#### Scenario: Active line number color
- **WHEN** the primary cursor is on line 3, and a secondary cursor is on line 6
- **THEN** line 3's number is drawn in `editorLineNumber.activeForeground`, and line 6's in `editorLineNumber.foreground`

### Requirement: Cursor rendering and blinking
The editor SHALL draw every cursor (the active end of each selection) as a vertical bar in `editorCursor.foreground`, the full line height tall. Its width is `cursorWidth` when that is greater than 0, capped at `typicalHalfwidthCharacterWidth`; otherwise 2 logical pixels (VS Code `ViewCursor`, `editor.cursorStyle` = `line`). The bar starts at the cursor's x position. When the bar is at least 2 pixels wide and that position is at least 1 pixel right of the line's text start, the bar instead starts 1 logical pixel further left, so it straddles the character boundary (VS Code `ViewCursor` `paddingLeft`).

While the editor has focus, cursors SHALL blink (VS Code `editor.cursorBlinking` = `blink`): they alternate between visible and hidden every 500 ms (`ViewCursors.BLINK_INTERVAL`). Any change to the selections or the text SHALL make them visible and restart the 500 ms phase. While the editor does not have focus, cursors SHALL NOT be drawn, and no blink frames SHALL be requested (VS Code hides the cursor in an unfocused editor).

#### Scenario: Cursor bar pixels
- **WHEN** an empty, focused document is rendered offscreen at scale factor 1.0 in its visible blink phase
- **THEN** the 2-pixel-wide, line-height-tall column at x = `contentLeft` on the first line is `editorCursor.foreground`

#### Scenario: Blink timing
- **WHEN** a focused editor is idle for 2 seconds after a cursor move
- **THEN** the cursor is visible from 0–500 ms, hidden from 500–1000 ms, visible from 1000–1500 ms and hidden from 1500–2000 ms; no more than 4 redraws are requested in those 2 seconds

#### Scenario: Typing restarts the blink
- **WHEN** the cursor is in its hidden phase and a character is typed
- **THEN** the next frame shows the cursor, and it stays visible for 500 ms

#### Scenario: Unfocused editor has no cursor
- **WHEN** the window loses focus
- **THEN** the next frame draws no cursor, and no further redraws are requested while nothing else changes

### Requirement: Selection rendering
The editor SHALL fill the area of every non-empty selection with `editor.selectionBackground`, behind the text. When the editor does not have focus, it SHALL use `editor.inactiveSelectionBackground` instead. On each line where a selection continues past the line's end, the fill SHALL also cover the space just after the line's last character, at least one device pixel wide, so selected line breaks are visible.

#### Scenario: Single-line selection pixels
- **WHEN** `"hello"` has the selection `(0,1)–(0,4)` and is rendered offscreen, focused, at scale factor 1.0
- **THEN** in the top pixel row of line 0 (which no glyph covers), the pixels from the left edge of `e` to the right edge of the second `l`, except those covered by the cursor bar at the active end, are `editor.selectionBackground`; and the pixels over `h` are `editor.background`

#### Scenario: Multi-line selection covers the line break
- **WHEN** `"ab\ncd"` has the selection `(0,1)–(1,1)`
- **THEN** the fill on line 0 runs from `b` past the end of the line, and the fill on line 1 covers only `c`

#### Scenario: Inactive selection color
- **WHEN** the window loses focus while a selection exists
- **THEN** the selection is filled with `editor.inactiveSelectionBackground`

### Requirement: Current line highlight
With `renderLineHighlight` = `line` and every selection empty, the editor SHALL highlight the content area of each line that holds a cursor, following the theming rules of VS Code's `CurrentLineHighlightOverlay`. When any selection is non-empty, no current-line highlight is drawn (`_shouldRenderInContent`). The highlight has two parts:
- **Background:** the content area SHALL be filled with `editor.lineHighlightBackground` while the editor is focused and the theme resolves that key. Otherwise it SHALL be filled with `editor.inactiveLineHighlightBackground` (which defaults to `editor.lineHighlightBackground`) when that resolves; this mirrors VS Code's CSS precedence, so a theme that defines only the inactive color shows it while focused too. With word wrap, every visible view line of the cursor's model line SHALL be filled (VS Code `prepareRender`, first pass).
- **Border:** when `editor.lineHighlightBackground` is unresolved or fully transparent, or the theme itself defines `editor.lineHighlightBorder`, a border in `editor.lineHighlightBorder` SHALL be drawn around the line's content area (the `current-line-exact` rule). It is 2 logical pixels wide, or 1 for high-contrast theme types, and it is drawn only around the view line that holds the cursor, not around wrapped continuation rows (`current-line-exact`).

#### Scenario: Background highlight in Dark 2026
- **WHEN** the cursor is at `(2,0)` with an empty selection in a focused editor with the default theme, and the frame is rendered
- **THEN** line 2's content area is filled with `#242526` and no border is drawn

#### Scenario: Highlight around the cursor line
- **WHEN** the cursor is at `(2,0)` with an empty selection, the theme is `Dark Modern`, and the frame is rendered
- **THEN** the top two and bottom two pixel rows of line 2's content area are `editor.lineHighlightBorder` (`#282828`, the registry default)

#### Scenario: Wrapped cursor line is filled on every row
- **WHEN** word wrap is at column 10, line 0 is `aaaa bbbb cccc dddd` (two view lines), the cursor is at `(0,0)` with an empty selection, and the theme is the default
- **THEN** both view lines of line 0 are filled with `#242526`; with the `Dark Modern` theme, only the first view line gets the border

#### Scenario: Non-empty selection hides the highlight
- **WHEN** a selection `(2,0)–(2,1)` exists
- **THEN** no line has a current-line highlight

### Requirement: Indent guides
With `guides.indentation` on, the editor SHALL draw 1-logical-pixel vertical indent guides in `editorIndentGuide.background1`, one for each indentation level *k* = 1, 2, … of a line, at the visible column (*k* − 1) × `tabSize`. A line's indentation level is its leading-whitespace visible width divided by `tabSize`, rounded up. Blank or whitespace-only lines get the guides of the surrounding block, as computed by VS Code's `GuidesTextModelPart.getLinesIndentGuides`. With `guides.highlightActiveIndentation` on, the guides of the block containing the primary cursor (VS Code `getActiveIndentGuide`) SHALL use `editorIndentGuide.activeBackground1` instead.

#### Scenario: Nested guides
- **WHEN** the text is `"a\n    b\n        c\n    d"` with tab size 4
- **THEN** line 1 has one guide at visible column 0, line 2 has guides at visible columns 0 and 4, and line 3 has one guide at visible column 0

#### Scenario: Blank line inside a block
- **WHEN** the text is `"a\n    b\n\n    c"`
- **THEN** line 2 (blank) has one guide at visible column 0

#### Scenario: Active guide
- **WHEN** the text is `"a\n    b\n    c\nd"` and the cursor is on line 2
- **THEN** the guides on lines 1 and 2 are drawn in `editorIndentGuide.activeBackground1`

### Requirement: Word wrap
The editor SHALL wrap long lines into several view lines according to `editor.wordWrap`. The wrapping column is measured in visible columns, as defined under Cursor movement commands. Those widths take precedence over the character widths inside VS Code's line breaker, which counts control characters and astral non-emoji characters as 2, so wrapping, cursor columns and painting agree. A line longer than 1,048,576 bytes is not wrapped in this change: it stays one view line, drawn up to `stopRenderingLineAfter` (a known limitation).
- `off`: no wrapping.
- `on`: wrap at `viewportColumn`.
- `wordWrapColumn`: wrap at `wordWrapColumn`.
- `bounded`: wrap at min(`viewportColumn`, `wordWrapColumn`).

Break points SHALL follow VS Code's `MonospaceLineBreaksComputerFactory` (wrapping strategy `simple`):
- Prefer breaking after a character in `editor.wordWrapBreakAfterCharacters`, or before a character in `editor.wordWrapBreakBeforeCharacters`, using VS Code's default sets.
- Otherwise break between characters at the column, never inside a grapheme cluster or surrogate pair.

Continuation lines SHALL be indented by the first line's leading-whitespace visible width (`wrappingIndent` = `same`). When that width + 2 exceeds the wrapping column, the wrapping indent is 0 (VS Code `computeWrappedTextIndentLength`). With wrapping on, there is no horizontal scrolling.

#### Scenario: Wrap at a space
- **WHEN** `wordWrap` is `wordWrapColumn` with column 10, and line 0 is `"aaaa bbbb cccc"`
- **THEN** line 0 becomes the view lines `"aaaa bbbb "` and `"cccc"`

#### Scenario: Hard break without break opportunities
- **WHEN** `wordWrap` is `wordWrapColumn` with column 4, and line 0 is `"abcdefghij"`
- **THEN** the view lines are `"abcd"`, `"efgh"` and `"ij"`

#### Scenario: Wrapping indent is the same as the line
- **WHEN** `wordWrap` is `wordWrapColumn` with column 12, and line 0 is `"    aaaa bbbb cccc"`
- **THEN** every continuation view line of line 0 starts drawing at visible column 4

#### Scenario: Wrap follows the viewport
- **WHEN** `wordWrap` is `on` and the editor is resized so `viewportColumn` changes from 100 to 60
- **THEN** lines are re-wrapped at column 60 before the next frame is presented

#### Scenario: Toggle word wrap
- **WHEN** `editor.action.toggleWordWrap` runs with `wordWrap` = `off`, and then runs again
- **THEN** wrapping becomes `on`, and then `off` again

### Requirement: Scrolling
The editor SHALL keep a vertical and a horizontal scroll position in logical pixels, mirroring VS Code's `ViewLayout` and `ScrollableElement`:
- **Scroll height:** view line count × line height, plus max(0, viewport height − line height) when `scrollBeyondLastLine` is on. When it is off, the horizontal scrollbar height (12) is added instead while the horizontal scrollbar is shown (VS Code `ViewLayout._getContentHeight`).
- **Scroll width:** with wrapping off, the widest line drawn so far, plus `scrollBeyondLastColumn` × `typicalHalfwidthCharacterWidth`, plus the vertical scrollbar width (14) (VS Code `ViewLayout._computeContentWidth`).
- Both positions are clamped to [0, size − viewport].

Mouse wheel input SHALL scroll as VS Code does:
- A line-based delta of *d* notches scrolls by 50 × *d* × `mouseWheelScrollSensitivity` logical pixels (`SCROLL_WHEEL_SENSITIVITY` = 50).
- A pixel-based delta (touchpads) scrolls by the reported logical pixels × `mouseWheelScrollSensitivity`.
- With Alt held, the delta is also multiplied by `fastScrollSensitivity`.
- With Shift held, a vertical delta scrolls horizontally, except on macOS, where the OS already swaps the axes.

Scrolling SHALL NOT move cursors. `scrollLineUp` and `scrollLineDown` SHALL scroll by one line height.

#### Scenario: One wheel notch
- **WHEN** a 1,000-line document at scroll top 0 receives one line-based wheel notch downward
- **THEN** the scroll top is 50

#### Scenario: Fast scroll with Alt
- **WHEN** the same notch arrives with Alt held
- **THEN** the scroll top is 250

#### Scenario: Scroll beyond last line
- **WHEN** a 100-line document with line height 19 is shown in an editor 400 pixels tall, and is scrolled to the end
- **THEN** the scroll top is 100 × 19 + (400 − 19) − 400 = 1881, so the last line is at the top of the viewport

#### Scenario: Scroll beyond last line off
- **WHEN** the same document is scrolled to the end with `scrollBeyondLastLine` off
- **THEN** the scroll top is 100 × 19 − 400 = 1500

#### Scenario: Short document does not scroll
- **WHEN** a 5-line document receives wheel notches with `scrollBeyondLastLine` off
- **THEN** the scroll top stays 0

### Requirement: Scrollbars
When the content overflows the viewport, the editor SHALL show a vertical scrollbar 14 logical pixels wide at its right edge and, with wrapping off, a horizontal scrollbar 12 logical pixels tall at its bottom edge. These match VS Code's `scrollbar.verticalScrollbarSize` and `scrollbar.horizontalScrollbarSize` defaults. Each scrollbar's slider:
- has a length proportional to viewport / scroll size, and at least 20 logical pixels;
- is drawn while the mouse pointer is over the editor, or while the slider is being dragged;
- uses `scrollbarSlider.background`, `scrollbarSlider.hoverBackground` while the pointer is over the slider, and `scrollbarSlider.activeBackground` while it is dragged.

Dragging a slider scrolls proportionally to the slider's travel (track length − slider length): moving the slider across its whole travel scrolls across the whole range (scroll size − viewport), as VS Code's `ScrollbarState` maps it. Pressing the track outside the slider scrolls so the slider is centered on the pressed point, as VS Code does with `editor.scrollbar.scrollByPage` = false.

#### Scenario: Slider drag
- **WHEN** the vertical slider, starting at the top, is dragged down by half of its travel (track length − slider length)
- **THEN** the scroll top is half of (scroll height − viewport height), ±1 pixel

#### Scenario: Track click centers the slider
- **WHEN** the vertical track is pressed at 75% of its height, below the slider
- **THEN** the slider's center moves to that point, within 1 pixel, unless clamped at the end

#### Scenario: No overflow, no scrollbar
- **WHEN** a 3-line document with `scrollBeyondLastLine` off fits in the viewport
- **THEN** no vertical slider is drawn

### Requirement: Revealing the primary cursor
After a command that moves cursors or edits text, the editor SHALL scroll (except `editor.action.insertCursorAbove`/`Below`, which reveal the cursor they added; see Cursor movement commands) the minimum amount needed to make the primary cursor's whole line and its x position visible. If the line is above the viewport, it becomes the top line; if below, the bottom line. Mouse-driven cursor placement SHALL NOT cause vertical scrolling beyond what is needed to show the clicked line.

#### Scenario: Moving down past the bottom
- **WHEN** a 40-line viewport shows lines 0–39 fully, the cursor is on line 39, and `cursorDown` runs
- **THEN** line 40 becomes the last fully visible line, and the scroll top is 41 × line height − viewport height

#### Scenario: Cursor already visible
- **WHEN** the cursor moves within the visible lines
- **THEN** the scroll position does not change

### Requirement: Cursor movement commands
The editor SHALL implement these VS Code commands on every cursor at once, merging cursors afterwards per the text-buffer selection rules. Each `…Select` variant moves only the active end and keeps the anchor. The non-select variants collapse the selection.
- **`cursorLeft`, `cursorRight`:** move one grapheme cluster, across line breaks. With a non-empty selection and no Shift, they collapse it to its start or end instead of moving (VS Code `MoveOperations.moveLeft/moveRight`).
- **`cursorUp`, `cursorDown`:** move one view line (wrapped lines count separately). They keep the visible column across lines of different lengths, using VS Code's leftover-visible-columns rule (`MoveOperations.vertical`). On the first line, `cursorUp` moves to column 0; on the last line, `cursorDown` moves to the line end.
- **`cursorHome`:** moves to the first non-whitespace character of the line. If already there, it moves to column 0 instead (VS Code `MoveOperations.moveToBeginningOfLine`). On a wrapped continuation segment it first moves to that segment's start, as VS Code's `CursorMoveCommands._moveToLineStart` does.
- **`cursorEnd`:** moves to the line end. On a wrapped segment that isn't the last, it moves to the segment end first (`_moveToLineEnd`). A model position at a wrap point SHALL be shown at the end of the earlier segment when it was reached by moving to that segment's end or by a vertical move onto it. Otherwise it is shown at the start of the later segment (VS Code keeps a separate `viewState` for this).
- **`cursorTop`, `cursorBottom`:** move to the start or end of the document.
- **`cursorPageUp`, `cursorPageDown`:** move by `pageSize` view lines, where `pageSize` = max(1, floor(viewport height / line height) − 2) (VS Code `CursorConfiguration.pageSize`).
- **Select variants:** `cursorLeftSelect`, `cursorRightSelect`, `cursorUpSelect`, `cursorDownSelect`, `cursorHomeSelect`, `cursorEndSelect`, `cursorTopSelect`, `cursorBottomSelect`, `cursorPageUpSelect`, `cursorPageDownSelect`.
- **`editor.action.selectAll`:** selects the whole document as one selection.
- **`editor.action.insertCursorAbove`, `editor.action.insertCursorBelow`:** for every cursor, keep it and add a copy of its selection translated one view line up or down. Anchor and active end each keep their visible column with the leftover-visible-columns rule (VS Code `CursorMoveCommands.addCursorUp/addCursorDown`, `MoveOperations.translateUp/translateDown`). The original primary stays primary. Afterwards, the editor reveals the topmost cursor (Above) or the bottommost cursor (Below) instead of the primary.
- **`removeSecondaryCursors`:** keeps only the primary selection. **`cancelSelection`:** keeps only the primary selection, collapsed to its active end (VS Code `coreCommands` `CancelSelection`).

A *visible column* is computed like VS Code's `CursorColumns`. The line is walked by grapheme cluster. A tab advances to the next multiple of `tabSize`. A cluster whose first code point satisfies VS Code's `strings.isFullWidthCharacter` or `strings.isEmojiImprecise` counts 2. Every other cluster counts 1. Converting a visible column back to a position SHALL always yield a grapheme-cluster boundary.

Explicit cursor moves end the current undo group, per the text-buffer undo-grouping rules.

#### Scenario: Sticky visible column
- **WHEN** the lines are `"abcdef"`, `"ab"` and `"abcdef"`, the cursor is at `(0,5)`, and `cursorDown` runs twice
- **THEN** the cursor is at `(1,2)` and then at `(2,5)`

#### Scenario: Visible column across tabs
- **WHEN** the lines are `"\tx"` and `"abcdefgh"` with tab size 4, the cursor is at `(0,1)` (visible column 4), and `cursorDown` runs
- **THEN** the cursor is at `(1,4)`

#### Scenario: Home toggles
- **WHEN** line 0 is `"    abc"`, the cursor is at `(0,6)`, and `cursorHome` runs twice
- **THEN** the cursor is at `(0,4)` and then at `(0,0)`

#### Scenario: Left collapses a selection
- **WHEN** the selection is `(0,1)–(0,4)` with its active end at `(0,4)`, and `cursorLeft` runs
- **THEN** there is an empty cursor at `(0,1)`

#### Scenario: Shift extends
- **WHEN** the cursor is at `(0,1)` in `"hello"`, and `cursorRightSelect` runs twice
- **THEN** the selection has anchor `(0,1)` and active end `(0,3)`

#### Scenario: Right moves over a grapheme cluster
- **WHEN** line 0 is `"e\u{301}x"`, the cursor is at `(0,0)`, and `cursorRight` runs
- **THEN** the cursor is at `(0,3)`

#### Scenario: Up on the first line
- **WHEN** the cursor is at `(0,3)`, and `cursorUp` runs
- **THEN** the cursor is at `(0,0)`

#### Scenario: Page down
- **WHEN** the viewport is 400 pixels tall with line height 19, the cursor is on line 0, and `cursorPageDown` runs
- **THEN** the cursor is on line 19 (floor(400 / 19) − 2)

#### Scenario: Insert cursor below
- **WHEN** the lines are `"abc"`, `"a"` and `"abc"`, the cursor is at `(0,2)`, and `editor.action.insertCursorBelow` runs twice
- **THEN** there are cursors at `(0,2)`, `(1,1)` and `(2,2)`, and the cursor at `(0,2)` is still primary

#### Scenario: Insert cursor below every cursor
- **WHEN** there are cursors on lines 0 and 5 of a 10-line document, and `editor.action.insertCursorBelow` runs
- **THEN** there are cursors on lines 0, 1, 5 and 6

#### Scenario: Visible column across a combining mark
- **WHEN** the lines are `"e\u{301}x"` and `"abc"`, the cursor is at `(1,1)`, and `cursorUp` runs
- **THEN** the cursor is at `(0,3)` (after the whole `é` cluster), never inside the cluster

#### Scenario: Cancel selection drops secondary cursors
- **WHEN** there are two cursors and the primary has the selection `(0,0)–(0,2)`, and `cancelSelection` runs
- **THEN** there is exactly one empty cursor, at the primary's former active end

#### Scenario: End on a wrapped line
- **WHEN** line 0 is `"aaaa bbbb cccc dddd eeee"` wrapped at column 10, the cursor is at `(0,0)`, and `cursorEnd` runs twice
- **THEN** after the first run the cursor is at `(0,10)`, drawn at the end of view line 0; after the second it is at `(0,24)`, the model line end

#### Scenario: Down moves within a wrapped line
- **WHEN** line 0 wraps into two view lines and the cursor is on the first one, and `cursorDown` runs
- **THEN** the cursor is on the second view line of model line 0

### Requirement: Mouse interaction
The editor SHALL handle the primary mouse button like VS Code with `editor.multiCursorModifier` = `alt`:
- A press in the text area places a single empty cursor at the nearest character boundary to the pointer. A press past a line's end goes to that line's end; a press below the last line goes to the end of the document.
- Dragging with the button held extends the selection from the press position to the pointer's position.
- Shift+press extends the primary selection to the pressed position, keeping its anchor, and removes the other cursors.
- Alt+press adds a new cursor at the pressed position and makes it primary.
- A press on a line number selects that whole line, including its line break.

The pointer icon SHALL be the text (I-beam) icon over the text area, and the default arrow elsewhere.

#### Scenario: Click places the cursor
- **WHEN** the primary button is pressed over the right half of the third character of line 1
- **THEN** there is one empty cursor at the boundary after that character

#### Scenario: Drag selects
- **WHEN** the button is pressed at `(0,1)`, the pointer moves to `(2,3)`, and the button is released
- **THEN** the selection has anchor `(0,1)` and active end `(2,3)`

#### Scenario: Alt-click adds a cursor
- **WHEN** a cursor is at `(0,0)`, and Alt+press happens at `(3,2)`
- **THEN** there are two cursors, and the one at `(3,2)` is primary

#### Scenario: Line number click selects the line
- **WHEN** the line number of line 1 in `"a\nbc\nd"` is pressed
- **THEN** the selection is `(1,0)–(2,0)`

### Requirement: Editing commands
The editor SHALL execute the text-buffer editing operations under their VS Code command IDs, and reveal the primary cursor afterwards:
- `type` (typed text; Enter types `"\n"`);
- `deleteLeft` and `deleteRight`;
- `undo` and `redo`;
- `editor.action.clipboardCopyAction`, `editor.action.clipboardCutAction` and `editor.action.clipboardPasteAction`.

Copy and cut SHALL write the clipboard text to the system clipboard, and keep the multi-cursor text and from-empty-selection flag alongside it in the process. A paste SHALL use that kept metadata only when the system clipboard text still equals the text the editor last wrote; otherwise it pastes the plain system text, as VS Code's `InMemoryClipboardMetadataManager` does. Clipboard reads SHALL NOT block the UI thread: a paste is applied when the clipboard text arrives.

#### Scenario: Whole-line copy and paste round trip
- **WHEN** the cursor is on line 0 of `"ab\ncd"` with an empty selection, copy runs, the cursor moves to `(1,1)`, and paste runs
- **THEN** the text is `"ab\nab\ncd"`

#### Scenario: Foreign clipboard text drops the metadata
- **WHEN** the editor copies with an empty selection, another application then puts `"zz"` on the system clipboard, and paste runs at `(0,1)` in `"xy"`
- **THEN** the text is `"xzzy"`

#### Scenario: Typing reveals the cursor
- **WHEN** the cursor is below the viewport and a character is typed
- **THEN** the view scrolls so the cursor's line is visible

### Requirement: Go to Line
`workbench.action.gotoLine` SHALL open a line input over the editor. Typed text, Backspace, Enter and Escape SHALL go to that input while it is open. The input SHALL be parsed like VS Code's `AbstractGotoLineQuickAccessProvider.parsePosition`:
- The text is split on `,`, `:` or `#` into a line and an optional column, both 1-based.
- A negative line counts from the end (−1 is the last line). The line is clamped to [1, line count].
- The column is a visible column (tabs expanded with `tabSize`). A negative column counts from the line end. The column is clamped to [1, line's maximum visible column + 1], and then converted to a character position.
- Text whose line part is not an integer selects nothing.

While the input parses to a position, the editor SHALL preview it. The line is always revealed centered vertically, even if it is already visible (VS Code calls `revealRangeInCenter`). The line is highlighted with `editor.rangeHighlightBackground`. Enter SHALL place a single empty cursor at the position, close the input and keep the view. Escape SHALL close the input and restore the scroll position and selections from before it opened.

#### Scenario: Line and column
- **WHEN** the input is `"3:5"` in a document whose line index 2 is `"abcdefgh"`, and Enter is pressed
- **THEN** there is one cursor at `(2,4)`

#### Scenario: Other separators and negatives
- **WHEN** the inputs `"3,2"`, `"3#2"` and `"-1"` are each accepted in a 10-line document
- **THEN** the cursor lands at `(2,1)`, `(2,1)` and `(9,0)` respectively

#### Scenario: Column counts visible columns
- **WHEN** line index 0 is `"\tab"` with tab size 4, and `"1:6"` is accepted
- **THEN** the cursor is at `(0,2)` (after `a`, visible column 5)

#### Scenario: Out-of-range values clamp
- **WHEN** `"999:999"` is accepted in a 10-line document whose last line is `"xyz"`
- **THEN** the cursor is at `(9,3)`

#### Scenario: Preview and cancel
- **WHEN** the view shows lines 0–40 of a 5,000-line document, the input is `"2500"`, and then Escape is pressed
- **THEN** while previewing, line 2499 is shown near the vertical center of the viewport; after Escape, the view shows lines 0–40 again, and the selections are unchanged

### Requirement: Interim default key bindings
Until the keybindings capability exists, the application SHALL map keys to the commands above using VS Code's default key bindings for each platform. Here, Ctrl means Cmd on macOS where noted. These bindings SHALL apply only while the editor has focus.

Bindings on letter and digit keys SHALL match like VS Code's default `keyboard.dispatch` = `code`. A binding matches when the key's produced character is the bound character, compared case-insensitively. It also matches when the produced character is not an ASCII letter or digit and the key's physical position is the bound key's position on a US layout (for example `KeyZ`). So the binding works on non-Latin layouts, and on macOS when Option changes the produced character.

An unbound key that produces printable (non-control) text SHALL type that text, unless one of these holds:
- Ctrl is held without Alt;
- Cmd is held (macOS), with or without Alt;
- on Linux or Windows, Alt is held without Ctrl.

So AltGr on Windows, which arrives as Ctrl+Alt, and Option on macOS type their characters, as in VS Code.

| Command | Linux | Windows | macOS |
|---|---|---|---|
| `cursorLeft` / `cursorRight` / `cursorUp` / `cursorDown` | arrows | arrows | arrows |
| `…Select` variants of the above | Shift+arrows | Shift+arrows | Shift+arrows |
| `cursorHome` / `cursorEnd` | Home / End | Home / End | Home / End, Cmd+Left / Cmd+Right |
| `cursorTop` / `cursorBottom` | Ctrl+Home / Ctrl+End | Ctrl+Home / Ctrl+End | Cmd+Up / Cmd+Down |
| `cursorPageUp` / `cursorPageDown` | PageUp / PageDown | PageUp / PageDown | PageUp / PageDown |
| `…Select` variants of Home/End/Top/Bottom/Page | add Shift | add Shift | add Shift |
| `scrollLineUp` / `scrollLineDown` | Ctrl+Up / Ctrl+Down | Ctrl+Up / Ctrl+Down | Ctrl+PageUp / Ctrl+PageDown |
| `editor.action.selectAll` | Ctrl+A | Ctrl+A | Cmd+A |
| `editor.action.insertCursorAbove` / `Below` | Shift+Alt+Up / Down | Ctrl+Alt+Up / Down | Alt+Cmd+Up / Down |
| `removeSecondaryCursors`, then `cancelSelection` | Escape | Escape | Escape |
| `deleteLeft` / `deleteRight` | Backspace, Shift+Backspace / Delete | same | Backspace, Shift+Backspace / Delete |
| `undo` | Ctrl+Z | Ctrl+Z | Cmd+Z |
| `redo` | Ctrl+Y, Ctrl+Shift+Z | Ctrl+Y | Cmd+Shift+Z |
| `editor.action.clipboardCopyAction` | Ctrl+C, Ctrl+Insert | Ctrl+C, Ctrl+Insert | Cmd+C |
| `editor.action.clipboardCutAction` | Ctrl+X, Shift+Delete | Ctrl+X, Shift+Delete | Cmd+X |
| `editor.action.clipboardPasteAction` | Ctrl+V, Shift+Insert | Ctrl+V, Shift+Insert | Cmd+V |
| `editor.action.toggleWordWrap` | Alt+Z | Alt+Z | Alt+Z |
| `workbench.action.gotoLine` | Ctrl+G | Ctrl+G | Ctrl+G |

Escape runs `removeSecondaryCursors` when there are several cursors; otherwise it runs `cancelSelection`.

#### Scenario: Platform-specific redo
- **WHEN** Ctrl+Shift+Z is pressed on Linux, and Cmd+Shift+Z on macOS
- **THEN** `redo` runs in both cases

#### Scenario: Ctrl+letter does not type
- **WHEN** Ctrl+Q (unbound) is pressed on Linux
- **THEN** no text is typed, and the document is unchanged

#### Scenario: Binding by key position
- **WHEN** on macOS, Option+Z is pressed and the key produces `"Ω"` at physical position `KeyZ`; and on Linux with a Russian layout, Ctrl+Z is pressed and produces `"я"` at `KeyZ`
- **THEN** `editor.action.toggleWordWrap` runs in the first case, and `undo` runs in the second

#### Scenario: AltGr and Option characters type
- **WHEN** on Windows, Ctrl+Alt (AltGr) with a key producing `"@"` is pressed; and on macOS, Option with an unbound key producing `"å"` is pressed
- **THEN** `"@"` and `"å"` are typed

#### Scenario: Escape steps down
- **WHEN** there are two cursors, one with a selection, and Escape is pressed twice
- **THEN** after the first press only the primary selection remains; after the second it is an empty cursor

### Requirement: Editor colors from the color theme
Every color the editor paints with SHALL be read from the active color theme by its VS Code color key: `editor.background`, `editor.foreground`, `editorLineNumber.foreground`, `editorLineNumber.activeForeground`, `editorCursor.foreground`, `editor.selectionBackground`, `editor.inactiveSelectionBackground`, `editor.lineHighlightBorder`, `editor.lineHighlightBackground`, `editor.inactiveLineHighlightBackground`, `editorIndentGuide.background1`, `editorIndentGuide.activeBackground1`, `editor.rangeHighlightBackground`, `scrollbarSlider.background`, `scrollbarSlider.hoverBackground`, `scrollbarSlider.activeBackground`, and the interim Go to Line box's `quickInput.background`, `widget.border`, `input.background`, `input.border`, `input.foreground`. A key missing from the theme SHALL take VS Code's color-registry default for the theme's type. The default theme SHALL be `Dark 2026`.

#### Scenario: Default theme colors
- **WHEN** an editor is created with default options
- **THEN** its background is `#121314` and its text foreground is `#BBBEBF` (Dark 2026)

#### Scenario: Another theme
- **WHEN** an editor is created with the `Dark Modern` theme
- **THEN** its background is `#1F1F1F`, its foreground is `#CCCCCC`, and its line-number foreground is `#6E7681`

#### Scenario: Golden editor with highlighting
- **WHEN** the golden editor scene shows the vendored Rust colorize fixture, fully tokenized, with default options and the default theme, and is rendered offscreen
- **THEN** it matches its committed golden image within tolerance, and the existing editor goldens, regenerated for Dark 2026, match theirs
