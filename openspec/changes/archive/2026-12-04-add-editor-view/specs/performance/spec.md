# Spec Delta

## ADDED Requirements

### Requirement: Editor frame preparation budget
In a release build on the reference CI environment, the editor SHALL prepare a frame within these limits. Preparing a frame means computing the layout, the visible lines, shaping, and building the scene, excluding GPU submission and present. The test uses the 100 MB LF reference file (see `Large file budgets`), loaded in an editor of 1200×800 logical pixels at scale factor 1.0 with default options.
- **Scroll jumps:** after a jump to a random scroll position, preparing the frame SHALL take under 4 ms median and under 16 ms maximum over 100 jumps. This holds with word wrap `off`, and with word wrap `on` once wrapping has completed.
- **Typing:** typing one character at a visible position in the middle of the document and preparing the next frame SHALL take under 4 ms median and under 16 ms maximum over 100 repetitions.

#### Scenario: Scroll jumps within budget
- **WHEN** the editor benchmark jumps to 100 random scroll positions in the 100 MB file with wrap off, and again with wrap on
- **THEN** every median is under 4 ms and every maximum is under 16 ms; otherwise the benchmark fails and prints the measured values

#### Scenario: Typing within budget
- **WHEN** the benchmark types 100 characters, one per frame, at the middle of the 100 MB file
- **THEN** the median type-plus-frame time is under 4 ms and the maximum is under 16 ms

### Requirement: Word wrap on large files
With word wrap on and the 100 MB LF reference file loaded, no single UI-thread call or frame SHALL block for more than 16 ms. This applies at 1200 logical pixels wide, where no line wraps, and at 600 logical pixels wide, where every line wraps. The calls covered are: turning wrap on or off, resizing, preparing a frame, Enter (splitting a line), joining two lines, and pasting 1,500 lines. Wrapping of the whole document SHALL complete within 3 seconds at 1200 pixels, and within 6 seconds at 600 pixels, on the reference CI environment. While it is incomplete, the visible lines SHALL be shown wrapped correctly, and the first visible model line SHALL stay at the top of the viewport while the rest of the wrapping data arrives.

#### Scenario: Wrap toggle stays responsive
- **WHEN** the benchmark turns word wrap on for the loaded 100 MB file at 1200 pixels, and prepares frames until wrapping completes
- **THEN** no toggle call or frame preparation takes 16 ms or more, wrapping completes in under 3 seconds, and the first visible model line is the same in every frame

#### Scenario: Every line wraps
- **WHEN** the same benchmark runs at 600 pixels wide, then performs 40 Enters, 40 line joins, one 1,500-line paste and one resize, preparing a frame after each
- **THEN** no call or frame takes 16 ms or more, wrapping completes in under 6 seconds, and the first visible model line stays fixed while wrapping data arrives

### Requirement: Editor idle redraws
While an editor has focus and nothing else changes, the application SHALL present at most 2 frames per second, caused only by cursor blinking. While the window is unfocused and nothing changes, it SHALL present no frames. On the reference CI environment, a focused editor showing a small file SHALL use less than 5% of one CPU core averaged over 5 seconds of idleness.

#### Scenario: Blink-only redraws
- **WHEN** an editor with a small file has focus and is idle for 5 seconds
- **THEN** at most 11 frames are presented in that time

#### Scenario: Unfocused editor is silent
- **WHEN** the window is unfocused and idle for 2 seconds
- **THEN** 0 frames are presented

#### Scenario: Idle CPU with a blinking cursor
- **WHEN** the perf gate opens a small file with focus assumed and samples CPU time over 5 idle seconds
- **THEN** the CPU time is under 250 ms, otherwise the gate fails and reports the measured value

### Requirement: Startup with a large file argument
Passing a file to `nuce` SHALL NOT delay the first frame by the file's load. The median `app_ms` of `nuce --measure-startup <100 MB LF reference file>` over at least 10 runs, after 3 warm-up runs, SHALL be below 60 ms on every environment, the same budget as with an empty workspace.

#### Scenario: Large file startup within budget
- **WHEN** the perf gate runs `nuce --measure-startup` with the 100 MB reference file as the argument
- **THEN** the median `app_ms` is below 60 ms, otherwise the gate fails and reports the measured median
