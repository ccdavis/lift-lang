/* Mandelbrot benchmark - iterative
 * Resolution: 1000x1000, max_iter: 500
 * Output format matches mandelbrot_bench.lt byte-for-byte:
 *   each row is "'<WIDTH chars>' \n", then a trailing "0\n".
 */
#include <stdio.h>
#include <stdbool.h>

#define WIDTH    1000
#define HEIGHT   1000
#define MAX_ITER 500

static bool in_mandelbrot(double cx, double cy, int max_iter) {
    double zx = 0.0, zy = 0.0;
    for (int iter = 0; iter < max_iter; iter++) {
        double zx2 = zx * zx;
        double zy2 = zy * zy;
        if (zx2 + zy2 > 4.0) {
            return false;
        }
        double new_zy = 2.0 * zx * zy + cy;
        zx = zx2 - zy2 + cx;
        zy = new_zy;
    }
    return true;
}

int main(void) {
    const double x_min = -2.0, x_max = 1.0;
    const double y_min = -1.5, y_max = 1.5;
    const double dx = (x_max - x_min) / WIDTH;
    const double dy = (y_max - y_min) / HEIGHT;

    char line[WIDTH + 1];
    line[WIDTH] = '\0';

    for (int row = 0; row < HEIGHT; row++) {
        double cy = y_min + row * dy;
        for (int col = 0; col < WIDTH; col++) {
            double cx = x_min + col * dx;
            line[col] = in_mandelbrot(cx, cy, MAX_ITER) ? '*' : '.';
        }
        printf("'%s' \n", line);
    }
    printf("0\n");
    return 0;
}
