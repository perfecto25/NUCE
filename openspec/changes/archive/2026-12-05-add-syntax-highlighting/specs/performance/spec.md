# Spec Delta

## ADDED Requirements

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
