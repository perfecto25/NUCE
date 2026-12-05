# text-buffer Specification

## Purpose
Defines Nuce's document model: how text is stored and addressed, how files are decoded, encoded and line-ended, how multi-selection edits, undo/redo, versioning and clipboard text behave. These rules mirror VS Code's `TextModel` and cursor operations, so editing feels identical and the future extension host can map positions and versions one-to-one.

## Requirements

### Requirement: Line and position addressing
The buffer SHALL expose its text as lines numbered from 0, where the line content excludes the line break. A buffer always has at least one line. Text ending with a line break has an empty last line, as in VS Code's `TextModel.getLineCount`. A position SHALL be `(line, column)` where `column` is a UTF-8 byte offset within the line content. The buffer SHALL clamp out-of-range positions like VS Code's `TextModel.validatePosition`:
- a line past the last line to the end of the last line;
- the column to the line length;
- a column inside a multi-byte character back to that character's start.

#### Scenario: Line count includes the empty last line
- **WHEN** a buffer is created from `"a\nb\n"`
- **THEN** the line count is 3, and line 2 is the empty string

#### Scenario: Empty buffer has one line
- **WHEN** a buffer is created from `""`
- **THEN** the line count is 1, and line 0 is the empty string

#### Scenario: Out-of-range positions are clamped
- **WHEN** positions `(9, 0)`, `(0, 9)` and `(0, 1)` are validated in the buffer `"éx\nyz"` (`é` is 2 bytes, so column 1 is inside it)
- **THEN** they clamp to `(1, 2)`, `(0, 3)` and `(0, 0)` respectively

### Requirement: VS Code position conversion
The buffer SHALL convert in both directions between its positions and VS Code extension-API positions (`vscode.Position`: 0-based line, character counted in UTF-16 code units). A UTF-16 character offset that falls inside a surrogate pair SHALL convert to the start of that character. A character past the line end SHALL clamp to the line end, and a line past the last line SHALL convert to the end of the last line (VS Code `ExtHostDocumentData` position validation).

#### Scenario: Non-BMP character conversion
- **WHEN** line 0 is `"a😀b"` and the position `(0, 5)` (after the emoji, byte offset 5) is converted to a VS Code position
- **THEN** the result is line 0, character 3; and converting line 0, character 3 back yields `(0, 5)`

#### Scenario: Character inside a surrogate pair
- **WHEN** VS Code position line 0, character 2 (between the two surrogates of `😀`) is converted for line `"a😀b"`
- **THEN** the result is `(0, 1)`

#### Scenario: Positions past the end are clamped
- **WHEN** VS Code positions line 0, character 99 and line 7, character 0 are converted in the buffer `"a😀b\nxy"`
- **THEN** the results are `(0, 6)` and `(1, 2)`

### Requirement: File decoding
Loading a file SHALL detect the encoding from its byte-order mark, as VS Code does with `files.encoding` = `utf8` and `files.autoGuessEncoding` = false:
- `EF BB BF` is UTF-8 with BOM (VS Code `utf8bom`);
- `FF FE` is UTF-16 LE;
- `FE FF` is UTF-16 BE;
- with no BOM, the file is UTF-8.

The BOM SHALL NOT be part of the buffer text. Invalid UTF-8 sequences and unpaired UTF-16 surrogates SHALL decode to U+FFFD, and the load result SHALL then report `lossy = true`.

#### Scenario: BOMs are detected and stripped
- **WHEN** files containing `"hi"` encoded as UTF-8 with BOM, UTF-16 LE with BOM and UTF-16 BE with BOM are loaded
- **THEN** each buffer's text is `"hi"`, and the reported encodings are `Utf8Bom`, `Utf16Le` and `Utf16Be` respectively

#### Scenario: Plain UTF-8
- **WHEN** a file containing the UTF-8 bytes of `"naïve"` without a BOM is loaded
- **THEN** the text is `"naïve"`, the encoding is `Utf8`, and `lossy` is false

#### Scenario: Invalid UTF-8 is decoded lossily
- **WHEN** a file containing bytes `61 FF 62` is loaded
- **THEN** the text is `"a\u{FFFD}b"` and `lossy` is true

### Requirement: Line ending detection and normalization
On load the buffer SHALL choose one EOL with VS Code's rule (`PieceTreeTextBufferBuilder._getEOL`). CR-terminated (`\r`) and CRLF-terminated (`\r\n`) line breaks are counted together against the total number of line breaks:
- if they are more than half of all line breaks, the EOL is CRLF;
- if the file has at least one line break otherwise, the EOL is LF;
- if the file has no line breaks, the EOL is the default given by the caller (VS Code's `files.eol`: `auto` means CRLF on Windows and LF elsewhere).

Every line break in the text (`\r\n`, lone `\r`, `\n`) SHALL then be normalized to the chosen EOL.

#### Scenario: Majority CRLF
- **WHEN** `"a\r\nb\r\nc\n"` is loaded
- **THEN** the EOL is CRLF, the line count is 4, and the text is `"a\r\nb\r\nc\r\n"`

#### Scenario: Tie goes to LF
- **WHEN** `"a\r\nb\nc"` is loaded
- **THEN** the EOL is LF and the text is `"a\nb\nc"`

#### Scenario: Lone CR is a line break
- **WHEN** `"a\rb"` is loaded
- **THEN** the EOL is CRLF, line 0 is `"a"` and line 1 is `"b"`

#### Scenario: No line breaks uses the default
- **WHEN** `"abc"` is loaded with default EOL CRLF, and again with default LF
- **THEN** the EOL is CRLF and LF respectively

### Requirement: Saving preserves encoding, BOM and EOL
Saving SHALL write the full buffer text using the buffer's encoding, with the BOM if the encoding has one, and with the buffer's EOL. The written bytes are exactly the encoding of the buffer text.

#### Scenario: Round trip is byte-identical
- **WHEN** files with uniform line endings (LF, CRLF) in each supported encoding (UTF-8, UTF-8 with BOM, UTF-16 LE, UTF-16 BE) are loaded and saved without edits
- **THEN** each saved file is byte-identical to the original

#### Scenario: Mixed line endings are normalized on save
- **WHEN** `"a\r\nb\r\nc\n"` is loaded and saved without edits
- **THEN** the saved bytes are `"a\r\nb\r\nc\r\n"`

### Requirement: Background file loading and saving
Loading and saving SHALL run on a background thread. The calling thread SHALL get control back without waiting for any file I/O, decoding or rope construction. The result (the buffer, or an I/O error naming the path) SHALL be delivered to a completion callback supplied by the caller.

#### Scenario: Loading a 100 MB file does not block the caller
- **WHEN** loading of a 100 MB file is started
- **THEN** the start call returns in under 5 ms, and the completion callback later receives a buffer with the expected line count

#### Scenario: Missing file reports an error
- **WHEN** loading of a nonexistent path is started
- **THEN** the completion callback receives a not-found error that names the path

### Requirement: Multiple selections
The buffer's editing state SHALL hold one or more selections. Each has an `anchor` and an `active` position, and one selection is primary. After every change of selections or text, selections SHALL be sorted by start position and merged like VS Code's `CursorCollection`:
- two selections merge when either is empty and the next one starts at or before the end of the previous one;
- two non-empty selections merge only when the next one starts strictly before the previous one ends.

A merged selection is primary if it contains the former primary.

#### Scenario: Collapsed cursors at the same position merge
- **WHEN** selections are set to empty cursors at `(0, 1)` and `(0, 1)`
- **THEN** there is exactly one selection

#### Scenario: Touching non-empty selections stay separate
- **WHEN** selections are set to `(0,0)–(0,2)` and `(0,2)–(0,4)`
- **THEN** there are two selections

#### Scenario: Overlapping selections merge
- **WHEN** selections are set to `(0,0)–(0,3)` and `(0,2)–(0,5)`
- **THEN** there is one selection `(0,0)–(0,5)`

### Requirement: Typing and line breaks at every selection
Typing text (VS Code command `type`) SHALL replace every selection with the text. Typing `"\n"` inserts the buffer's EOL. Each selection then becomes an empty cursor after its inserted text. All replacements of one operation SHALL be applied as a single atomic change: positions refer to the text before the operation.

#### Scenario: Three cursors type
- **WHEN** the buffer is `"ab\ncd\nef"` with cursors at `(0,1)`, `(1,1)` and `(2,1)`, and `"x"` is typed
- **THEN** the text is `"axb\ncxd\nexf"`, and the cursors are at `(0,2)`, `(1,2)` and `(2,2)`

#### Scenario: Selection is replaced
- **WHEN** the buffer is `"hello"` with selection `(0,1)–(0,4)`, and `"i"` is typed
- **THEN** the text is `"hio"`, with a cursor at `(0,2)`

#### Scenario: Newline uses the buffer EOL
- **WHEN** a CRLF buffer `"ab"` has a cursor at `(0,1)`, and `"\n"` is typed
- **THEN** the text is `"a\r\nb"`, with a cursor at `(1,0)`

### Requirement: Delete left and delete right
`deleteLeft` (Backspace) and `deleteRight` (Delete) SHALL remove each non-empty selection. For an empty cursor:
- `deleteLeft` removes one code point before it, except emoji: when the preceding code points form an emoji, it removes the emoji base together with its trailing modifiers, variation selectors and keycap, per VS Code `strings.getLeftDeleteOffset`. At a line start it joins the line with the previous one; at `(0,0)` it does nothing.
- `deleteRight` removes the next grapheme cluster. At a line end it joins the next line; at the end of the buffer it does nothing.

When the delete ranges of two cursors overlap (both inside one emoji or grapheme cluster), only the earlier cursor's delete applies and the losing cursor is removed, as VS Code's `cursor.ts` (`_getLoserCursorMap`) does. Resulting cursors SHALL merge per the selection rules.

#### Scenario: Backspace removes an emoji with its modifier
- **WHEN** line 0 is `"a👍🏽"` (thumbs up plus skin-tone modifier) with a cursor at its end, and `deleteLeft` runs
- **THEN** the text is `"a"`

#### Scenario: Delete removes a whole grapheme cluster
- **WHEN** line 0 is `"e\u{301}x"` with a cursor at `(0,0)`, and `deleteRight` runs
- **THEN** the text is `"x"`

#### Scenario: Backspace at line start joins lines
- **WHEN** the buffer is `"ab\ncd"` with a cursor at `(1,0)`, and `deleteLeft` runs
- **THEN** the text is `"abcd"`, with a cursor at `(0,2)`

#### Scenario: Cursors that meet are merged
- **WHEN** the buffer is `"ab"` with cursors at `(0,1)` and `(0,2)`, and `deleteLeft` runs
- **THEN** the text is `""`, and there is exactly one cursor, at `(0,0)`

#### Scenario: Cursors inside one emoji delete it once
- **WHEN** line 0 is `"👍🏽"` with cursors at `(0,4)` (between the emoji and its modifier) and `(0,8)` (at the end), and `deleteLeft` runs
- **THEN** only the first cursor's delete applies: the text is `"🏽"`, and there is exactly one cursor, at `(0,0)`

#### Scenario: Nothing to delete
- **WHEN** a cursor is at `(0,0)` and `deleteLeft` runs, or at the end of the buffer and `deleteRight` runs
- **THEN** the text and the version id are unchanged

### Requirement: Undo grouping
Undo and redo SHALL operate on undo groups. They SHALL be formed with VS Code's rules (`cursorTypeEditOperations.shouldPushStackElementBetween`, `cursorDeleteOperations`):
- Each typing operation is classified:
  - **space**: typed text is a single `" "`. A space directly following another space-typing operation is a *consecutive space*; otherwise it is a *first space*.
  - **typing-other**: any other typed text.
- Whether a typing operation starts a new group is decided by these rules in order:
  1. If the previous edit was a typing operation and this one is not, a new group starts.
  2. Otherwise, if the previous edit was a *first space*, no new group starts (`abc d` stays one group after the space).
  3. Otherwise, a new group starts when the previous edit's kind differs from this one's. The kinds are typing-other, space (first or consecutive), deleteLeft, deleteRight and other.
- Typing `"\n"` always starts a new group.
- Consecutive `deleteLeft` operations share a group, as do consecutive `deleteRight` operations, except that a delete that joins two lines starts a new group.
- A delete with nothing to remove still takes part in grouping: it ends the current group if the rules above say so, and becomes the previous edit (VS Code `coreCommands` `DeleteLeft`/`DeleteRight` always push the stop and set the previous edit kind).
- Paste and cut are each their own group (a new group starts before and after them).
- Setting selections explicitly (not as a side effect of an edit) and saving each end the current group, as VS Code does (`pushStackElement` on cursor change and on save). They do not change which edit counts as the previous one.

#### Scenario: Words and spaces group like VS Code
- **WHEN** `"abc def"` is typed one character at a time into an empty buffer, and undo runs once
- **THEN** the text is `"abc"`; and after a second undo, the text is `""`

#### Scenario: Two spaces break the group
- **WHEN** `"ab  c"` is typed one character at a time, and undo runs three times
- **THEN** the texts after each undo are `"ab  "`, `"ab"` and `""`

#### Scenario: Switching from typing to deleting starts a group
- **WHEN** `"abc"` is typed, `deleteLeft` runs twice, and undo runs once
- **THEN** the text is `"abc"`

#### Scenario: A delete with nothing to remove ends the group
- **WHEN** `"a"` is typed, `deleteRight` runs at the end of the buffer, `"b"` is typed, and undo runs once
- **THEN** the text is `"a"`

#### Scenario: Selection change ends a group
- **WHEN** `"a"` is typed, the selection is set to the cursor's current position, `"b"` is typed, and undo runs once
- **THEN** the text is `"a"`

### Requirement: Undo and redo restore text and selections
Undo SHALL revert the most recent group and restore the selections as they were before it. Redo SHALL reapply the most recently undone group and restore the selections as they were after it. Any new edit after an undo SHALL discard the redo stack. Undo with an empty undo stack, and redo with an empty redo stack, SHALL change nothing.

#### Scenario: Multi-cursor edit undoes as one step
- **WHEN** three cursors type `"x"` as in the typing scenario, and undo runs
- **THEN** the text is `"ab\ncd\nef"`, and the three cursors are back at `(0,1)`, `(1,1)` and `(2,1)`

#### Scenario: Redo after undo
- **WHEN** `"abc"` is typed, undo runs, and redo runs
- **THEN** the text is `"abc"`, with the cursor at `(0,3)`

#### Scenario: New edit clears redo
- **WHEN** `"a"` is typed, undo runs, `"b"` is typed, and redo runs
- **THEN** the text is `"b"`

### Requirement: Version ids and dirty state
The buffer SHALL keep a version id that increases on every text change, including undo and redo (VS Code `TextModel.getVersionId`). It SHALL also keep an alternative version id that returns to its earlier value when an undo or redo returns the text to an earlier state (VS Code `getAlternativeVersionId`). The buffer is **dirty** when its alternative version id differs from the one recorded at the last load or save. Starting a save SHALL end the current undo group (VS Code `TextFileEditorModel.doSave` calls `pushStackElement`), so the saved state stays reachable by undo even when editing continues while the save is in progress.

#### Scenario: Undoing back to the saved state clears dirty
- **WHEN** a file is loaded, `"x"` is typed, and undo runs
- **THEN** the version id is greater than after the load, the alternative version id equals the one after the load, and the buffer is not dirty

#### Scenario: Save records a new clean state
- **WHEN** `"x"` is typed, the buffer is saved, and `"y"` is typed and undone
- **THEN** the buffer is not dirty; and after one more undo (removing `"x"`), the buffer is dirty

#### Scenario: Editing during a save keeps the saved state reachable
- **WHEN** `"x"` is typed, a save starts, `"y"` is typed, and the save completes
- **THEN** the buffer is dirty; and after one undo, the text is `"x"` and the buffer is not dirty

### Requirement: Change end of line sequence
Changing the buffer's EOL (VS Code `workbench.action.editor.changeEOL`, `TextModel.pushEOL`) SHALL rewrite every line break to the new EOL, as one undoable group that also counts as a text change for versioning and dirty state. Setting the current EOL SHALL change nothing.

#### Scenario: Switch LF to CRLF and undo
- **WHEN** an LF buffer `"a\nb"` is changed to CRLF, and then undo runs
- **THEN** after the change the text is `"a\r\nb"` and the buffer is dirty; after the undo the text is `"a\nb"`, the EOL is LF, and the buffer is not dirty

### Requirement: Copy and cut text
Copy SHALL compute clipboard data the way VS Code's `getPlainTextToCopy` does with `editor.emptySelectionClipboard` = true:
- Selections are taken in document order.
- A non-empty selection contributes its text.
- An empty selection contributes its whole line plus the buffer EOL, at most once per line.
- The clipboard text is the contributions joined with the EOL. When there is more than one contribution, the individual contributions are kept as the multi-cursor text.
- The data is marked *from empty selection* when there is exactly one selection and it is empty.

Cut SHALL produce the same data and then delete what was copied, as its own undo group (VS Code `DeleteOperations.cut`). For an empty selection, it deletes the whole line including its line break; on the last line of a multi-line buffer, it deletes the preceding line break instead.

#### Scenario: Empty selection copies the whole line
- **WHEN** the buffer is `"ab\ncd"` with an empty cursor at `(0,1)`, and copy runs
- **THEN** the clipboard text is `"ab\n"`, and the data is marked from empty selection

#### Scenario: Multi-selection copy
- **WHEN** selections `(0,0)–(0,1)` and `(1,0)–(1,1)` in `"ab\ncd"` are copied
- **THEN** the clipboard text is `"a\nc"`, and the multi-cursor text is `["a", "c"]`

#### Scenario: Cut of an empty selection removes the line
- **WHEN** the buffer is `"ab\ncd"` with an empty cursor at `(1,1)`, and cut runs
- **THEN** the text is `"ab"`, and the clipboard text is `"cd\n"`

#### Scenario: Cut of an empty selection on the first line
- **WHEN** the buffer is `"ab\ncd"` with an empty cursor at `(0,1)`, and cut runs
- **THEN** the text is `"cd"`, and undo restores `"ab\ncd"`

### Requirement: Paste distribution
Paste SHALL apply clipboard data like VS Code's `PasteOperation` with `editor.multiCursorPaste` = `spread`:
1. With several selections, if the data's multi-cursor text has as many entries as there are selections, the i-th entry replaces the i-th selection (in document order).
2. Otherwise, with several selections and data not marked from empty selection: after removing one trailing line break, if the text has exactly as many lines as there are selections, the i-th line replaces the i-th selection.
3. Otherwise each selection is replaced by the full text. Exception: when the data is marked from empty selection, the selection is empty, and the text has no line break except one at its end (VS Code checks `text.indexOf('\n') === text.length - 1`), the text is inserted at the start of the cursor's line instead, and the cursor keeps its place in the text (it moves down one line).

Pasted line breaks SHALL be normalized to the buffer EOL. A paste is its own undo group.

#### Scenario: Whole-line paste goes above the current line
- **WHEN** clipboard data `"ab\n"` marked from empty selection is pasted into `"xy"` with a cursor at `(0,1)`
- **THEN** the text is `"ab\nxy"`, with the cursor at `(1,1)`

#### Scenario: Lines are spread across cursors
- **WHEN** plain text `"1\n2\n3\n"` (not from empty selection, no multi-cursor text) is pasted into `"a\nb\nc"` with cursors at the end of each line
- **THEN** the text is `"a1\nb2\nc3"`

#### Scenario: Mismatched line count pastes everywhere
- **WHEN** plain text `"1\n2"` is pasted into `"a\nb\nc"` with cursors at the end of each line
- **THEN** each line receives `"1\n2"`, giving `"a1\n2\nb1\n2\nc1\n2"`

#### Scenario: CRLF clipboard into an LF buffer
- **WHEN** plain text `"x\r\ny"` is pasted into an empty LF buffer
- **THEN** the text is `"x\ny"`

### Requirement: Content change records
A `Document` SHALL be able to record, once enabled, one content-change batch for each applied edit batch. Each batch holds the validated pre-edit ranges with their EOL-normalized inserted text, in the coordinates of that batch, and the buffer as it is right after the batch, mirroring VS Code's `IModelContentChangedEvent.changes`. Every content mutation SHALL be recorded: typing, deleting, cut, paste, undo and redo. Batches that change nothing SHALL be dropped. Changing only the end-of-line sequence changes no line content and SHALL record no batch. Recording SHALL be off by default, so documents that don't use it pay nothing.

#### Scenario: Typing and undo are recorded
- **WHEN** recording is enabled, `x` is typed at `(0,1)` of `"ab"`, and the edit is undone
- **THEN** two batches are taken: the first holds the range `(0,1)–(0,1)` with text `x` and a buffer of `"axb"`; the second holds the range `(0,1)–(0,2)` with empty text and a buffer of `"ab"`

#### Scenario: Multi-cursor batch
- **WHEN** recording is enabled and `z` is typed with cursors at `(0,0)` and `(1,0)`
- **THEN** one batch holds both ranges, in pre-edit coordinates

#### Scenario: Off by default
- **WHEN** recording was never enabled and text is typed
- **THEN** taking the content changes returns no batches
