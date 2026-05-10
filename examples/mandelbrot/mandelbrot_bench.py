#!/usr/bin/env python3
"""Mandelbrot benchmark - iterative.
Resolution: 200x100, max_iter: 500.
Output format matches mandelbrot_bench.lt byte-for-byte:
each row is "'<200 chars>' \\n", then a trailing "0\\n".
"""
import sys

WIDTH = 200
HEIGHT = 100
MAX_ITER = 500


def in_mandelbrot(cx, cy, max_iter):
    zx = 0.0
    zy = 0.0
    for _ in range(max_iter):
        zx2 = zx * zx
        zy2 = zy * zy
        if zx2 + zy2 > 4.0:
            return False
        new_zy = 2.0 * zx * zy + cy
        zx = zx2 - zy2 + cx
        zy = new_zy
    return True


def main():
    x_min, x_max = -2.5, 1.0
    y_min, y_max = -1.0, 1.0
    dx = (x_max - x_min) / WIDTH
    dy = (y_max - y_min) / HEIGHT

    out = sys.stdout
    write = out.write
    for row in range(HEIGHT):
        cy = y_min + row * dy
        line = []
        append = line.append
        for col in range(WIDTH):
            cx = x_min + col * dx
            append('*' if in_mandelbrot(cx, cy, MAX_ITER) else '.')
        write("'" + "".join(line) + "' \n")
    write("0\n")


if __name__ == "__main__":
    main()
