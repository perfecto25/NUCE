#!/usr/bin/env bash
# Self-test for scripts/perf/gate.sh using stubbed measurements (PERF_GATE_STUB), so the
# budget logic is checked without building or launching nuce.
set -euo pipefail

gate="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/gate.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0
tb_stub_file=""
ep_stub_file=""
sp_stub_file=""
# defaults of the editor-view measurements; cases override them before calling stub
large_runs="40 41 42"
ts_runs="40 41 42"
counters_extra=""
f_cpu=50
blink=10
unf=0

# stub <adapter> <app runs> <first-frame runs> <rss_anon_kib> <cpu_ms>
stub() {
    cat >"$tmp/stub.env" <<STUB
stub_adapter=$1
app_ms_runs="$2"
first_frame_ms_runs="$3"
gpu_init_ms_runs="20 21 22"
rss_anon_kib=$4
vm_rss_kib=90000
rss_file_kib=50000
cpu_ms=$5
font_init_ms=9.9
large_app_ms_runs="$large_runs"
focus_cpu_ms=$f_cpu
blink_frames=$blink
unfocused_frames=$unf
ts_app_ms_runs="$ts_runs"
STUB
    if [[ -n "$counters_extra" ]]; then
        # a counters build output where $counters_extra replaces the zero line of that counter
        {
            echo 'startup_counters="'
            for c in syntax_grammar_parses syntax_regex_compiles syntax_tokenizer_threads syntax_tokenize_calls \
                syntax_language_registries asset_grammar_lookups asset_language_configuration_lookups \
                asset_theme_lookups asset_index_lookups; do
                if [[ "$counters_extra" == "$c="* ]]; then echo "$counters_extra"; else echo "$c=0"; fi
            done
            echo '"'
        } >>"$tmp/stub.env"
    fi
}

# run_gate: sets $rc, $summary (step-summary file text) and $err (stderr)
run_gate() {
    : >"$tmp/summary.md"
    rc=0
    GITHUB_STEP_SUMMARY="$tmp/summary.md" PERF_GATE_STUB="$tmp/stub.env" \
        PERF_GATE_TB_STUB="$tb_stub_file" PERF_GATE_TB_STUB_RC="${tb_stub_rc:-0}" \
        PERF_GATE_EP_STUB="$ep_stub_file" PERF_GATE_EP_STUB_RC="${ep_stub_rc:-0}" \
        PERF_GATE_SP_STUB="$sp_stub_file" PERF_GATE_SP_STUB_RC="${sp_stub_rc:-0}" \
        "$gate" >"$tmp/stdout" 2>"$tmp/stderr" || rc=$?
    summary="$(cat "$tmp/summary.md")"
    err="$(cat "$tmp/stderr")"
}

check() { # <name> <condition-result: 0 ok>
    if (($2 == 0)); then
        echo "ok   - $1"
    else
        echo "FAIL - $1"
        echo "  rc=$rc"
        echo "  stderr: $err"
        echo "  summary: $summary"
        failures=$((failures + 1))
    fi
}

contains() { [[ "$1" == *"$2"* ]]; }

GOOD_RSS=$((30 * 1024))

# spec: performance/startup-budget
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "software: app_ms in budget passes; first_frame reported, not enforced" \
    "$(((rc == 0)) && contains "$summary" "no (software adapter, reported only)" && echo 0 || echo 1)"

# spec: performance/startup-budget
stub software "40 41 42" "400 410 420" "$GOOD_RSS" 10
run_gate
check "software: first_frame_ms 410 does not fail the gate but is published" \
    "$(((rc == 0)) && contains "$summary" "410 ms" && echo 0 || echo 1)"

# spec: performance/startup-budget
stub hardware "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "hardware: first_frame 130 and app_ms 41 pass" "$((rc == 0 ? 0 : 1))"

# spec: performance/startup-budget
stub hardware "40 41 42" "190 200 210" "$GOOD_RSS" 10
run_gate
check "hardware: first_frame_ms median 200 > 150 fails and names the limit" \
    "$(((rc == 1)) && contains "$err" "first_frame_ms median 200 ms > 150 ms budget" && echo 0 || echo 1)"

# spec: performance/startup-budget
# spec: performance/budgets-enforced-automatically
stub software "70 75 80" "120 130 140" "$GOOD_RSS" 10
run_gate
check "app_ms median 75 fails with the documented message in stderr and the job summary" \
    "$(((rc == 1)) && contains "$err" "app_ms median 75 ms > 60 ms budget" \
        && contains "$summary" "app_ms median 75 ms > 60 ms budget" && echo 0 || echo 1)"

# spec: performance/startup-budget
stub software "10 90 50 55 52" "1 2 3 4 5" "$GOOD_RSS" 10
run_gate
check "median (not mean/max) of the runs is used: 10 90 50 55 52 -> 52" \
    "$(((rc == 0)) && contains "$summary" "| 52 ms |" && echo 0 || echo 1)"

# spec: performance/idle-memory-budget
stub software "40 41 42" "120 130 140" "$((60 * 1024))" 10
run_gate
check "RssAnon 60 MiB fails and reports the measured value" \
    "$(((rc == 1)) && contains "$err" "RssAnon 60.0 MiB > 50 MiB budget" && echo 0 || echo 1)"

# spec: performance/idle-memory-budget
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "VmRSS and RssFile are reported but never enforced" \
    "$(((rc == 0)) && contains "$summary" "| VmRSS |" && contains "$summary" "| RssFile |" \
        && contains "$summary" "| RssAnon" && echo 0 || echo 1)"

# spec: performance/idle-cpu-budget
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 60
run_gate
check "idle CPU 60 ms over 5 s fails" \
    "$(((rc == 1)) && contains "$err" "idle CPU 60 ms > 50 ms budget" && echo 0 || echo 1)"

# spec: performance/idle-cpu-budget
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 49
run_gate
check "idle CPU 49 ms passes" "$((rc == 0 ? 0 : 1))"

# spec: performance/budgets-enforced-automatically
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "a passing run publishes enforced and report-only values to the job summary" \
    "$(contains "$summary" "| gpu_init_ms" && contains "$summary" "| font_init_ms" \
        && contains "$summary" "| adapter | software" && contains "$summary" "| idle CPU" \
        && echo 0 || echo 1)"

# spec: performance/budgets-enforced-automatically
stub hardware "70 75 80" "190 200 210" "$((60 * 1024))" 60
run_gate
check "every violation is reported, not only the first" \
    "$(((rc == 1)) && contains "$err" "app_ms median 75" && contains "$err" "first_frame_ms median 200" \
        && contains "$err" "RssAnon" && contains "$err" "idle CPU" && echo 0 || echo 1)"

# spec: performance/startup-measurement-mode
# Malformed run output must abort the gate with a clear message (fake nuce on PATH-less BIN).
cat >"$tmp/fake_nuce" <<'FAKE'
#!/usr/bin/env bash
echo "first_frame_ms=50"
echo "gpu_init_ms=20"
echo "app_ms=99"
echo "adapter=software"
FAKE
chmod +x "$tmp/fake_nuce"
rc=0
PERF_GATE_BIN="$tmp/fake_nuce" \
    "$gate" >/dev/null 2>"$tmp/stderr" || rc=$?
err="$(cat "$tmp/stderr")"
summary=""
check "malformed run (app_ms != first_frame - gpu_init) aborts with a perf-gate message" \
    "$(((rc == 2)) && contains "$err" "perf-gate: run 3: app_ms=99 is not first_frame_ms=50 - gpu_init_ms=20" && echo 0 || echo 1)"

# spec: performance/budgets-enforced-automatically
stub software "60 60 60" "120 130 140" "$GOOD_RSS" 10
run_gate
check "value equal to a strict budget fails with the >= wording" \
    "$(((rc == 1)) && contains "$err" "app_ms median 60 ms ≥ 60 ms budget" && echo 0 || echo 1)"

# tb_stub <retained_ratio> <load_lf_ms> <type_max_us>: large-file benchmark output
tb_stub() {
    cat >"$tmp/tb.out" <<TB
tb_load_lf_ms=$2
tb_load_crlf_ms=110
tb_type_median_us=2
tb_type_max_us=$3
tb_delete_left_median_us=2
tb_delete_left_max_us=8
tb_undo_median_us=1
tb_undo_max_us=7
tb_redo_median_us=1
tb_redo_max_us=2
tb_lines_median_us=19
tb_retained_ratio=$1
tb_peak_ratio=2.135
tb_undo_growth_bytes=373672
TB
    tb_stub_file="$tmp/tb.out"
}

# spec: performance/large-file-budgets
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
tb_stub 1.135 109 11
run_gate
check "large-file: all values within budget pass and every one is listed with its budget" \
    "$(((rc == 0)) && contains "$summary" "| tb_load_lf_ms | 109 ms | < 1000 ms |" \
        && contains "$summary" "| tb_retained_ratio | 1.135 x file size | < 1.5 x file size |" \
        && contains "$summary" "| tb_undo_growth_bytes |" && echo 0 || echo 1)"

# spec: performance/large-file-budgets
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
tb_stub 1.62 1000 12000
run_gate
check "large-file: every exceeded budget fails the gate, is named, and all values are in the summary" \
    "$(((rc == 1)) && contains "$err" "tb_retained_ratio 1.62 x file size > 1.5 x file size budget" \
        && contains "$err" "tb_load_lf_ms 1000 ms ≥ 1000 ms budget" \
        && contains "$err" "tb_type_max_us 12000 us > 10000 us budget" \
        && contains "$summary" "| tb_peak_ratio | 2.135" && echo 0 || echo 1)"

# spec: performance/large-file-budgets
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
tb_stub 1.135 109 11
sed -i '/^tb_peak_ratio=/d' "$tmp/tb.out"
run_gate
check "large-file: a missing metric aborts the gate" \
    "$(((rc == 2)) && contains "$err" "did not report tb_peak_ratio" && echo 0 || echo 1)"

# spec: performance/large-file-budgets
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
tb_stub 1.135 109 11
tb_stub_rc=101
run_gate
check "large-file: all values pass but the benchmark exited non-zero -> the gate fails" \
    "$(((rc == 2)) && contains "$err" "large-file benchmark failed (exit status 101)" && echo 0 || echo 1)"
tb_stub_rc=0
tb_stub_file=""

# ep_stub <jump_off_median_us> <wrap_1200_ms> <wrap_600_max_call_us>: editor benchmark output
ep_stub() {
    cat >"$tmp/ep.out" <<EP
ep_lines=1310721
ep_jump_wrap_off_median_us=$1
ep_jump_wrap_off_max_us=876
ep_jump_wrap_on_median_us=592
ep_jump_wrap_on_max_us=3865
ep_type_median_us=112
ep_type_max_us=299
ep_wrap_1200_ms=$2
ep_wrap_1200_max_call_us=4524
ep_wrap_600_ms=2981
ep_wrap_600_max_call_us=$3
EP
    ep_stub_file="$tmp/ep.out"
}

# spec: performance/editor-frame-preparation-budget
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
ep_stub 339 439 7156
run_gate
check "editor benchmark: values within budget pass and each is listed with its budget" \
    "$(((rc == 0)) && contains "$summary" "| ep_jump_wrap_off_median_us | 339 us | < 4000 us |" \
        && contains "$summary" "| ep_wrap_600_ms | 2981 ms | < 6000 ms |" \
        && contains "$summary" "| ep_type_max_us |" && echo 0 || echo 1)"

# spec: performance/editor-frame-preparation-budget
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
ep_stub 4000 439 7156
run_gate
check "editor benchmark: a jump median of 4000 us fails with the >= wording" \
    "$(((rc == 1)) && contains "$err" "ep_jump_wrap_off_median_us 4000 us ≥ 4000 us budget" && echo 0 || echo 1)"

# spec: performance/word-wrap-on-large-files
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
ep_stub 339 3500 17000
run_gate
check "editor benchmark: slow wrapping and a 17 ms call both fail and are named" \
    "$(((rc == 1)) && contains "$err" "ep_wrap_1200_ms 3500 ms > 3000 ms budget" \
        && contains "$err" "ep_wrap_600_max_call_us 17000 us > 16000 us budget" && echo 0 || echo 1)"

# spec: performance/word-wrap-on-large-files
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
ep_stub 339 439 7156
sed -i '/^ep_wrap_600_ms=/d' "$tmp/ep.out"
run_gate
check "editor benchmark: a missing metric aborts the gate" \
    "$(((rc == 2)) && contains "$err" "did not report ep_wrap_600_ms" && echo 0 || echo 1)"

# spec: performance/word-wrap-on-large-files
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
ep_stub 339 439 7156
ep_stub_rc=101
run_gate
check "editor benchmark: values pass but the benchmark exited non-zero -> the gate fails" \
    "$(((rc == 2)) && contains "$err" "editor benchmark failed (exit status 101)" && echo 0 || echo 1)"
ep_stub_rc=0
ep_stub_file=""

# spec: performance/startup-with-a-large-file-argument
large_runs="40 41 42"
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "large file startup: median 41 ms passes and is in the table" \
    "$(((rc == 0)) && contains "$summary" "| app_ms with a 100 MB file argument (median of 3) | 41 ms | < 60 ms |" && echo 0 || echo 1)"

# spec: performance/startup-with-a-large-file-argument
large_runs="70 75 80"
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "large file startup: median 75 ms fails and reports the measured median" \
    "$(((rc == 1)) && contains "$err" "app_ms median with a 100 MB file 75 ms > 60 ms budget" && echo 0 || echo 1)"

# spec: performance/startup-with-a-large-file-argument
large_runs="60 60 60"
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "large file startup: median equal to 60 ms fails" \
    "$(((rc == 1)) && contains "$err" "app_ms median with a 100 MB file 60 ms ≥ 60 ms budget" && echo 0 || echo 1)"
large_runs="40 41 42"

# spec: performance/editor-idle-redraws
f_cpu=249
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "focused idle CPU 249 ms passes and is in the table" \
    "$(((rc == 0)) && contains "$summary" "| focused idle CPU, small file (5 s) | 249 ms | < 250 ms |" && echo 0 || echo 1)"

# spec: performance/editor-idle-redraws
f_cpu=300
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "focused idle CPU 300 ms fails and reports the measured value" \
    "$(((rc == 1)) && contains "$err" "focused idle CPU 300 ms > 250 ms budget" && echo 0 || echo 1)"
f_cpu=50

# spec: performance/editor-idle-redraws
blink=11
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "blink-only: 11 frames in 5 s passes" \
    "$(((rc == 0)) && contains "$summary" "| focused idle frames (blink only, 5 s) | 11 | <= 11 |" && echo 0 || echo 1)"

# spec: performance/editor-idle-redraws
blink=12
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "blink-only: 12 frames in 5 s fails" \
    "$(((rc == 1)) && contains "$err" "focused idle frames 12 > 11 frames budget" && echo 0 || echo 1)"
blink=10

# spec: performance/editor-idle-redraws
blink=0
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "blink-only: 0 frames in 5 s is a broken measurement and fails" \
    "$(((rc == 2)) && contains "$err" "reported 0 frames" && echo 0 || echo 1)"
blink=10

# spec: performance/editor-idle-redraws
unf=0
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "unfocused: 0 frames in 2 s passes" \
    "$(((rc == 0)) && contains "$summary" "| unfocused idle frames (2 s) | 0 | 0 |" && echo 0 || echo 1)"

# spec: performance/editor-idle-redraws
unf=1
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "unfocused: 1 frame in 2 s fails" \
    "$(((rc == 1)) && contains "$err" "unfocused idle frames 1 > 0 frames budget" && echo 0 || echo 1)"
unf=0

# spec: performance/lazy-syntax-loading-at-startup
ts_runs="40 41 42"
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "TypeScript file startup: median 41 ms passes and is in the table; counters are listed" \
    "$(((rc == 0)) && contains "$summary" "| app_ms with a TypeScript file argument (median of 3) | 41 ms | < 60 ms |" \
        && contains "$summary" "| startup counter syntax_grammar_parses | 0 | 0 | yes | pass |" \
        && contains "$summary" "| startup counter asset_theme_lookups | 0 | - |" && echo 0 || echo 1)"

# spec: performance/lazy-syntax-loading-at-startup
ts_runs="70 75 80"
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "TypeScript file startup: median 75 ms fails and reports the measured median" \
    "$(((rc == 1)) && contains "$err" "app_ms median with a TypeScript file 75 ms > 60 ms budget" && echo 0 || echo 1)"
ts_runs="40 41 42"

# spec: performance/lazy-syntax-loading-at-startup
counters_extra="syntax_grammar_parses=1"
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "startup counters: a grammar parse at empty startup fails the gate" \
    "$(((rc == 1)) && contains "$err" "startup counter syntax_grammar_parses 1 > 0" && echo 0 || echo 1)"

# spec: performance/lazy-syntax-loading-at-startup
counters_extra="asset_theme_lookups=4"
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
run_gate
check "startup counters: theme lookups are reported, not enforced" \
    "$(((rc == 0)) && contains "$summary" "| startup counter asset_theme_lookups | 4 | - |" && echo 0 || echo 1)"
counters_extra=""

# sp_stub <colored_middle_median_us> <retokenize_median_us> <token_heap_bytes>: syntax benchmark output
sp_stub() {
    cat >"$tmp/sp.out" <<SP
sp_colored_top_median_us=17752
sp_colored_top_max_us=20902
sp_colored_middle_median_us=$1
sp_colored_middle_max_us=26356
sp_retokenize_median_us=$2
sp_retokenize_max_us=1243
sp_edit_frame_median_us=583
sp_edit_frame_max_us=1241
sp_full_ms=2445
sp_full_frames=2042
sp_full_frame_max_us=1406
sp_token_heap_bytes=$3
sp_token_store_bytes=4039304
SP
    sp_stub_file="$tmp/sp.out"
}

# spec: performance/time-to-colored-viewport
# spec: performance/retokenization-latency
# spec: performance/background-tokenization-throughput-and-memory
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
sp_stub 20940 593 7619485
run_gate
check "syntax benchmark: values within budget pass and each is listed with its budget" \
    "$(((rc == 0)) && contains "$summary" "| sp_colored_middle_median_us | 20940 us | < 100000 us |" \
        && contains "$summary" "| sp_full_ms | 2445 ms | < 5000 ms |" \
        && contains "$summary" "| sp_token_heap_bytes | 7619485 bytes | < 25165824 bytes |" && echo 0 || echo 1)"

# spec: performance/background-tokenization-throughput-and-memory
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
sp_stub 20940 593 7619485
run_gate
check "syntax benchmark: unbudgeted sp_ values are listed as report-only rows" \
    "$(((rc == 0)) && contains "$summary" "| sp_colored_middle_max_us | 26356 | - | no (report only) | reported |" \
        && contains "$summary" "| sp_full_frames | 2042 | - | no (report only) | reported |" \
        && contains "$summary" "| sp_token_store_bytes | 4039304 | - | no (report only) | reported |" \
        && ! contains "$summary" "| sp_full_ms | 2445 | - |" && echo 0 || echo 1)"

# spec: performance/time-to-colored-viewport
# spec: performance/retokenization-latency
# spec: performance/background-tokenization-throughput-and-memory
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
sp_stub 100000 16000 30000000
run_gate
check "syntax benchmark: every exceeded budget fails and is named" \
    "$(((rc == 1)) && contains "$err" "sp_colored_middle_median_us 100000 us ≥ 100000 us budget" \
        && contains "$err" "sp_retokenize_median_us 16000 us ≥ 16000 us budget" \
        && contains "$err" "sp_token_heap_bytes 30000000 bytes > 25165824 bytes budget" && echo 0 || echo 1)"

# spec: performance/background-tokenization-throughput-and-memory
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
sp_stub 20940 593 7619485
sed -i '/^sp_full_ms=/d' "$tmp/sp.out"
run_gate
check "syntax benchmark: a missing metric aborts the gate" \
    "$(((rc == 2)) && contains "$err" "did not report sp_full_ms" && echo 0 || echo 1)"

# spec: performance/background-tokenization-throughput-and-memory
stub software "40 41 42" "120 130 140" "$GOOD_RSS" 10
sp_stub 20940 593 7619485
sp_stub_rc=101
run_gate
check "syntax benchmark: values pass but the benchmark exited non-zero -> the gate fails" \
    "$(((rc == 2)) && contains "$err" "syntax benchmark failed (exit status 101)" && echo 0 || echo 1)"
sp_stub_rc=0
sp_stub_file=""

if ((failures)); then
    echo "$failures check(s) failed" >&2
    exit 1
fi
echo "all gate self-tests passed"
