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
