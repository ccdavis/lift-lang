# Mandelbrot set examples and benchmarks

Renderers of the Mandelbrot set as ASCII art, in Lift and in a few other
languages, used as the project's standing benchmark. Every Lift program here
runs under both the interpreter and the JIT and produces the same output.

## Files

### Lift

| File | Shape | Notes |
|---|---|---|
| `mandelbrot_recursive.lt` | 60×30, 50 iterations | escape test and row building by recursion |
| `mandelbrot_iterative.lt` | 60×30, 50 iterations | `while` loops throughout; the program `benchmark_mandelbrot.sh` times |
| `mandelbrot.lt` | 60×30, 50 iterations | `while` loops, with the scale factors written as literals |
| `mandelbrot_large.lt` | 200×100, 100 iterations | 20,000 points, recursive |
| `mandelbrot_bench.lt` | 1000×1000, 500 iterations | `while` loops; the program `benchmark_mandelbrot_500.sh` times |

### Other languages

- `mandelbrot.py`, `mandelbrot_iterative.py`, `mandelbrot_large.py`,
  `mandelbrot_large_iterative.py` — Python counterparts of the small and
  large Lift programs.
- `mandelbrot_iterative.rb` — Ruby, used by `benchmark_mandelbrot.sh`.
- `mandelbrot_bench.py`, `mandelbrot_bench.c`, `mandelbrot_bench.go` —
  1000×1000 counterparts for `benchmark_mandelbrot_500.sh`, which checks that
  all of them print byte-identical output before timing anything.

## Running

```bash
cargo build --release
target/release/lift-lang examples/mandelbrot/mandelbrot_recursive.lt            # interpreter
target/release/lift-lang --compile examples/mandelbrot/mandelbrot_recursive.lt  # JIT
target/release/lift-lang --compile examples/mandelbrot/mandelbrot_large.lt
python3 examples/mandelbrot/mandelbrot_large.py
```

Output is one line per row: `*` for a point in the set, `.` for a point
that escaped (each line is printed as a Lift string, so it appears in single
quotes). The bulbous shape should be visible.

## Benchmarking

```bash
scripts/benchmark_mandelbrot.sh            # Python 3, Ruby, Lift interpreter, Lift JIT (60×30, 5 runs each)
scripts/benchmark_mandelbrot_500.sh [RUNS] # C -O2/-O3, Go, Lift JIT, Lift interpreter, Python 3 (1000×1000, default 5 runs)
```

Both scripts build Lift in release mode first. `benchmark_mandelbrot.sh`
needs `python3` and `ruby`; `benchmark_mandelbrot_500.sh` needs `gcc`, `go`
and `python3`. The per-run progress of `benchmark_mandelbrot.sh` goes to
**stderr** and only the summary table to stdout, so
`scripts/benchmark_mandelbrot.sh 2>/dev/null` prints just the results.
`benchmark_mandelbrot_500.sh` reports the minimum over its runs, which is
more stable than the mean for a microbenchmark, and takes a long time in the
interpreter (tens of seconds per run at 1000×1000).

Tips for timing by hand:

```bash
/usr/bin/time -f "Time: %E (user: %U, sys: %S)" \
  target/release/lift-lang --compile examples/mandelbrot/mandelbrot_large.lt > /dev/null
```

Redirect output to `/dev/null` so I/O does not dominate, and prefer the
large programs; the small ones finish in a few milliseconds under the JIT,
below the resolution of a shell timer.

## Results

The most recent measured results, with the commit and machine they were
taken on, are in [`BENCHMARK_RESULTS.md`](BENCHMARK_RESULTS.md). Older
analyses (the first interpreter-vs-Python comparison, the recursive-vs-
iterative investigation, the interpreter optimisation work) are archived in
[`../../docs/history/`](../../docs/history/README.md).
