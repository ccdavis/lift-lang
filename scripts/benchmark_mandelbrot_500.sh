#!/bin/bash
# Mandelbrot benchmark at 1000x1000, 500 iterations.
# Compares: C (gcc -O2/-O3), Go, Lift JIT, Lift Interpreter, Python 3.
#
# All implementations produce byte-identical output (verified before timing).
#
# Usage: ./scripts/benchmark_mandelbrot_500.sh [RUNS]
#   RUNS defaults to 5.

set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
BENCH_DIR="$PROJECT_ROOT/examples/mandelbrot"
RUNS="${1:-5}"

# ---- Tool checks --------------------------------------------------------------
need() {
    command -v "$1" >/dev/null 2>&1 || { echo "Missing required tool: $1" >&2; exit 1; }
}
need gcc
need go
need python3
need cargo

# ---- Build everything --------------------------------------------------------
echo "Building..."
( cd "$PROJECT_ROOT" && cargo build --release --quiet 2>/dev/null )
LIFT_BIN="$PROJECT_ROOT/target/release/lift-lang"

gcc -O2 -o "$BENCH_DIR/mandelbrot_bench_c_O2" "$BENCH_DIR/mandelbrot_bench.c" -lm
gcc -O3 -o "$BENCH_DIR/mandelbrot_bench_c_O3" "$BENCH_DIR/mandelbrot_bench.c" -lm
( cd "$BENCH_DIR" && go build -o mandelbrot_bench_go mandelbrot_bench.go )

LIFT_LT="$BENCH_DIR/mandelbrot_bench.lt"
PY_FILE="$BENCH_DIR/mandelbrot_bench.py"
C_O2="$BENCH_DIR/mandelbrot_bench_c_O2"
C_O3="$BENCH_DIR/mandelbrot_bench_c_O3"
GO_BIN="$BENCH_DIR/mandelbrot_bench_go"

# ---- Output equality check ---------------------------------------------------
echo "Verifying byte-identical output..."
REF=$(mktemp)
"$C_O3" > "$REF"
declare -a check_labels=("Go" "Python" "Lift JIT" "Lift Interp")
declare -a check_cmds=(
    "$GO_BIN"
    "python3 $PY_FILE"
    "$LIFT_BIN --compile $LIFT_LT"
    "$LIFT_BIN $LIFT_LT"
)
for i in "${!check_labels[@]}"; do
    out=$(mktemp)
    eval "${check_cmds[$i]}" > "$out"
    if ! diff -q "$REF" "$out" >/dev/null; then
        echo "  ✗ ${check_labels[$i]} output differs from C reference"
        diff "$REF" "$out" | head -5
        rm -f "$out" "$REF"
        exit 1
    fi
    rm -f "$out"
    echo "  ✓ ${check_labels[$i]} matches"
done
rm -f "$REF"
echo

# ---- Timing ------------------------------------------------------------------
# Use `date +%s%N` for nanosecond precision (good to ~1ms in practice).
# Take the minimum across RUNS — minimum is more stable than mean for
# microbenchmarks (any noise only inflates the time, never deflates).
#
# bench_one <command...> -> echoes elapsed milliseconds (integer)
bench_one() {
    local start end
    start=$(date +%s%N)
    "$@" >/dev/null
    end=$(date +%s%N)
    echo $(( (end - start) / 1000000 ))
}

# Aligned arrays so we can iterate later without quoting headaches.
declare -a labels=("C -O2" "C -O3" "Go" "Lift JIT" "Lift Interp" "Python 3")
declare -a cmds=(
    "$C_O2"
    "$C_O3"
    "$GO_BIN"
    "$LIFT_BIN --compile $LIFT_LT"
    "$LIFT_BIN $LIFT_LT"
    "python3 $PY_FILE"
)
declare -a min_ms

echo "Running $RUNS timed runs each (output → /dev/null) ..."
echo

for i in "${!labels[@]}"; do
    label="${labels[$i]}"
    cmd="${cmds[$i]}"
    min=""
    runs=()
    for r in $(seq 1 "$RUNS"); do
        # shellcheck disable=SC2086
        t=$(bench_one $cmd)
        runs+=("$t")
        if [ -z "$min" ] || [ "$t" -lt "$min" ]; then min="$t"; fi
    done
    min_ms+=("$min")
    printf "  %-15s min=%6d ms    runs=[%s]\n" "$label" "$min" "${runs[*]}"
done

# ---- Summary -----------------------------------------------------------------
echo
echo "==============================================="
echo "Summary (1000x1000, 500 iter, min of $RUNS runs)"
echo "==============================================="
ref="${min_ms[1]}"  # C -O3 index
printf "  %-15s %12s %12s\n" "Implementation" "Time (ms)" "vs C -O3"
printf "  %-15s %12s %12s\n" "---------------" "------------" "------------"
for i in "${!labels[@]}"; do
    t="${min_ms[$i]}"
    if [ "$ref" -gt 0 ]; then
        ratio=$(awk -v a="$t" -v b="$ref" 'BEGIN{ printf "%.2fx", a/b }')
    else
        ratio="n/a"
    fi
    printf "  %-15s %12d %12s\n" "${labels[$i]}" "$t" "$ratio"
done
echo
