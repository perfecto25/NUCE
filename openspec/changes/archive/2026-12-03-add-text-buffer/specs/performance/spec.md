# Spec Delta

## ADDED Requirements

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
