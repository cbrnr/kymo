//! Butterworth filters as second-order sections.

use std::f64::consts::{FRAC_PI_8, PI};
use std::ops::{Add, Mul, Sub};

/// A second-order section, `a0` being 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Section {
    pub b: [f64; 3],
    pub a1: f64,
    pub a2: f64,
}

impl Section {
    /// The section with the pole `pole` and its conjugate, and both zeros at 1 (`high`,
    /// blocking a constant) or -1 (blocking the highest frequency), with a gain of 1 at the
    /// other end of the spectrum.
    fn new(pole: Complex, high: bool) -> Section {
        let (a1, a2) = (-2.0 * pole.re, pole.norm_sqr());
        // From the rounded coefficients, so the gain is exact however close the pole is to 1.
        if high {
            let g = (1.0 - a1 + a2) / 4.0;
            Section {
                b: [g, -2.0 * g, g],
                a1,
                a2,
            }
        } else {
            let g = (1.0 + a1 + a2) / 4.0;
            Section {
                b: [g, 2.0 * g, g],
                a1,
                a2,
            }
        }
    }

    /// The squared gain at `angle` (in radians per sample).
    fn gain_sqr(&self, angle: f64) -> f64 {
        let z1 = Complex {
            re: angle.cos(),
            im: -angle.sin(),
        };
        let z2 = z1 * z1;
        let one = Complex::real(1.0);
        let numerator = one * self.b[0] + z1 * self.b[1] + z2 * self.b[2];
        let denominator = one + z1 * self.a1 + z2 * self.a2;
        numerator.norm_sqr() / denominator.norm_sqr()
    }
}

/// The squared gain of `sections` in a row at `angle` (in radians per sample).
pub(super) fn gain_sqr(sections: &[Section], angle: f64) -> f64 {
    sections.iter().map(|s| s.gain_sqr(angle)).product()
}

/// The sections of a Butterworth filter of order 4 (a band-pass has 8 poles, as SciPy's and
/// MNE's), and the largest magnitude of its poles, which sets how long it rings. The cutoffs
/// are shares of the sampling rate, above 0 and below 0.5, at least one of them given.
pub(super) fn butterworth(high_pass: Option<f64>, low_pass: Option<f64>) -> (Vec<Section>, f64) {
    // Angular frequencies of the analog filter that the bilinear transform takes to the
    // cutoffs, for a sampling rate of 1/2.
    let warp = |f: f64| (PI * f).tan();
    // The prototype's poles in the upper half plane.
    let prototype = [FRAC_PI_8, 3.0 * FRAC_PI_8].map(|t| Complex {
        re: -t.sin(),
        im: t.cos(),
    });
    let mut poles = Vec::with_capacity(4);
    let mut center = None;
    match (high_pass.map(warp), low_pass.map(warp)) {
        (Some(high), Some(low)) => {
            let product = high * low;
            for p in prototype {
                let half = p * ((low - high) / 2.0);
                let root = (half * half - Complex::real(product)).sqrt();
                let (plus, minus) = (half + root, half - root);
                let upper = if plus.norm_sqr() >= minus.norm_sqr() {
                    plus
                } else {
                    minus
                };
                // The poles' product is known; their difference would lose the small one's
                // digits in a wide band.
                poles.push((upper.recip() * product, true));
                poles.push((upper, false));
            }
            center = Some(2.0 * product.sqrt().atan());
        }
        (Some(high), None) => poles.extend(prototype.map(|p| (p.recip() * high, true))),
        (None, Some(low)) => poles.extend(prototype.map(|p| (p * low, false))),
        (None, None) => {}
    }
    let mut radius: f64 = 0.0;
    let mut sections: Vec<Section> = poles
        .into_iter()
        .map(|(s, high)| {
            let one = Complex::real(1.0);
            let pole = (one + s) * (one - s).recip();
            radius = radius.max(pole.norm_sqr().sqrt());
            Section::new(pole, high)
        })
        .collect();
    if let Some(center) = center {
        let gain = gain_sqr(&sections, center).sqrt();
        if let Some(first) = sections.first_mut() {
            first.b = first.b.map(|b| b / gain);
        }
    }
    (sections, radius)
}

#[derive(Clone, Copy, Debug)]
struct Complex {
    re: f64,
    im: f64,
}

impl Complex {
    fn real(re: f64) -> Complex {
        Complex { re, im: 0.0 }
    }

    fn norm_sqr(self) -> f64 {
        self.re * self.re + self.im * self.im
    }

    fn recip(self) -> Complex {
        let n = self.norm_sqr();
        Complex {
            re: self.re / n,
            im: -self.im / n,
        }
    }

    fn sqrt(self) -> Complex {
        let (r, angle) = (self.norm_sqr().sqrt().sqrt(), self.im.atan2(self.re) / 2.0);
        Complex {
            re: r * angle.cos(),
            im: r * angle.sin(),
        }
    }
}

impl Add for Complex {
    type Output = Complex;
    fn add(self, o: Complex) -> Complex {
        Complex {
            re: self.re + o.re,
            im: self.im + o.im,
        }
    }
}

impl Sub for Complex {
    type Output = Complex;
    fn sub(self, o: Complex) -> Complex {
        Complex {
            re: self.re - o.re,
            im: self.im - o.im,
        }
    }
}

impl Mul for Complex {
    type Output = Complex;
    fn mul(self, o: Complex) -> Complex {
        Complex {
            re: self.re * o.re - self.im * o.im,
            im: self.re * o.im + self.im * o.re,
        }
    }
}

impl Mul<f64> for Complex {
    type Output = Complex;
    fn mul(self, k: f64) -> Complex {
        Complex {
            re: self.re * k,
            im: self.im * k,
        }
    }
}
