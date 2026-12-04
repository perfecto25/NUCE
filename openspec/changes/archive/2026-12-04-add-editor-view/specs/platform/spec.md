# Spec Delta

## MODIFIED Requirements

### Requirement: Window title reflects opened folder
When launched with a directory path, the window title SHALL be `<directory name> - Nuce`. When launched with a path to an existing file, the window title SHALL be `<file name> - Nuce`. These mirror VS Code's default `window.title` when only the active editor's short name or only the root name is present, together with the app name.

#### Scenario: Folder argument sets title
- **WHEN** `nuce /home/user/projects/demo` is launched and that path is an existing directory
- **THEN** the window title is `demo - Nuce`

#### Scenario: File argument sets title
- **WHEN** `nuce /home/user/notes/todo.txt` is launched and that path is an existing file
- **THEN** the window title is `todo.txt - Nuce`

#### Scenario: Nonexistent path
- **WHEN** `nuce /does/not/exist` is launched
- **THEN** the window opens with title `Nuce`, and a warning naming the path is written to stderr

## ADDED Requirements

### Requirement: Opening a file from the command line
When launched with a path to an existing file, the application SHALL load it in the background (text-buffer `Background file loading and saving`). It SHALL then show it in an editor that fills the window and has keyboard focus while the window is focused. The first frame SHALL NOT wait for the file to load. Until loading completes, the editor area shows the editor background with no text. If loading fails, the application SHALL write an error naming the path to stderr and keep the window open with the placeholder scene.

#### Scenario: File shown after loading
- **WHEN** `nuce` is launched with a 3-line UTF-8 file
- **THEN** after loading completes, the presented frame shows the file's three lines with line numbers 1–3, and the cursor at the start of line 1

#### Scenario: Unreadable file
- **WHEN** `nuce` is launched with an existing file that cannot be read (no read permission)
- **THEN** stderr contains an error naming the path, the window stays open, and the process does not panic

### Requirement: Input event delivery
The platform layer SHALL deliver input from the main window to the application on the UI thread, as platform-neutral events without winit types:
- **Key presses:** the logical key (named keys such as arrows, Home, PageUp, Backspace, Escape and Enter, or a character), the physical key code, whether it is a repeat, the text the key produces (if any), and the modifier state (Shift, Ctrl, Alt, and Super/Cmd).
- **Pointer:** pointer movement in logical pixels relative to the window's inner area, and pointer leaving the window.
- **Mouse buttons:** press and release, with the button and the modifier state at that moment.
- **Wheel:** deltas as either lines or logical pixels, with their sign normalized so that a positive vertical delta means scrolling toward the end of the document, together with the modifier state.
- **Focus:** window focus gained and lost.

The application SHALL be able to request a redraw after handling any event.

#### Scenario: Key with modifiers
- **WHEN** winit delivers a key press of ArrowDown while Shift is held
- **THEN** the application receives one key event with logical key ArrowDown, modifiers {Shift}, no text, and repeat false

#### Scenario: Wheel direction is normalized
- **WHEN** winit delivers a line-based wheel delta of one notch that scrolls content toward the end of the document
- **THEN** the application receives a line delta with vertical value +1.0

#### Scenario: Pointer position is logical
- **WHEN** the scale factor is 2.0 and winit reports the pointer at physical position (200, 100)
- **THEN** the application receives a pointer position of (100, 50)

#### Scenario: Focus changes
- **WHEN** the window loses focus and later regains it
- **THEN** the application receives focus-lost and then focus-gained

### Requirement: Mouse cursor icon
The application SHALL be able to set the window's mouse cursor icon to at least the default arrow and the text (I-beam) icon. The platform SHALL apply the change immediately, and SHALL NOT re-send it to the windowing system when the requested icon is already set.

#### Scenario: Set text cursor
- **WHEN** the application requests the text icon twice in a row
- **THEN** the platform forwards one cursor-icon change to the window

### Requirement: System clipboard
The platform SHALL provide reading and writing of plain text on the system clipboard (the X11 `CLIPBOARD` selection and Wayland data control on Linux, the general pasteboard on macOS, and the Windows clipboard). Clipboard operations SHALL run on a dedicated thread, never on the UI thread. A read SHALL deliver its result, the text or "no text available", through a completion callback, and SHALL complete within 1 second. When the clipboard has no text, or the owner doesn't answer within 1 second, the read reports "no text available".

#### Scenario: Write then read
- **WHEN** `"héllo\nwörld"` is written to the clipboard and then read back
- **THEN** the read delivers `"héllo\nwörld"`

#### Scenario: Read does not block the caller
- **WHEN** a clipboard read is started on the UI thread
- **THEN** the start call returns in under 1 ms, and the result arrives through the callback
