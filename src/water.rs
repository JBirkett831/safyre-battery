//! The water inside the drop: a damped 1-D wave on the surface heights.

pub const COLUMNS: usize = 64;

/// Resting gravity in unit-circle units per s² (the circle is 2 units across,
/// so 10 = 5 drop-diameters/s²). With `TILT_GAIN`, sets how far a drag
/// tilts the surface: slope ≈ −gain × accel / gravity (softly capped), so a
/// steady 30 diameters/s² push tilts it ~16°, 100 about 40°.
const GRAVITY: f32 = 10.0;
/// Effective gravity is clamped to this range of `GRAVITY` (free fall stays
/// slightly heavy; hard upward jerks cannot make waves outrun the sub-step).
const GRAVITY_RANGE: (f32, f32) = (0.1, 4.0);
/// Wave speed² = gravity × DEPTH. At rest c = 5 units/s, so the basic slosh
/// (wavelength 4 units) runs at ~1.25 Hz, like water in a glass.
const DEPTH: f32 = 2.5;
/// Velocity damping per second: the slosh's amplitude halves every ~0.4 s.
const DAMPING: f32 = 3.5;
/// Viscosity: damps short ripples harder than the main slosh.
const VISCOSITY: f32 = 0.05;
/// Steepest tilt the surface will take, in height per unit of width; it is
/// approached softly (tanh), never hit.
const MAX_SLOPE: f32 = 1.2;
/// How strongly a drag tilts the surface. A hand-dragged drop accelerates
/// at tens to hundreds of diameters/s², far past what tilts it fully at
/// real gravity, so the push is scaled down to keep the tilt proportional.
const TILT_GAIN: f32 = 0.05;
/// Farthest a column may stray from the level, and from the circle's centre,
/// so the surface stays near the circle (heights stay within ±1.5).
const MAX_DEVIATION: f32 = 1.2;
const MAX_HEIGHT: f32 = 1.4;
/// Internal step; c·dt/dx stays under 1 even at the strongest gravity.
const SUB_STEP: f32 = 0.002;
/// Longest frame we simulate in full; longer gaps are cut to this.
const MAX_DT: f32 = 0.1;
/// How long a fill change takes to reach its new level.
const GLIDE_SECS: f32 = 2.0;
/// The surface counts as still below these (unit-circle units, and per s).
const STILL_HEIGHT: f32 = 0.004;
const STILL_SPEED: f32 = 0.02;

const DX: f32 = 2.0 / (COLUMNS - 1) as f32;

/// Fraction of the unit circle's area below the flat surface at height `h`.
fn area_below(h: f32) -> f32 {
    let theta = 2.0 * (-h).clamp(-1.0, 1.0).acos();
    (theta - theta.sin()) / (2.0 * std::f32::consts::PI)
}

/// Height (−1 = bottom, 1 = top of the unit circle) of a flat surface with
/// `fill` (0..=1) of the circle's area below it.
pub fn rest_level(fill: f32) -> f32 {
    let fill = fill.clamp(0.0, 1.0);
    if fill <= 0.0 {
        return -1.0;
    }
    if fill >= 1.0 {
        return 1.0;
    }
    let (mut lo, mut hi) = (-1.0f32, 1.0f32);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if area_below(mid) < fill {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.0
}

pub struct Water {
    heights: [f32; COLUMNS],
    velocities: [f32; COLUMNS],
    level: f32,
    /// Fill glide: from `glide_from` to `target_level`, `glide_t` seconds in.
    glide_from: f32,
    target_level: f32,
    glide_t: f32,
}

impl Water {
    /// Water at rest with `fill` (0..=1) of the circle's area.
    pub fn new(fill: f32) -> Self {
        let level = rest_level(fill);
        Self {
            heights: [level; COLUMNS],
            velocities: [0.0; COLUMNS],
            level,
            glide_from: level,
            target_level: level,
            glide_t: GLIDE_SECS,
        }
    }

    /// Change the fill; the level glides there over `GLIDE_SECS`.
    pub fn set_fill(&mut self, fill: f32) {
        let target = rest_level(fill);
        if target != self.target_level {
            self.glide_from = self.level;
            self.target_level = target;
            self.glide_t = 0.0;
        }
    }

    /// Advance `dt` seconds with the drop accelerating at `accel`
    /// (drop-diameters/s², screen axes: +x right, +y down).
    pub fn step(&mut self, dt: f32, accel: (f32, f32)) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, MAX_DT)
        } else {
            0.0
        };
        let (ax, ay) = (finite_or_zero(accel.0), finite_or_zero(accel.1));
        // Unit circle is 2 units per diameter. Accelerating up (ay < 0) presses
        // the water down harder; accelerating down lightens it.
        let gravity =
            (GRAVITY - 2.0 * ay).clamp(GRAVITY * GRAVITY_RANGE.0, GRAVITY * GRAVITY_RANGE.1);
        // The water lags: accelerating right piles it up on the left.
        // Softly capped, so a harder drag still tilts it further.
        let slope = MAX_SLOPE * (-2.0 * TILT_GAIN * ax / gravity / MAX_SLOPE).tanh();
        let c2 = gravity * DEPTH;
        let n = (dt / SUB_STEP).ceil() as usize;
        if n == 0 {
            return;
        }
        let h = dt / n as f32;
        for _ in 0..n {
            self.advance_level(h);
            self.sub_step(h, c2, slope);
        }
    }

    fn advance_level(&mut self, h: f32) {
        if self.glide_t >= GLIDE_SECS {
            self.level = self.target_level;
            return;
        }
        self.glide_t = (self.glide_t + h).min(GLIDE_SECS);
        let s = self.glide_t / GLIDE_SECS;
        let ease = s * s * (3.0 - 2.0 * s);
        self.level = self.glide_from + (self.target_level - self.glide_from) * ease;
    }

    fn sub_step(&mut self, h: f32, c2: f32, slope: f32) {
        // Reflecting walls whose resting surface has `slope`.
        let ghost = |hs: &[f32; COLUMNS], i: isize| -> f32 {
            if i < 0 {
                hs[0] - slope * DX
            } else if i >= COLUMNS as isize {
                hs[COLUMNS - 1] + slope * DX
            } else {
                hs[i as usize]
            }
        };
        let lap = |hs: &[f32; COLUMNS], i: usize| -> f32 {
            let i = i as isize;
            (ghost(hs, i - 1) + ghost(hs, i + 1) - 2.0 * hs[i as usize]) / (DX * DX)
        };
        let lap_v = |vs: &[f32; COLUMNS], i: usize| -> f32 {
            let l = vs[i.saturating_sub(1)];
            let r = vs[(i + 1).min(COLUMNS - 1)];
            (l + r - 2.0 * vs[i]) / (DX * DX)
        };
        let old_v = self.velocities;
        for i in 0..COLUMNS {
            let a = c2 * lap(&self.heights, i) - DAMPING * old_v[i] + VISCOSITY * lap_v(&old_v, i);
            self.velocities[i] += a * h;
        }
        for (hgt, v) in self.heights.iter_mut().zip(&self.velocities) {
            *hgt += v * h;
        }
        // Keep the volume, then keep the surface near the circle.
        self.recentre();
        let level = self.level;
        let max_dev = MAX_DEVIATION.min(MAX_HEIGHT - level.abs());
        for (hgt, v) in self.heights.iter_mut().zip(self.velocities.iter_mut()) {
            let d = *hgt - level;
            if d.abs() > max_dev {
                *hgt = level + d.clamp(-max_dev, max_dev);
                *v = 0.0;
            }
        }
        self.recentre();
    }

    fn recentre(&mut self) {
        let mean = self.heights.iter().sum::<f32>() / COLUMNS as f32;
        let shift = self.level - mean;
        for hgt in &mut self.heights {
            *hgt += shift;
        }
    }

    /// Surface heights, column 0 at the left edge (x = −1), the last at x = 1.
    pub fn heights(&self) -> &[f32; COLUMNS] {
        &self.heights
    }

    /// True when the surface is visually still and the level has arrived.
    pub fn settled(&self) -> bool {
        self.glide_t >= GLIDE_SECS
            && self.level == self.target_level
            && self
                .heights
                .iter()
                .all(|h| (h - self.level).abs() < STILL_HEIGHT)
            && self.velocities.iter().all(|v| v.abs() < STILL_SPEED)
    }
}

fn finite_or_zero(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mean(w: &Water) -> f32 {
        w.heights().iter().sum::<f32>() / COLUMNS as f32
    }

    #[test]
    fn rest_level_ends_and_middle() {
        assert_eq!(rest_level(0.0), -1.0);
        assert_eq!(rest_level(1.0), 1.0);
        assert!(rest_level(0.5).abs() < 1e-4, "{}", rest_level(0.5));
    }

    #[test]
    fn rest_level_is_monotonic() {
        let mut prev = rest_level(0.0);
        for i in 1..=100 {
            let h = rest_level(i as f32 / 100.0);
            assert!(h > prev, "{i}: {h} <= {prev}");
            prev = h;
        }
    }

    #[test]
    fn rest_level_holds_the_area() {
        let a = area_below(rest_level(0.3));
        assert!((a - 0.3).abs() < 1e-4, "{a}");
    }

    #[test]
    fn fresh_water_is_settled() {
        assert!(Water::new(0.58).settled());
    }

    #[test]
    fn sloshes_and_settles_keeping_volume() {
        let mut w = Water::new(0.58);
        let level = rest_level(0.58);
        for _ in 0..10 {
            w.step(0.016, (5.0, 0.0));
            assert!((mean(&w) - level).abs() < 1e-4, "{}", mean(&w));
        }
        let h = w.heights();
        assert!(h[0] > h[COLUMNS - 1], "{} <= {}", h[0], h[COLUMNS - 1]);
        assert!(!w.settled());
        for _ in 0..250 {
            w.step(0.016, (0.0, 0.0));
            assert!((mean(&w) - level).abs() < 1e-4, "{}", mean(&w));
        }
        assert!(w.settled());
    }

    #[test]
    fn set_fill_glides() {
        let mut w = Water::new(0.58);
        let (from, to) = (rest_level(0.58), rest_level(0.2));
        w.set_fill(0.2);
        for _ in 0..62 {
            w.step(0.016, (0.0, 0.0));
        }
        let m = mean(&w);
        assert!(m < from && m > to, "{m} not between {from} and {to}");
        for _ in 0..94 {
            w.step(0.016, (0.0, 0.0));
        }
        assert!((mean(&w) - to).abs() < 1e-3, "{} vs {to}", mean(&w));
        assert!(w.settled());
    }

    #[test]
    fn stays_bounded_under_random_shaking() {
        for fill in [0.58, 0.02, 0.98] {
            shake(fill);
        }
    }

    fn shake(fill: f32) {
        let mut w = Water::new(fill);
        let mut seed: u32 = 12345;
        let mut rnd = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 100.0 - 50.0
        };
        for i in 0..625 {
            // Mix frame times, up to 50 ms.
            let dt = if i % 5 == 0 { 0.05 } else { 0.016 };
            w.step(dt, (rnd(), rnd()));
            for &h in w.heights() {
                assert!(h.is_finite() && h.abs() <= 1.5, "{fill} step {i}: {h}");
            }
        }
    }
}
