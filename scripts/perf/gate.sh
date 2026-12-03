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
# 4. release run of the nuce-text large-file benchmark (name=value lines, tb_*)
# 5. Markdown table to stdout (and appended to $GITHUB_STEP_SUMMARY when set); non-zero exit on any enforced violation
#
# Budgets (enforced unless noted):
#   app_ms median            < 60 ms   everywhere
#   first_frame_ms median    < 150 ms  only when adapter=hardware (reported otherwise)
#   RssAnon                  < 50 MiB  (VmRSS, RssFile reported only)
#   idle CPU over 5 s        < 50 ms
#   large-file budgets       see TB_BUDGETS below (crates/nuce-text/tests/large_file.rs, ~10 s)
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
set -euo pipefail

readonly WARMUP=3
readonly RUNS=10
readonly BUDGET_APP_MS=60
readonly BUDGET_FIRST_FRAME_MS=150
readonly BUDGET_RSS_ANON_KIB=$((50 * 1024))
readonly BUDGET_CPU_MS=50
readonly IDLE_SECS=5
readonly RUN_GAP_SECS=0.7

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
tmp="$(mktemp -d)"
nuce_pid=""
xvfb_pid=""

cleanup() {
    [[ -n "$nuce_pid" ]] && kill "$nuce_pid" 2>/dev/null || true
    [[ -n "$xvfb_pid" ]] && kill "$xvfb_pid" 2>/dev/null || true
    rm -rf "$tmp"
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
fi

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
tb_out=""
tb_rc=0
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

tb_value() { sed -n "s/^$1=\\([0-9.]*\\)\$/\\1/p" <<<"$tb_out" | tail -n1; }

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

tb_names=() tb_values=() tb_limits=() tb_units=() tb_verdicts=()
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
    for i in "${!tb_names[@]}"; do
        echo "| ${tb_names[i]} | ${tb_values[i]} ${tb_units[i]} | < ${tb_limits[i]} ${tb_units[i]} | yes | $(verdict "${tb_verdicts[i]}") |"
    done
    echo
    echo "app_ms runs: ${app_runs[*]}  "
    echo "first_frame_ms runs: ${ff_runs[*]}"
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
