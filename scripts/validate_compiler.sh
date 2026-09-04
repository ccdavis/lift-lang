#!/usr/bin/env bash
# Run every program in tests/*.lt through the interpreter and the JIT and
# check that they agree.
#
#   PASS for an ordinary program: both modes exit 0 and print the same stdout
#                                 (and match tests/expected/NAME.out if present).
#   PASS for an error program (name contains "error"): both modes exit with
#                                 the same non-zero status and print the same stdout.
#   Everything else is a FAIL. Identical failures are NOT passes.
#
#   scripts/validate_compiler.sh            # all programs
#   scripts/validate_compiler.sh tests/x.lt # one program
#   UPDATE_EXPECTED=1 scripts/validate_compiler.sh   # (re)write tests/expected from the interpreter
set -u
cd "$(dirname "$0")/.."

cargo build --quiet || { echo "build failed" >&2; exit 1; }
BIN=target/debug/lift-lang
EXPECTED_DIR=tests/expected
TIMEOUT=${TIMEOUT:-10}

FAILED=0; PASSED=0; FAILURES=()
mapfile -t FILES < <(if [ $# -gt 0 ]; then printf '%s\n' "$@"; else ls tests/*.lt; fi)

run_mode() { # $1 = flags, $2 = file ; sets OUT, RC
    OUT=$(timeout "$TIMEOUT" "$BIN" $1 "$2" 2>/dev/null); RC=$?
}

for file in "${FILES[@]}"; do
    name=$(basename "$file" .lt)
    run_mode "" "$file";          interp_out=$OUT; interp_rc=$RC
    run_mode "--compile" "$file"; comp_out=$OUT;   comp_rc=$RC
    expected_file="$EXPECTED_DIR/$name.out"
    reason=""

    if [[ "$name" == *error* ]]; then
        [ "$interp_rc" -eq 0 ] && reason="interpreter exited 0 but this is an error test"
        [ "$interp_rc" -ne "$comp_rc" ] && reason="exit codes differ: interpreter $interp_rc, compiler $comp_rc"
    else
        [ "$interp_rc" -ne 0 ] && reason="interpreter exited $interp_rc"
        [ "$comp_rc" -ne 0 ] && reason="${reason:+$reason; }compiler exited $comp_rc"
    fi
    [ "$interp_out" != "$comp_out" ] && reason="${reason:+$reason; }stdout differs"

    if [ -z "$reason" ] && [ -n "${UPDATE_EXPECTED:-}" ] && [[ "$name" != *error* ]]; then
        mkdir -p "$EXPECTED_DIR"; printf '%s\n' "$interp_out" > "$expected_file"
    fi
    if [ -z "$reason" ] && [ -f "$expected_file" ] && [ "$interp_out" != "$(cat "$expected_file")" ]; then
        reason="stdout differs from $expected_file"
    fi

    if [ -z "$reason" ]; then
        PASSED=$((PASSED + 1))
    else
        FAILED=$((FAILED + 1)); FAILURES+=("$name: $reason")
        echo "FAIL $name: $reason"
        if [ "$interp_out" != "$comp_out" ]; then
            diff <(printf '%s\n' "$interp_out") <(printf '%s\n' "$comp_out") | head -10 | sed 's/^/    /'
        fi
    fi
done

echo "=========================================="
echo "Results: $PASSED passed, $FAILED failed (of ${#FILES[@]})"
echo "=========================================="
[ "$FAILED" -eq 0 ]
