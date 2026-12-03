# platform Specification

## Purpose
Defines how Nuce starts as a native desktop process: its command-line interface, how its main window opens, resizes and closes, and how the process exits, on Linux (Wayland and X11), macOS and Windows.

## Requirements

### Requirement: Native main window
On launch without special flags, the application SHALL open one native top-level window titled `Nuce` with a default inner size of 1200×800 logical pixels. It SHALL declare a minimum inner size of 400×270 logical pixels to the platform's window manager, and enforce that minimum itself wherever the platform allows the application to. These mirror VS Code's default and minimum window sizes. It SHALL do this on Linux Wayland, Linux X11, macOS and Windows.

#### Scenario: Window opens with default geometry
- **WHEN** `nuce` is launched with no arguments on a supported platform
- **THEN** exactly one window is shown, with title `Nuce` and an inner size of 1200×800 logical pixels

#### Scenario: Minimum size is declared
- **WHEN** the main window has been created
- **THEN** the window's size hints given to the window manager (for example `WM_NORMAL_HINTS` minimum size on X11) are 400×270 logical pixels multiplied by the scale factor

### Requirement: Window title reflects opened folder
When launched with a directory path, the window title SHALL be `<directory name> - Nuce`. This mirrors VS Code's default `window.title` with only the root name and app name present.

#### Scenario: Folder argument sets title
- **WHEN** `nuce /home/user/projects/demo` is launched and that path is an existing directory
- **THEN** the window title is `demo - Nuce`

#### Scenario: Nonexistent path
- **WHEN** `nuce /does/not/exist` is launched
- **THEN** the window opens with title `Nuce`, and a warning naming the path is written to stderr

### Requirement: Command-line interface
The application SHALL accept `nuce [path]`, `--version`, `--help` and `--measure-startup`. `--version` SHALL print `nuce <semver>` (the workspace version) to stdout and exit with code 0 without opening a window. An unknown flag SHALL print usage to stderr and exit with code 2.

#### Scenario: Version flag
- **WHEN** `nuce --version` is run
- **THEN** stdout is `nuce <version>` matching the workspace version, no window opens, and the exit code is 0

#### Scenario: Unknown flag
- **WHEN** `nuce --bogus` is run
- **THEN** usage text is written to stderr, no window opens, and the exit code is 2

### Requirement: Clean shutdown
Closing the main window SHALL end the process with exit code 0. All GPU and window resources SHALL be released, and no panic output SHALL be produced.

#### Scenario: Close via window manager
- **WHEN** the user closes the main window through the window manager (close button, or Alt+F4 / the platform's close-window shortcut)
- **THEN** the process exits with code 0 within 500 ms and writes nothing to stderr

### Requirement: Resize keeps content correct
When the window is resized or moved between displays with different scale factors, the application SHALL redraw at the new size and scale before presenting, without stretched or stale frames persisting after the resize completes.

#### Scenario: Resize redraw
- **WHEN** the window is resized from 1200×800 to 900×600 logical pixels
- **THEN** the next presented frame matches the surface's new physical size, and the content is laid out for 900×600
