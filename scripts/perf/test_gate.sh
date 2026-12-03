#!/usr/bin/env bash
# Self-test for scripts/perf/gate.sh using stubbed measurements (PERF_GATE_STUB), so the
# budget logic is checked without building or launching nuce.
set -euo pipefail

gate="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/gate.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
failures=0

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
STUB
}

# run_gate: sets $rc, $summary (step-summary file text) and $err (stderr)
run_gate() {
    : >"$tmp/summary.md"
    rc=0
    GITHUB_STEP_SUMMARY="$tmp/summary.md" PERF_GATE_STUB="$tmp/stub.env" \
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

if ((failures)); then
    echo "$failures check(s) failed" >&2
    exit 1
fi
echo "all gate self-tests passed"
