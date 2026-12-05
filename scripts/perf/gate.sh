#!/usr/bin/env bash
# Performance gate (contract: openspec/specs/performance).
#
#   scripts/perf/gate.sh
#
# 1. release build of `nuce`
# 2. 3 warm-up + 10 measured runs of `nuce --measure-startup`; medians of app_ms,
#    first_frame_ms, gpu_init_ms
# 3. launch `nuce` (empty workspace), sample RssAnon/VmRSS/RssFile 5 s after the first frame and
#    the CPU time used over the following 5 idle seconds
# 4. 3 warm-up + 10 measured runs of `nuce --measure-startup <100 MB reference file>`
# 5. 3 warm-up + 10 measured runs of `nuce --measure-startup <reference TypeScript file>` (the
#    colorize fixture test.ts repeated to 50,000 lines, generated into the gate's temp dir)
# 6. focused idle with a small file (NUCE_TEST_ASSUME_FOCUS=1): CPU time over 5 s and the frames
#    presented in those 5 s (blink only); unfocused idle: frames presented in 2 s
# 7. one `nuce --measure-startup` run of a `--features counters` build (empty workspace, built into
#    its own target dir `target/perf-counters`): the syntax and asset counters printed after the
#    four spec lines must be 0
# 8. release run of the nuce-text large-file benchmark (name=value lines, tb_*)
# 9. release run of the nuce-editor benchmark on the 100 MB reference file (name=value lines, ep_*)
# 10. release run of the nuce-editor syntax benchmarks on the reference TypeScript file (`sp_*`
#    lines)
# 11. Markdown table to stdout (and appended to $GITHUB_STEP_SUMMARY when set); non-zero exit on any enforced violation
#
# Budgets (enforced unless noted):
#   app_ms median            < 60 ms   everywhere
#   first_frame_ms median    < 150 ms  only when adapter=hardware (reported otherwise)
#   RssAnon                  < 50 MiB  (VmRSS, RssFile reported only)
#   idle CPU over 5 s        < 50 ms
#   large-file budgets       see TB_BUDGETS below (crates/nuce-text/tests/large_file.rs, ~10 s)
#   editor budgets           see EP_BUDGETS below (crates/nuce-editor/tests/editor_perf.rs)
#   app_ms, 100 MB file arg  < 60 ms median (same method as the empty-workspace startup)
#   app_ms, TypeScript file argument < 60 ms median (grammar loading happens after the first frame)
#   syntax benchmarks        see SP_BUDGETS below (crates/nuce-editor/tests/syntax_perf.rs, ~30 s)
#   startup counters         grammar parses, regex compiles, tokenizer threads, tokenize calls,
#                            language registries, grammar and language-configuration lookups: 0
#   focused idle CPU         < 250 ms over 5 s (small file, blink only)
#   focused idle frames      <= 11 in 5 s (blink only); unfocused idle frames: 0 in 2 s
#
# Environment:
#   DISPLAY / WAYLAND_DISPLAY  used as is; when neither is set a private Xvfb is started.
#   PERF_GATE_SOFTWARE=1       force the software adapter and a private Xvfb (what CI does).
#   PERF_GATE_BIN=<path>       self-test hook: use this binary (no build, no display setup).
#   PERF_GATE_STUB=<file>      self-test hook (scripts/perf/test_gate.sh): skip build and runs and
#                              read key=value measurements from <file> instead.
#   PERF_GATE_TB_STUB_RC=<n>   exit status the stubbed benchmark pretends to have had (default 0).
#   PERF_GATE_TB_STUB=<file>   self-test hook: read the large-file `name=value` lines from <file>
#                              instead of running the benchmark. Without it the benchmark runs
#                              (release) unless PERF_GATE_STUB or PERF_GATE_BIN is set, in which
#                              case the large-file rows are omitted.
#   PERF_GATE_EP_STUB=<file>   like PERF_GATE_TB_STUB for the editor benchmark (`ep_*` lines);
#   PERF_GATE_EP_STUB_RC=<n>   its pretended exit status (default 0).
#   PERF_GATE_SP_STUB=<file>   like PERF_GATE_TB_STUB for the syntax benchmarks (`sp_*` lines);
#   PERF_GATE_SP_STUB_RC=<n>   its pretended exit status (default 0).
#   PERF_GATE_COUNTERS_BIN=<path>  self-test hook: a `--features counters` binary to use instead of
#                              building one.
#   (PERF_GATE_STUB files also provide large_app_ms_runs, focus_cpu_ms, blink_frames and
#   unfocused_frames; optionally ts_app_ms_runs (default "40 41 42") and startup_counters, the
#   counter lines of the counters build (default: all zero).)
set -euo pipefail

readonly WARMUP=3
readonly RUNS=10
readonly BUDGET_APP_MS=60
readonly BUDGET_FIRST_FRAME_MS=150
readonly BUDGET_RSS_ANON_KIB=$((50 * 1024))
readonly BUDGET_CPU_MS=50
readonly IDLE_SECS=5
readonly UNFOCUSED_SECS=2
readonly SETTLE_SECS=1
readonly BUDGET_LARGE_APP_MS=60
readonly BUDGET_FOCUS_CPU_MS=250
readonly BUDGET_BLINK_FRAMES=11
readonly BUDGET_UNFOCUSED_FRAMES=0
readonly BUDGET_TS_APP_MS=60
readonly TS_LINES=50000
readonly LARGE_FILE_BYTES=$((100 * 1024 * 1024))
readonly RUN_GAP_SECS=0.7

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
tmp="$(mktemp -d)"
nuce_pid=""
xvfb_pid=""
large_dir=""

# the counters that must be 0 at empty-workspace startup
readonly ZERO_COUNTERS=(
    syntax_grammar_parses
    syntax_regex_compiles
    syntax_tokenizer_threads
    syntax_tokenize_calls
    syntax_language_registries
    asset_grammar_lookups
    asset_language_configuration_lookups
)
# reported only: the theme include chain and the index files read by the theme loader
readonly REPORTED_COUNTERS=(asset_theme_lookups asset_index_lookups)

zero_counters() {
    local c
    for c in "${ZERO_COUNTERS[@]}" "${REPORTED_COUNTERS[@]}"; do echo "$c=0"; done
}

cleanup() {
    [[ -n "$nuce_pid" ]] && kill "$nuce_pid" 2>/dev/null || true
    [[ -n "$xvfb_pid" ]] && kill "$xvfb_pid" 2>/dev/null || true
    rm -rf "$tmp"
    [[ -n "$large_dir" ]] && rm -rf "$large_dir"
    return 0
}
trap cleanup EXIT

die() {
    echo "perf-gate: $*" >&2
    exit 2
}

# median of the integers given as arguments (mean of the two middle values, rounded down,
# for an even count)
median() {
    local sorted n
    # shellcheck disable=SC2207
    sorted=($(printf '%s\n' "$@" | sort -n))
    n=${#sorted[@]}
    ((n > 0)) || die "no samples"
    if ((n % 2)); then
        echo "${sorted[n / 2]}"
    else
        echo $(((sorted[n / 2 - 1] + sorted[n / 2]) / 2))
    fi
}

kib_to_mib() { awk -v k="$1" 'BEGIN { printf "%.1f", k / 1024 }'; }

start_xvfb() {
    command -v Xvfb >/dev/null || die "no display available and Xvfb is not installed"
    Xvfb -displayfd 3 -screen 0 1920x1080x24 -nolisten tcp 3>"$tmp/display" 2>/dev/null &
    xvfb_pid=$!
    local i
    for ((i = 0; i < 100; i++)); do
        [[ -s "$tmp/display" ]] && break
        sleep 0.1
    done
    [[ -s "$tmp/display" ]] || die "Xvfb did not start"
    export DISPLAY=":$(tr -d '[:space:]' <"$tmp/display")"
    unset WAYLAND_DISPLAY XAUTHORITY
}

proc_field_kib() { # <pid> <field>
    awk -v f="$2:" '$1 == f { print $2 }' "/proc/$1/status"
}

cpu_ticks() { # utime + stime of <pid>, in clock ticks
    # the comm field may contain spaces: strip everything up to the closing parenthesis
    local rest
    rest="$(sed 's/^.*) //' "/proc/$1/stat")"
    # fields after comm start at field 3 (state); utime and stime are fields 14 and 15
    awk '{ print $12 + $13 }' <<<"$rest"
}

frame_count() { grep -c '^frame n=' "$tmp/nuce.out" || true; }

wait_shown() {
    local i
    for ((i = 0; i < 300; i++)); do
        grep -q '^shown ' "$tmp/nuce.out" 2>/dev/null && break
        kill -0 "$nuce_pid" 2>/dev/null || die "nuce exited early: $(cat "$tmp/nuce.err")"
        sleep 0.1
    done
    grep -q '^shown ' "$tmp/nuce.out" || die "nuce never showed its window"
}

alive() { # <what>: the idle process must still be running
    kill -0 "$nuce_pid" 2>/dev/null || die "nuce exited during idle (before $1): $(cat "$tmp/nuce.err")"
}

# Exactly the four spec lines, with app_ms == first_frame_ms - gpu_init_ms.
validate_run() { # <output> <run index>
    local out="$1" n="$2" ff gpu app
    [[ "$(wc -l <<<"$out")" -eq 4 ]] || die "run $n: expected exactly 4 output lines, got: $out"
    for re in '^first_frame_ms=[0-9]+$' '^gpu_init_ms=[0-9]+$' '^app_ms=[0-9]+$' '^adapter=(hardware|software)$'; do
        [[ "$(grep -cE "$re" <<<"$out")" -eq 1 ]] || die "run $n: output does not have exactly one line matching $re: $out"
    done
    ff="$(sed -n 's/^first_frame_ms=//p' <<<"$out")"
    gpu="$(sed -n 's/^gpu_init_ms=//p' <<<"$out")"
    app="$(sed -n 's/^app_ms=//p' <<<"$out")"
    ((app == ff - gpu)) || die "run $n: app_ms=$app is not first_frame_ms=$ff - gpu_init_ms=$gpu"
}

# ---------------------------------------------------------------------------------- measuring

if [[ -n "${PERF_GATE_STUB:-}" ]]; then
    # shellcheck disable=SC1090
    source "$PERF_GATE_STUB"
    # shellcheck disable=SC2154 # provided by the stub
    read -ra app_runs <<<"$app_ms_runs"
    # shellcheck disable=SC2154
    read -ra ff_runs <<<"$first_frame_ms_runs"
    # shellcheck disable=SC2154
    read -ra gpu_runs <<<"$gpu_init_ms_runs"
    font_init_ms=${font_init_ms:-n/a}
    # shellcheck disable=SC2154
    read -ra large_app_runs <<<"$large_app_ms_runs"
    # shellcheck disable=SC2154 # focus_cpu_ms, blink_frames, unfocused_frames come from the stub
    : "$focus_cpu_ms" "$blink_frames" "$unfocused_frames"
    read -ra ts_app_runs <<<"${ts_app_ms_runs:-40 41 42}"
    counters_out="${startup_counters:-$(zero_counters)}"
else
    if [[ -n "${PERF_GATE_BIN:-}" ]]; then
        : # self-test: fake binary, no display needed
    elif [[ "${PERF_GATE_SOFTWARE:-}" == 1 ]]; then
        export NUCE_TEST_FORCE_SOFTWARE=1
        start_xvfb
    elif [[ -z "${DISPLAY:-}" && -z "${WAYLAND_DISPLAY:-}" ]]; then
        start_xvfb
    fi

    if [[ -n "${PERF_GATE_BIN:-}" ]]; then
        bin="$PERF_GATE_BIN"
    else
        (cd "$root" && cargo build --release -p nuce --locked) >&2
        bin="${CARGO_TARGET_DIR:-$root/target}/release/nuce"
    fi
    [[ -x "$bin" ]] || die "release binary not found at $bin"

    app_runs=() ff_runs=() gpu_runs=()
    adapter=""
    for ((i = 0; i < WARMUP + RUNS; i++)); do
        # Let the display server finish tearing down the previous client: back to back runs
        # measure the X server's cleanup (+30..50 ms under Xvfb), not Nuce.
        sleep "$RUN_GAP_SECS"
        out="$(timeout 30 "$bin" --measure-startup)" || die "nuce --measure-startup failed or timed out (run $i)"
        ((i < WARMUP)) && continue
        validate_run "$out" "$i"
        app_runs+=("$(sed -n 's/^app_ms=\([0-9]*\)$/\1/p' <<<"$out")")
        ff_runs+=("$(sed -n 's/^first_frame_ms=\([0-9]*\)$/\1/p' <<<"$out")")
        gpu_runs+=("$(sed -n 's/^gpu_init_ms=\([0-9]*\)$/\1/p' <<<"$out")")
        run_adapter="$(sed -n 's/^adapter=\(hardware\|software\)$/\1/p' <<<"$out")"
        [[ -z "$adapter" || "$adapter" == "$run_adapter" ]] || die "adapter changed between runs ($adapter, then $run_adapter in run $i)"
        adapter="$run_adapter"
    done

    # Idle sampling: first frame, +5 s memory, then CPU over the next 5 s.
    NUCE_TEST_REPORT=1 "$bin" >"$tmp/nuce.out" 2>"$tmp/nuce.err" &
    nuce_pid=$!
    for ((i = 0; i < 300; i++)); do
        grep -q '^shown ' "$tmp/nuce.out" 2>/dev/null && break
        kill -0 "$nuce_pid" 2>/dev/null || die "nuce exited early: $(cat "$tmp/nuce.err")"
        sleep 0.1
    done
    grep -q '^shown ' "$tmp/nuce.out" || die "nuce never showed its window"
    sleep "$IDLE_SECS"
    alive "memory sample"
    rss_anon_kib="$(proc_field_kib "$nuce_pid" RssAnon)"
    vm_rss_kib="$(proc_field_kib "$nuce_pid" VmRSS)"
    rss_file_kib="$(proc_field_kib "$nuce_pid" RssFile)"
    clk_tck="$(getconf CLK_TCK)"
    alive "CPU sample start"
    ticks0="$(cpu_ticks "$nuce_pid")"
    sleep "$IDLE_SECS"
    alive "CPU sample"
    ticks1="$(cpu_ticks "$nuce_pid")"
    cpu_ms=$(((ticks1 - ticks0) * 1000 / clk_tck))
    font_init_ms="$(sed -n 's/^startup .*font_init_ms=\([-0-9.]*\).*$/\1/p' "$tmp/nuce.out" | head -n1)"
    font_init_ms="${font_init_ms:-n/a}"
    # Close it (SIGTERM; the window has no other external close path without extra tools).
    kill "$nuce_pid" 2>/dev/null || true
    wait "$nuce_pid" 2>/dev/null || true
    nuce_pid=""

    # ---- 100 MB file argument: the same startup method, the file must not delay the first frame.
    # The file lives under target/ (never the RAM-backed system temp dir).
    large_dir="$root/target/perf-gate-$$"
    large="$large_dir/reference.txt"
    mkdir -p "$large_dir"
    # The reference file of nuce-text's large_file benchmark: 79 printable ASCII characters per
    # line (rotated per line, so only 95 distinct lines) plus LF, 100 MiB in total.
    awk -v n=$((LARGE_FILE_BYTES / 80)) 'BEGIN {
        for (c = 32; c <= 126; c++) a = a sprintf("%c", c)
        for (r = 0; r < 95; r++) {
            s = ""
            for (j = 0; j < 79; j++) s = s substr(a, (r + j * 7) % 95 + 1, 1)
            l[r] = s
        }
        for (i = 0; i < n; i++) print l[i % 95]
    }' >"$large"
    [[ "$(wc -c <"$large")" -eq "$LARGE_FILE_BYTES" ]] || die "generated reference file has the wrong size"
    large_app_runs=()
    for ((i = 0; i < WARMUP + RUNS; i++)); do
        sleep "$RUN_GAP_SECS"
        out="$(timeout 60 "$bin" --measure-startup "$large")" || die "nuce --measure-startup <large file> failed or timed out (run $i)"
        ((i < WARMUP)) && continue
        validate_run "$out" "large file run $i"
        large_app_runs+=("$(sed -n 's/^app_ms=\([0-9]*\)$/\1/p' <<<"$out")")
    done
    rm -rf "$large_dir"
    large_dir=""

    # spec: performance/lazy-syntax-loading-at-startup
    # ---- TypeScript file argument: grammar loading and tokenizing must not delay the first frame.
    # test.ts is the colorize fixture; repeating it to 50,000 lines gives the reference file.
    ts_src="$root/crates/nuce-syntax/tests/data/colorize/fixtures/test.ts"
    [[ -f "$ts_src" ]] || die "reference TypeScript fixture not found at $ts_src"
    ts_file="$tmp/reference.ts"
    awk -v n="$TS_LINES" '{ a[NR - 1] = $0 } END { for (i = 0; i < n; i++) print a[i % NR] }' "$ts_src" >"$ts_file"
    [[ "$(wc -l <"$ts_file")" -eq "$TS_LINES" ]] || die "generated TypeScript reference file has the wrong line count"
    ts_app_runs=()
    for ((i = 0; i < WARMUP + RUNS; i++)); do
        sleep "$RUN_GAP_SECS"
        out="$(timeout 60 "$bin" --measure-startup "$ts_file")" || die "nuce --measure-startup <TypeScript file> failed or timed out (run $i)"
        ((i < WARMUP)) && continue
        validate_run "$out" "TypeScript file run $i"
        ts_app_runs+=("$(sed -n 's/^app_ms=\([0-9]*\)$/\1/p' <<<"$out")")
    done

    # ---- focused idle (small file, focus assumed): CPU over 5 s and frames presented in them
    small="$tmp/small.txt"
    printf 'hello nuce\nsecond line\n' >"$small"
    NUCE_TEST_ASSUME_FOCUS=1 NUCE_TEST_REPORT=1 "$bin" "$small" >"$tmp/nuce.out" 2>"$tmp/nuce.err" &
    nuce_pid=$!
    wait_shown
    sleep "$SETTLE_SECS"
    alive "focused idle sample start"
    frames0="$(frame_count)"
    ticks0="$(cpu_ticks "$nuce_pid")"
    sleep "$IDLE_SECS"
    alive "focused idle sample"
    ticks1="$(cpu_ticks "$nuce_pid")"
    frames1="$(frame_count)"
    focus_cpu_ms=$(((ticks1 - ticks0) * 1000 / clk_tck))
    blink_frames=$((frames1 - frames0))
    kill "$nuce_pid" 2>/dev/null || true
    wait "$nuce_pid" 2>/dev/null || true
    nuce_pid=""

    # ---- unfocused idle: no frames at all
    NUCE_TEST_ASSUME_FOCUS=0 NUCE_TEST_REPORT=1 "$bin" "$small" >"$tmp/nuce.out" 2>"$tmp/nuce.err" &
    nuce_pid=$!
    wait_shown
    sleep "$SETTLE_SECS"
    alive "unfocused idle sample start"
    frames0="$(frame_count)"
    sleep "$UNFOCUSED_SECS"
    alive "unfocused idle sample"
    unfocused_frames=$(($(frame_count) - frames0))
    kill "$nuce_pid" 2>/dev/null || true
    wait "$nuce_pid" 2>/dev/null || true
    nuce_pid=""

    # spec: performance/lazy-syntax-loading-at-startup
    # spec: assets/embedded-assets-with-lazy-access
    # ---- counters build, empty workspace: nothing syntax-related ran before the first frame.
    # Only the `counters` feature build prints the extra lines; the normal binary is unchanged.
    if [[ -n "${PERF_GATE_COUNTERS_BIN:-}" ]]; then
        counters_bin="$PERF_GATE_COUNTERS_BIN"
    elif [[ -n "${PERF_GATE_BIN:-}" ]]; then
        counters_bin="$bin"
    else
        # A separate target dir keeps `release/nuce` the normal build.
        counters_target="${PERF_GATE_COUNTERS_TARGET_DIR:-${CARGO_TARGET_DIR:-$root/target}/perf-counters}"
        (cd "$root" && cargo build --release -p nuce --features counters --locked --target-dir "$counters_target") >&2
        counters_bin="$counters_target/release/nuce"
    fi
    counters_out="$(timeout 30 "$counters_bin" --measure-startup)" || die "nuce --measure-startup (counters build) failed or timed out"
fi

((blink_frames > 0)) || die "focused idle run reported 0 frames: frame reporting or the cursor blink is broken"

# ------------------------------------------------------------------- large-file benchmark

# name:budget:unit (all strict "<"), in report order
readonly TB_BUDGETS=(
    "tb_load_lf_ms:1000:ms"
    "tb_load_crlf_ms:1000:ms"
    "tb_type_median_us:1000:us"
    "tb_type_max_us:10000:us"
    "tb_delete_left_median_us:1000:us"
    "tb_delete_left_max_us:10000:us"
    "tb_undo_median_us:1000:us"
    "tb_undo_max_us:10000:us"
    "tb_redo_median_us:1000:us"
    "tb_redo_max_us:10000:us"
    "tb_lines_median_us:500:us"
    "tb_retained_ratio:1.5:x file size"
    "tb_peak_ratio:2.5:x file size"
    "tb_undo_growth_bytes:1048576:bytes"
)
# editor benchmark (crates/nuce-editor/tests/editor_perf.rs), same format
readonly EP_BUDGETS=(
    "ep_jump_wrap_off_median_us:4000:us"
    "ep_jump_wrap_off_max_us:16000:us"
    "ep_jump_wrap_on_median_us:4000:us"
    "ep_jump_wrap_on_max_us:16000:us"
    "ep_type_median_us:4000:us"
    "ep_type_max_us:16000:us"
    "ep_wrap_1200_ms:3000:ms"
    "ep_wrap_1200_max_call_us:16000:us"
    "ep_wrap_600_ms:6000:ms"
    "ep_wrap_600_max_call_us:16000:us"
)
# syntax benchmarks (crates/nuce-editor/tests/syntax_perf.rs), same format; heap: 24 MiB
readonly SP_BUDGETS=(
    "sp_colored_top_median_us:100000:us"
    "sp_colored_middle_median_us:100000:us"
    "sp_retokenize_median_us:16000:us"
    "sp_edit_frame_median_us:4000:us"
    "sp_edit_frame_max_us:16000:us"
    "sp_full_ms:5000:ms"
    "sp_full_frame_max_us:16000:us"
    "sp_token_heap_bytes:25165824:bytes"
)
tb_out=""
tb_rc=0
sp_out=""
sp_extra_names=() sp_extra_values=()
sp_rc=0
ep_out=""
ep_rc=0
if [[ -n "${PERF_GATE_TB_STUB:-}" ]]; then
    tb_out="$(cat "$PERF_GATE_TB_STUB")"
    tb_rc="${PERF_GATE_TB_STUB_RC:-0}"
    echo "stubbed benchmark exit status $tb_rc" >"$tmp/tb.err"
elif [[ -z "${PERF_GATE_STUB:-}" && -z "${PERF_GATE_BIN:-}" ]]; then
    # Budget violations are judged below from the printed values; a non-zero exit status with no
    # violation (a panic or failed sanity assert) fails the gate too.
    (cd "$root" && cargo test --release --locked -p nuce-text --test large_file -- \
        --ignored --nocapture --test-threads=1) >"$tmp/tb.out" 2>"$tmp/tb.err" || tb_rc=$?
    tb_out="$(grep -oE 'tb_[a-z_]+=[0-9.]+' "$tmp/tb.out" || true)"  # the first one follows "test name ... " on its line
    [[ -n "$tb_out" ]] || die "large-file benchmark produced no metrics: $(tail -n 20 "$tmp/tb.err")"
fi
if [[ -n "${PERF_GATE_EP_STUB:-}" ]]; then
    ep_out="$(cat "$PERF_GATE_EP_STUB")"
    ep_rc="${PERF_GATE_EP_STUB_RC:-0}"
    echo "stubbed benchmark exit status $ep_rc" >"$tmp/ep.err"
elif [[ -z "${PERF_GATE_STUB:-}" && -z "${PERF_GATE_BIN:-}" ]]; then
    (cd "$root" && cargo test --release --locked -p nuce-editor --test editor_perf -- \
        --ignored --nocapture --test-threads=1) >"$tmp/ep.out" 2>"$tmp/ep.err" || ep_rc=$?
    ep_out="$(grep -oE 'ep_[a-z0-9_]+=[0-9.]+' "$tmp/ep.out" || true)"
    [[ -n "$ep_out" ]] || die "editor benchmark produced no metrics: $(tail -n 20 "$tmp/ep.err")"
fi

# spec: performance/time-to-colored-viewport
# spec: performance/retokenization-latency
# spec: performance/background-tokenization-throughput-and-memory
if [[ -n "${PERF_GATE_SP_STUB:-}" ]]; then
    sp_out="$(cat "$PERF_GATE_SP_STUB")"
    sp_rc="${PERF_GATE_SP_STUB_RC:-0}"
    echo "stubbed benchmark exit status $sp_rc" >"$tmp/sp.err"
elif [[ -z "${PERF_GATE_STUB:-}" && -z "${PERF_GATE_BIN:-}" ]]; then
    (cd "$root" && cargo test --release --locked -p nuce-editor --test syntax_perf -- \
        --ignored --nocapture --test-threads=1) >"$tmp/sp.out" 2>"$tmp/sp.err" || sp_rc=$?
    sp_out="$(grep -oE 'sp_[a-z0-9_]+=[0-9.]+' "$tmp/sp.out" || true)"
    [[ -n "$sp_out" ]] || die "syntax benchmark produced no metrics: $(tail -n 20 "$tmp/sp.err")"
fi

tb_value() { sed -n "s/^$1=\\([0-9.]*\\)\$/\\1/p" <<<"$tb_out" | tail -n1; }

large_app_ms="$(median "${large_app_runs[@]}")"
ts_app_ms="$(median "${ts_app_runs[@]}")"
app_ms="$(median "${app_runs[@]}")"
first_frame_ms="$(median "${ff_runs[@]}")"
gpu_init_ms="$(median "${gpu_runs[@]}")"
adapter="${adapter:-}"
if [[ -n "${PERF_GATE_STUB:-}" ]]; then
    # shellcheck disable=SC2154
    adapter="$stub_adapter"
fi
[[ "$adapter" == hardware || "$adapter" == software ]] || die "unknown adapter '$adapter'"

# ---------------------------------------------------------------------------------- judging

violations=()
# cmp <value> <budget>: ">" when strictly over, "≥" when equal (the budgets are strict "<")
cmp() { if (($1 > $2)); then echo ">"; else echo "≥"; fi; }
verdict() { # <over-budget: 0|1>
    if (($1)); then echo "FAIL"; else echo "pass"; fi
}

v_app=$((app_ms >= BUDGET_APP_MS))
((v_app)) && violations+=("app_ms median ${app_ms} ms $(cmp "$app_ms" "$BUDGET_APP_MS") ${BUDGET_APP_MS} ms budget")

if [[ "$adapter" == hardware ]]; then
    v_ff=$((first_frame_ms >= BUDGET_FIRST_FRAME_MS))
    ff_enforced="yes (hardware adapter)"
    ((v_ff)) && violations+=("first_frame_ms median ${first_frame_ms} ms $(cmp "$first_frame_ms" "$BUDGET_FIRST_FRAME_MS") ${BUDGET_FIRST_FRAME_MS} ms budget")
else
    v_ff=0
    ff_enforced="no (software adapter, reported only)"
fi

v_anon=$((rss_anon_kib >= BUDGET_RSS_ANON_KIB))
((v_anon)) && violations+=("RssAnon $(kib_to_mib "$rss_anon_kib") MiB $(cmp "$rss_anon_kib" "$BUDGET_RSS_ANON_KIB") $((BUDGET_RSS_ANON_KIB / 1024)) MiB budget")

v_cpu=$((cpu_ms >= BUDGET_CPU_MS))
((v_cpu)) && violations+=("idle CPU ${cpu_ms} ms $(cmp "$cpu_ms" "$BUDGET_CPU_MS") ${BUDGET_CPU_MS} ms budget (over ${IDLE_SECS} s)")

v_large=$((large_app_ms >= BUDGET_LARGE_APP_MS))
((v_large)) && violations+=("app_ms median with a 100 MB file ${large_app_ms} ms $(cmp "$large_app_ms" "$BUDGET_LARGE_APP_MS") ${BUDGET_LARGE_APP_MS} ms budget")

v_ts=$((ts_app_ms >= BUDGET_TS_APP_MS))
((v_ts)) && violations+=("app_ms median with a TypeScript file ${ts_app_ms} ms $(cmp "$ts_app_ms" "$BUDGET_TS_APP_MS") ${BUDGET_TS_APP_MS} ms budget")

# spec: performance/lazy-syntax-loading-at-startup
counter_names=() counter_values=() counter_enforced=() counter_verdicts=()
counter_value() { sed -n "s/^$1=\\([0-9]*\\)\$/\\1/p" <<<"$counters_out" | tail -n1; }
for name in "${ZERO_COUNTERS[@]}" "${REPORTED_COUNTERS[@]}"; do
    value="$(counter_value "$name")"
    [[ -n "$value" ]] || die "the counters build did not report $name: $counters_out"
    enforced=no over=0
    if [[ " ${ZERO_COUNTERS[*]} " == *" $name "* ]]; then
        enforced=yes
        ((value != 0)) && over=1 && violations+=("startup counter $name ${value} > 0 (empty workspace must do no syntax work)")
    fi
    counter_names+=("$name") counter_values+=("$value") counter_enforced+=("$enforced") counter_verdicts+=("$over")
done

v_fcpu=$((focus_cpu_ms >= BUDGET_FOCUS_CPU_MS))
((v_fcpu)) && violations+=("focused idle CPU ${focus_cpu_ms} ms $(cmp "$focus_cpu_ms" "$BUDGET_FOCUS_CPU_MS") ${BUDGET_FOCUS_CPU_MS} ms budget (over ${IDLE_SECS} s)")

v_blink=$((blink_frames > BUDGET_BLINK_FRAMES))
((v_blink)) && violations+=("focused idle frames ${blink_frames} > ${BUDGET_BLINK_FRAMES} frames budget (over ${IDLE_SECS} s)")

v_unf=$((unfocused_frames > BUDGET_UNFOCUSED_FRAMES))
((v_unf)) && violations+=("unfocused idle frames ${unfocused_frames} > ${BUDGET_UNFOCUSED_FRAMES} frames budget (over ${UNFOCUSED_SECS} s)")

tb_names=() tb_values=() tb_limits=() tb_units=() tb_verdicts=()
ep_value() { sed -n "s/^$1=\\([0-9.]*\\)\$/\\1/p" <<<"$ep_out" | tail -n1; }
if [[ -n "$tb_out" ]]; then
    for entry in "${TB_BUDGETS[@]}"; do
        IFS=: read -r name limit unit <<<"$entry"
        value="$(tb_value "$name")"
        [[ -n "$value" ]] || die "large-file benchmark did not report $name"
        over="$(awk -v v="$value" -v b="$limit" 'BEGIN { print (v + 0 >= b + 0) ? 1 : 0 }')"
        tb_names+=("$name") tb_values+=("$value") tb_limits+=("$limit") tb_units+=("$unit") tb_verdicts+=("$over")
        if ((over)); then
            rel="$(awk -v v="$value" -v b="$limit" 'BEGIN { print (v + 0 > b + 0) ? ">" : "≥" }')"
            violations+=("$name ${value} ${unit} ${rel} ${limit} ${unit} budget")
        fi
    done
    if ((tb_rc != 0)) && ! printf '%s\n' "${violations[@]}" | grep -q '^tb_'; then
        die "large-file benchmark failed (exit status $tb_rc): $(tail -n 20 "$tmp/tb.err")"
    fi
fi
if [[ -n "$ep_out" ]]; then
    for entry in "${EP_BUDGETS[@]}"; do
        IFS=: read -r name limit unit <<<"$entry"
        value="$(ep_value "$name")"
        [[ -n "$value" ]] || die "editor benchmark did not report $name"
        over="$(awk -v v="$value" -v b="$limit" 'BEGIN { print (v + 0 >= b + 0) ? 1 : 0 }')"
        tb_names+=("$name") tb_values+=("$value") tb_limits+=("$limit") tb_units+=("$unit") tb_verdicts+=("$over")
        if ((over)); then
            rel="$(awk -v v="$value" -v b="$limit" 'BEGIN { print (v + 0 > b + 0) ? ">" : "≥" }')"
            violations+=("$name ${value} ${unit} ${rel} ${limit} ${unit} budget")
        fi
    done
    if ((ep_rc != 0)) && ! printf '%s\n' "${violations[@]}" | grep -q '^ep_'; then
        die "editor benchmark failed (exit status $ep_rc): $(tail -n 20 "$tmp/ep.err")"
    fi
fi

if [[ -n "$sp_out" ]]; then
    sp_value() { sed -n "s/^$1=\\([0-9.]*\\)\$/\\1/p" <<<"$sp_out" | tail -n1; }
    for entry in "${SP_BUDGETS[@]}"; do
        IFS=: read -r name limit unit <<<"$entry"
        value="$(sp_value "$name")"
        [[ -n "$value" ]] || die "syntax benchmark did not report $name"
        over="$(awk -v v="$value" -v b="$limit" 'BEGIN { print (v + 0 >= b + 0) ? 1 : 0 }')"
        tb_names+=("$name") tb_values+=("$value") tb_limits+=("$limit") tb_units+=("$unit") tb_verdicts+=("$over")
        if ((over)); then
            rel="$(awk -v v="$value" -v b="$limit" 'BEGIN { print (v + 0 > b + 0) ? ">" : "≥" }')"
            violations+=("$name ${value} ${unit} ${rel} ${limit} ${unit} budget")
        fi
    done
    # every other sp_* line is reported, not enforced
    while IFS='=' read -r name value; do
        [[ -n "$name" ]] || continue
        budgeted=0
        for entry in "${SP_BUDGETS[@]}"; do
            [[ "${entry%%:*}" == "$name" ]] && budgeted=1
        done
        ((budgeted)) || { sp_extra_names+=("$name"); sp_extra_values+=("$value"); }
    done < <(awk -F= '!seen[$1]++ { print }' <<<"$sp_out")
    if ((sp_rc != 0)) && ! printf '%s\n' "${violations[@]}" | grep -q '^sp_'; then
        die "syntax benchmark failed (exit status $sp_rc): $(tail -n 20 "$tmp/sp.err")"
    fi
fi

report() {
    echo "## Nuce performance gate"
    echo
    echo "| Metric | Value | Budget | Enforced | Result |"
    echo "|---|---|---|---|---|"
    echo "| app_ms (median of ${#app_runs[@]}) | ${app_ms} ms | < ${BUDGET_APP_MS} ms | yes | $(verdict "$v_app") |"
    echo "| first_frame_ms (median of ${#ff_runs[@]}) | ${first_frame_ms} ms | < ${BUDGET_FIRST_FRAME_MS} ms | ${ff_enforced} | $(if [[ "$adapter" == hardware ]]; then verdict "$v_ff"; else echo "reported"; fi) |"
    echo "| gpu_init_ms (median of ${#gpu_runs[@]}) | ${gpu_init_ms} ms | - | no (report only) | reported |"
    echo "| font_init_ms (idle run) | ${font_init_ms} ms | - | no (report only) | reported |"
    echo "| adapter | ${adapter} | - | no | reported |"
    echo "| RssAnon (idle, 5 s after first frame) | $(kib_to_mib "$rss_anon_kib") MiB | < $((BUDGET_RSS_ANON_KIB / 1024)) MiB | yes | $(verdict "$v_anon") |"
    echo "| VmRSS | $(kib_to_mib "$vm_rss_kib") MiB | - | no (report only) | reported |"
    echo "| RssFile | $(kib_to_mib "$rss_file_kib") MiB | - | no (report only) | reported |"
    echo "| idle CPU (${IDLE_SECS} s) | ${cpu_ms} ms | < ${BUDGET_CPU_MS} ms | yes | $(verdict "$v_cpu") |"
    echo "| app_ms with a 100 MB file argument (median of ${#large_app_runs[@]}) | ${large_app_ms} ms | < ${BUDGET_LARGE_APP_MS} ms | yes | $(verdict "$v_large") |"
    echo "| app_ms with a TypeScript file argument (median of ${#ts_app_runs[@]}) | ${ts_app_ms} ms | < ${BUDGET_TS_APP_MS} ms | yes | $(verdict "$v_ts") |"
    for i in "${!counter_names[@]}"; do
        if [[ "${counter_enforced[i]}" == yes ]]; then
            echo "| startup counter ${counter_names[i]} | ${counter_values[i]} | 0 | yes | $(verdict "${counter_verdicts[i]}") |"
        else
            echo "| startup counter ${counter_names[i]} | ${counter_values[i]} | - | no (report only) | reported |"
        fi
    done
    echo "| focused idle CPU, small file (${IDLE_SECS} s) | ${focus_cpu_ms} ms | < ${BUDGET_FOCUS_CPU_MS} ms | yes | $(verdict "$v_fcpu") |"
    echo "| focused idle frames (blink only, ${IDLE_SECS} s) | ${blink_frames} | <= ${BUDGET_BLINK_FRAMES} | yes | $(verdict "$v_blink") |"
    echo "| unfocused idle frames (${UNFOCUSED_SECS} s) | ${unfocused_frames} | ${BUDGET_UNFOCUSED_FRAMES} | yes | $(verdict "$v_unf") |"
    for i in "${!tb_names[@]}"; do
        echo "| ${tb_names[i]} | ${tb_values[i]} ${tb_units[i]} | < ${tb_limits[i]} ${tb_units[i]} | yes | $(verdict "${tb_verdicts[i]}") |"
    done
    for i in "${!sp_extra_names[@]}"; do
        echo "| ${sp_extra_names[i]} | ${sp_extra_values[i]} | - | no (report only) | reported |"
    done
    echo
    echo "app_ms runs: ${app_runs[*]}  "
    echo "first_frame_ms runs: ${ff_runs[*]}  "
    echo "app_ms runs (100 MB file): ${large_app_runs[*]}  "
    echo "app_ms runs (TypeScript file): ${ts_app_runs[*]}"
    if ((${#violations[@]})); then
        echo
        echo "**Budget violations**"
        echo
        printf -- '- %s\n' "${violations[@]}"
    fi
}

if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
    # Also to stdout so the values appear in the job log.
    report | tee -a "$GITHUB_STEP_SUMMARY"
else
    report
fi

if ((${#violations[@]})); then
    printf 'perf-gate: %s\n' "${violations[@]}" >&2
    exit 1
fi
echo "perf-gate: all enforced budgets met" >&2
