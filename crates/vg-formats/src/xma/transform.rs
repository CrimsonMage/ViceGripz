//! The inverse MDCT of WMA Pro blocks and the sine windows that overlap
//! them.
//!
//! A block of `n` coefficients gives `n` samples: the middle half of the
//! full inverse MDCT, which holds all of it (the outer quarters are
//! mirror images). The format's transform has the opposite sign of the
//! textbook one, so the middle half is the DCT-IV of the coefficients,
//! reversed; it is computed here with a complex FFT of `n / 2` points.

use std::f64::consts::PI;

/// A complex number, enough for the FFT.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Complex {
    re: f64,
    im: f64,
}

impl Complex {
    fn polar(angle: f64) -> Complex {
        Complex {
            re: angle.cos(),
            im: angle.sin(),
        }
    }

    fn mul(self, other: Complex) -> Complex {
        Complex {
            re: self.re * other.re - self.im * other.im,
            im: self.re * other.im + self.im * other.re,
        }
    }

    fn add(self, other: Complex) -> Complex {
        Complex {
            re: self.re + other.re,
            im: self.im + other.im,
        }
    }

    fn sub(self, other: Complex) -> Complex {
        Complex {
            re: self.re - other.re,
            im: self.im - other.im,
        }
    }
}

/// The inverse transform of one block size.
#[derive(Debug, Clone)]
pub struct InverseMdct {
    /// Coefficients per block.
    size: usize,
    /// Rotations before and after the FFT.
    before: Vec<Complex>,
    after: Vec<Complex>,
    /// The FFT's rotations, `e^(-2 pi i k / (size / 2))`.
    roots: Vec<Complex>,
    /// The FFT's input order (bit-reversed indices).
    order: Vec<usize>,
}

impl InverseMdct {
    /// The transform of blocks of `size` coefficients (a power of two of
    /// at least 4).
    pub fn new(size: usize) -> InverseMdct {
        let half = size / 2;
        let n = size as f64;
        let bits = half.trailing_zeros();
        InverseMdct {
            size,
            before: (0..half)
                .map(|k| Complex::polar(-PI * (4 * k + 1) as f64 / (4.0 * n)))
                .collect(),
            after: (0..half)
                .map(|k| Complex::polar(-PI * k as f64 / n))
                .collect(),
            roots: (0..half / 2)
                .map(|k| Complex::polar(-2.0 * PI * k as f64 / half as f64))
                .collect(),
            order: (0..half)
                .map(|i| {
                    if bits == 0 {
                        0
                    } else {
                        i.reverse_bits() >> (usize::BITS - bits)
                    }
                })
                .collect(),
        }
    }

    /// The DCT-IV of `input`: `out[k] = sum x[n] cos(pi/N (n+1/2)(k+1/2))`.
    fn dct4(&self, input: &[f32]) -> Vec<f64> {
        let size = self.size;
        let half = size / 2;
        let mut data = vec![Complex::default(); half];
        for (n, rotation) in self.before.iter().enumerate() {
            let pair = Complex {
                re: f64::from(input[2 * n]),
                im: f64::from(input[size - 1 - 2 * n]),
            };
            data[self.order[n]] = pair.mul(*rotation);
        }
        self.fft(&mut data);
        let mut out = vec![0.0; size];
        for (k, value) in data.iter().enumerate() {
            let rotated = value.mul(self.after[k]);
            out[2 * k] = rotated.re;
            out[size - 1 - 2 * k] = -rotated.im;
        }
        out
    }

    /// An in-place radix-2 FFT of data already in bit-reversed order.
    fn fft(&self, data: &mut [Complex]) {
        let len = data.len();
        let mut span = 1;
        while span < len {
            let stride = len / (2 * span);
            for group in (0..len).step_by(2 * span) {
                for k in 0..span {
                    let twiddle = self.roots[k * stride];
                    let odd = data[group + k + span].mul(twiddle);
                    let even = data[group + k];
                    data[group + k] = even.add(odd);
                    data[group + k + span] = even.sub(odd);
                }
            }
            span *= 2;
        }
    }

    /// The block's `size` samples from its coefficients, times `scale`.
    pub fn samples(&self, coefficients: &[f32], scale: f64, out: &mut [f32]) {
        let dct = self.dct4(coefficients);
        for (m, sample) in out[..self.size].iter_mut().enumerate() {
            *sample = (dct[self.size - 1 - m] * scale) as f32;
        }
    }
}

/// The rising half of a sine window over `length` samples:
/// `sin((i + 1/2) pi / (2 length))`.
pub fn sine_window(length: usize) -> Vec<f32> {
    (0..length)
        .map(|i| ((i as f64 + 0.5) * PI / (2.0 * length as f64)).sin() as f32)
        .collect()
}

/// Overlaps two blocks over `window.len()` samples: the first half of
/// `samples` is the end of the block before, the second half the start of
/// the block after. Each sample is faded by the window and mixed with its
/// mirror image across the middle, which cancels the transform's aliasing.
pub fn overlap(samples: &mut [f32], window: &[f32]) {
    let length = window.len();
    for k in 0..length / 2 {
        let mirror = length - 1 - k;
        let (before, after) = (samples[k], samples[mirror]);
        let (rising, falling) = (window[k], window[mirror]);
        samples[k] = before * falling - after * rising;
        samples[mirror] = before * rising + after * falling;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The middle half of the format's inverse MDCT by its definition: the
    /// textbook transform, negated.
    fn reference(coefficients: &[f32]) -> Vec<f64> {
        let n = coefficients.len();
        (0..n)
            .map(|m| {
                let t = (m + n / 2) as f64;
                -coefficients
                    .iter()
                    .enumerate()
                    .map(|(k, &x)| {
                        let angle = PI / n as f64 * (t + 0.5 + n as f64 / 2.0) * (k as f64 + 0.5);
                        f64::from(x) * angle.cos()
                    })
                    .sum::<f64>()
            })
            .collect()
    }

    #[test]
    fn the_fast_transform_matches_the_definition() {
        for size in [4, 16, 128, 512] {
            let coefficients: Vec<f32> = (0..size)
                .map(|i| ((i * 37 % 23) as f32 - 11.0) / 7.0)
                .collect();
            let mut fast = vec![0.0; size];
            InverseMdct::new(size).samples(&coefficients, 1.0, &mut fast);
            for (a, b) in fast.iter().zip(reference(&coefficients)) {
                assert!((f64::from(*a) - b).abs() < 1e-3, "size {size}: {a} vs {b}");
            }
        }
    }

    #[test]
    fn the_window_squares_add_to_one() {
        let window = sine_window(64);
        for i in 0..64 {
            let sum = window[i] * window[i] + window[63 - i] * window[63 - i];
            assert!((sum - 1.0).abs() < 1e-6);
        }
    }
}
