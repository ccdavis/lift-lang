// Mandelbrot benchmark - iterative
// Resolution: 1000x1000, max_iter: 500
// Output format matches mandelbrot_bench.lt byte-for-byte:
//   each row is "'<width chars>' \n", then a trailing "0\n".
package main

import (
	"bufio"
	"fmt"
	"os"
)

const (
	width   = 1000
	height  = 1000
	maxIter = 500
)

func inMandelbrot(cx, cy float64, maxIter int) bool {
	zx, zy := 0.0, 0.0
	for iter := 0; iter < maxIter; iter++ {
		zx2 := zx * zx
		zy2 := zy * zy
		if zx2+zy2 > 4.0 {
			return false
		}
		newZy := 2.0*zx*zy + cy
		zx = zx2 - zy2 + cx
		zy = newZy
	}
	return true
}

func main() {
	const xMin, xMax = -2.0, 1.0
	const yMin, yMax = -1.5, 1.5
	dx := (xMax - xMin) / width
	dy := (yMax - yMin) / height

	w := bufio.NewWriter(os.Stdout)
	defer w.Flush()

	line := make([]byte, width)
	for row := 0; row < height; row++ {
		cy := yMin + float64(row)*dy
		for col := 0; col < width; col++ {
			cx := xMin + float64(col)*dx
			if inMandelbrot(cx, cy, maxIter) {
				line[col] = '*'
			} else {
				line[col] = '.'
			}
		}
		fmt.Fprintf(w, "'%s' \n", line)
	}
	fmt.Fprintln(w, "0")
}
