# performance Specification

## Purpose
Defines Nuce's resource budgets (startup time, idle memory, idle CPU), the exact way each is measured, and that every change is checked against them automatically, so the "light and fast" goal is enforced rather than aspirational.

## Requirements

### Requirement: Startup measurement mode
`nuce --measure-startup` SHALL start normally, present the first frame, print the following lines to stdout, and then exit with code 0:
- `first_frame_ms=<integer>`: milliseconds from process start to the return of the first present call.
- `gpu_init_ms=<integer>`: milliseconds spent in GPU initialization, meaning instance creation, adapter request, device request and the first surface configuration.
- `app_ms=<integer>`: `first_frame_ms` minus `gpu_init_ms`, i.e. the startup time Nuce itself controls.
- `adapter=hardware|software`: `software` when the GPU adapter is a CPU/software implementation (for example lavapipe/llvmpipe or WARP), otherwise `hardware`.

#### Scenario: Measurement output
- **WHEN** `nuce --measure-startup` is run
- **THEN** stdout contains exactly one line each matching `^first_frame_ms=\d+$`, `^gpu_init_ms=\d+$`, `^app_ms=\d+$` and `^adapter=(hardware|software)$`; `app_ms` equals `first_frame_ms - gpu_init_ms`; and the exit code is 0

### Requirement: Startup budget
The median over at least 10 runs (after 3 warm-up runs, empty workspace) of `nuce --measure-startup` SHALL meet these limits:
- `app_ms` below 60 ms on every environment, including software adapters.
- `first_frame_ms` below 150 ms when `adapter=hardware`.

On software adapters, `first_frame_ms` SHALL be reported but not enforced, because driver initialization there doesn't reflect real hardware.

#### Scenario: App startup within budget on CI
- **WHEN** the perf gate runs on the reference CI environment (software adapter)
- **THEN** the median `app_ms` is below 60 ms; otherwise the gate fails and reports the measured median. The median `first_frame_ms` is reported without failing the gate.

#### Scenario: Total startup within budget on hardware
- **WHEN** the perf gate runs where `adapter=hardware`
- **THEN** the median `first_frame_ms` is below 150 ms and the median `app_ms` is below 60 ms; otherwise the gate fails and reports which limit was exceeded

### Requirement: Idle memory budget
With an empty workspace, 5 seconds after the first frame, the private anonymous memory of the Nuce process (`RssAnon` on Linux; private bytes / private working set on macOS and Windows) SHALL be below 50 MB on every environment. Total resident set size (`VmRSS`), which includes shared driver and library file mappings outside Nuce's control, SHALL be measured and reported but not enforced.

#### Scenario: Idle private memory within budget
- **WHEN** the perf gate launches `nuce`, waits 5 seconds after the first frame and samples the process memory
- **THEN** `RssAnon` is below 50 MB, otherwise the gate fails and reports the measured value; and `VmRSS` and `RssFile` are reported in the job summary

### Requirement: Idle CPU budget
When the window is idle (no input, no animation, no background work pending), the process SHALL use less than 1% of one CPU core averaged over 5 seconds.

#### Scenario: Idle CPU
- **WHEN** the perf gate samples the process CPU time over 5 seconds of idleness
- **THEN** the CPU time consumed is under 50 ms

### Requirement: Budgets enforced automatically
The performance gate SHALL run in CI for every pull request that changes Rust code or Cargo files. It SHALL fail the check when any enforced budget in this capability is exceeded, and it SHALL publish all measured values (enforced and report-only) in the job summary.

#### Scenario: Regression blocks PR
- **WHEN** a pull request raises the median `app_ms` to 75 ms
- **THEN** the perf-gate check fails, and the job summary shows `app_ms median 75 ms > 60 ms budget`

### Requirement: Large file budgets
The text buffer SHALL meet these budgets in a release build on the reference CI environment (the perf-gate runner). The reference file consists of lines of 79 printable ASCII characters plus a line break, in two variants: LF (1,310,720 lines, exactly 100 × 2^20 bytes) and CRLF (1,294,538 lines, the whole-line count closest to 100 × 2^20 bytes).
- **Load:** reading, decoding, EOL detection and normalization, and building the buffer SHALL take under 1000 ms per variant (median of 3 runs).
- **Edit latency:** at a line in the middle of the loaded LF buffer, typing one character, `deleteLeft`, `undo` and `redo` SHALL each take under 1 ms median and under 10 ms maximum over 100 repetitions.
- **Line access:** reading the content of 60 consecutive lines starting at a random line SHALL take under 0.5 ms median over 100 repetitions.
- **Memory:** heap memory held by the loaded LF buffer, measured by a counting allocator after loading completes, SHALL be under 1.5× the file size. Peak heap during loading SHALL be under 2.5× the file size.
- **Undo history:** 1000 single-character edits on the loaded buffer SHALL grow heap memory by less than 1 MB. The undo stack stores edits, not text snapshots.

#### Scenario: Large file load within budget
- **WHEN** the large-file benchmark loads the LF and the CRLF reference files
- **THEN** each median load time is under 1000 ms, and the loaded buffers have the expected line count

#### Scenario: Edits stay fast in a 100 MB buffer
- **WHEN** the benchmark types, deletes, undoes and redoes 100 times at the middle of the loaded LF buffer, and reads 60-line windows 100 times
- **THEN** every median and maximum is within the budgets above

#### Scenario: Memory within budget
- **WHEN** the benchmark loads the LF reference file and then applies 1000 single-character edits
- **THEN** retained heap after loading is under 1.5× the file size, peak heap during loading is under 2.5×, and the 1000 edits add less than 1 MB

#### Scenario: Large file budgets are enforced in CI
- **WHEN** the perf-gate job runs and any large-file budget is exceeded
- **THEN** the job fails, and its summary lists every measured value with its budget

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

### Requirement: Lazy syntax loading at startup
With an empty workspace, startup SHALL NOT parse any grammar, compile any regular expression, build the language registry, or start a tokenizer thread. The only syntax-related work before the first frame SHALL be loading the default color theme's `include` chain. The existing `Startup budget` and `Idle memory budget` SHALL continue to hold with theme-driven editor colors.

#### Scenario: Nothing syntax-related at empty startup
- **WHEN** `nuce --measure-startup` runs with an empty workspace, with the syntax counters enabled (test build feature)
- **THEN** the grammar-parse, regex-compile and tokenizer-thread counters are all 0, and the language registry has not been built

#### Scenario: Startup with a source file argument
- **WHEN** the perf gate runs `nuce --measure-startup <reference TypeScript file>`, for at least 10 runs after 3 warm-ups
- **THEN** the median `app_ms` is below 60 ms, because grammar loading and tokenization happen on the worker after the first frame; otherwise the gate fails and reports the median

### Requirement: Time to colored viewport
In a release build on the reference CI environment, after a document is opened, the visible lines SHALL have accurate tokens within 100 ms. This applies to the reference TypeScript file opened at the top, and to the same file opened and immediately scrolled to its middle (heuristic tokens count for the middle case). The time is measured from the open call to the frame in which every visible line is drawn with tokens, and includes grammar loading. The reference TypeScript file is the vendored colorize fixture `test.ts` repeated until it reaches 50,000 lines, built by the test.

#### Scenario: Top of file colored quickly
- **WHEN** the syntax benchmark opens the reference TypeScript file in a 1200×800 editor and prepares frames until every visible line is drawn with tokens, over 10 runs in fresh tokenizer registries
- **THEN** the median time is under 100 ms, otherwise the benchmark fails and prints the measured values

#### Scenario: Middle of file colored quickly
- **WHEN** the benchmark opens the same file, scrolls immediately to line 25,000, and prepares frames until every visible line is drawn with tokens (heuristic or accurate)
- **THEN** the median time is under 100 ms

### Requirement: Retokenization latency
In a release build on the reference CI environment, with the reference TypeScript file fully tokenized, typing one character inside an identifier in a visible line SHALL keep the UI-thread cost of the edit plus the next frame under the existing `Editor frame preparation budget` typing limits. The worker's accurate tokens for that line SHALL be applied within 16 ms of the edit, median over 100 repetitions.

#### Scenario: Edit retokenized within a frame
- **WHEN** the benchmark types 100 characters, one per frame, into an identifier at line 25,000 of the fully tokenized reference TypeScript file
- **THEN** the median time from edit to applied accurate tokens is under 16 ms, and the type-plus-frame time stays under 4 ms median and 16 ms maximum

### Requirement: Background tokenization throughput and memory
In a release build on the reference CI environment, the worker SHALL fully tokenize the reference TypeScript file (50,000 lines) within 5 seconds of opening it. After full tokenization, the heap memory held by that document's tokens and line states, measured by a counting allocator, SHALL be under 24 MiB, excluding the compiled grammar. No single UI-thread frame SHALL take 16 ms or more while the worker runs.

#### Scenario: Full tokenization within budget
- **WHEN** the benchmark opens the reference TypeScript file and waits for tokenization to finish, preparing frames throughout
- **THEN** it finishes in under 5 seconds, the token-store heap is under 24 MiB, and no frame takes 16 ms or more; otherwise the benchmark fails and prints the measured values
