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
