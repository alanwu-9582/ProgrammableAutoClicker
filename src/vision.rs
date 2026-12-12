//! Finding a template image on screen (normalized cross-correlation, the
//! same score as OpenCV's TM_CCOEFF_NORMED, computed with FFTs) and
//! measuring how much of a region changed.

use crate::i18n::fmt;
use crate::targets;
use image::{GrayImage, RgbImage, imageops};
use rustfft::{FftPlanner, num_complex::Complex32};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Match {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub confidence: f32,
}

impl Match {
    pub fn center(&self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }
}

/// One channel as floats, row-major.
struct Plane {
    w: usize,
    h: usize,
    data: Vec<f32>,
}

fn planes(image: &RgbImage, grayscale: bool) -> Vec<Plane> {
    let (w, h) = (image.width() as usize, image.height() as usize);
    if grayscale {
        let gray = imageops::grayscale(image);
        return vec![Plane { w, h, data: gray.as_raw().iter().map(|v| *v as f32).collect() }];
    }
    (0..3).map(|c| Plane { w, h, data: image.as_raw().chunks_exact(3).map(|p| p[c] as f32).collect() }).collect()
}

fn fft2d(data: &mut [Complex32], w: usize, h: usize, inverse: bool, planner: &mut FftPlanner<f32>) {
    let rows = if inverse { planner.plan_fft_inverse(w) } else { planner.plan_fft_forward(w) };
    for row in data.chunks_exact_mut(w) {
        rows.process(row);
    }
    let cols = if inverse { planner.plan_fft_inverse(h) } else { planner.plan_fft_forward(h) };
    let mut column = vec![Complex32::default(); h];
    for x in 0..w {
        for y in 0..h {
            column[y] = data[y * w + x];
        }
        cols.process(&mut column);
        for y in 0..h {
            data[y * w + x] = column[y];
        }
    }
}

/// Integral image of `values` (and of their squares), (w+1)×(h+1).
fn integrals(plane: &Plane) -> (Vec<f64>, Vec<f64>) {
    let (w, h) = (plane.w, plane.h);
    let mut sum = vec![0f64; (w + 1) * (h + 1)];
    let mut sq = vec![0f64; (w + 1) * (h + 1)];
    for y in 0..h {
        let (mut row, mut row_sq) = (0f64, 0f64);
        for x in 0..w {
            let v = plane.data[y * w + x] as f64;
            row += v;
            row_sq += v * v;
            sum[(y + 1) * (w + 1) + x + 1] = sum[y * (w + 1) + x + 1] + row;
            sq[(y + 1) * (w + 1) + x + 1] = sq[y * (w + 1) + x + 1] + row_sq;
        }
    }
    (sum, sq)
}

/// TM_CCOEFF_NORMED score map, (W-tw+1)×(H-th+1); channels are summed
/// before normalising, as OpenCV does for colour images.
fn score_map(haystack: &[Plane], template: &[Plane]) -> Option<(Vec<f32>, usize, usize)> {
    let (w, h) = (haystack[0].w, haystack[0].h);
    let (tw, th) = (template[0].w, template[0].h);
    if tw > w || th > h || tw == 0 || th == 0 {
        return None;
    }
    let (rw, rh) = (w - tw + 1, h - th + 1);
    let n = (tw * th) as f64;
    let mut planner = FftPlanner::new();
    let mut numerator = vec![0f64; rw * rh];
    let mut window_var = vec![0f64; rw * rh];
    let mut template_var = 0f64;
    for (image, tpl) in haystack.iter().zip(template) {
        let mean = tpl.data.iter().map(|v| *v as f64).sum::<f64>() / n;
        template_var += tpl.data.iter().map(|v| (*v as f64 - mean).powi(2)).sum::<f64>();
        // correlation of the image with the zero-mean template, via FFT
        let mut a: Vec<Complex32> = image.data.iter().map(|v| Complex32::new(*v, 0.0)).collect();
        let mut b = vec![Complex32::default(); w * h];
        for y in 0..th {
            for x in 0..tw {
                b[y * w + x] = Complex32::new(tpl.data[y * tw + x] - mean as f32, 0.0);
            }
        }
        fft2d(&mut a, w, h, false, &mut planner);
        fft2d(&mut b, w, h, false, &mut planner);
        for (x, y) in a.iter_mut().zip(&b) {
            *x *= y.conj();
        }
        fft2d(&mut a, w, h, true, &mut planner);
        let scale = 1.0 / (w * h) as f64;
        let (sum, sq) = integrals(image);
        for y in 0..rh {
            for x in 0..rw {
                numerator[y * rw + x] += a[y * w + x].re as f64 * scale;
                let area = |t: &Vec<f64>| {
                    t[(y + th) * (w + 1) + x + tw] - t[y * (w + 1) + x + tw] - t[(y + th) * (w + 1) + x] + t[y * (w + 1) + x]
                };
                let s = area(&sum);
                window_var[y * rw + x] += (area(&sq) - s * s / n).max(0.0);
            }
        }
    }
    let scores = numerator
        .iter()
        .zip(&window_var)
        .map(|(num, var)| {
            let denominator = (var * template_var).sqrt();
            if denominator > 1e-3 * n { (num / denominator).clamp(-1.0, 1.0) as f32 } else { 0.0 }
        })
        .collect();
    Some((scores, rw, rh))
}

pub struct Matcher {
    pub threshold: f32,
    pub region: Value,
    grayscale: bool,
    /// the template at each scale tried
    templates: Vec<RgbImage>,
    pub error: Option<String>,
    /// why the search area could not be captured (window gone ...)
    pub area_error: String,
}

pub fn load_image(path: &str) -> Result<RgbImage, String> {
    if path.is_empty() {
        return Err(crate::i18n::tr("No detect source set."));
    }
    if !std::path::Path::new(path).exists() {
        return Err(fmt("Detect source not found: %s", &[&path]));
    }
    image::open(path).map(|i| i.to_rgb8()).map_err(|_| fmt("Could not read image: %s", &[&path]))
}

impl Matcher {
    pub fn new(path: &str, threshold: f32, region: &Value, grayscale: bool, multi_scale: bool) -> Matcher {
        let mut matcher = Matcher {
            threshold,
            region: targets::normalize(region),
            grayscale,
            templates: vec![],
            error: None,
            area_error: String::new(),
        };
        match load_image(path) {
            Ok(template) => {
                let scales: &[f32] = if multi_scale { &[0.9, 1.0, 1.1] } else { &[1.0] };
                for scale in scales {
                    if *scale == 1.0 {
                        matcher.templates.push(template.clone());
                    } else {
                        let w = ((template.width() as f32 * scale) as u32).max(1);
                        let h = ((template.height() as f32 * scale) as u32).max(1);
                        matcher.templates.push(imageops::resize(&template, w, h, imageops::FilterType::Triangle));
                    }
                }
            }
            Err(message) => matcher.error = Some(message),
        }
        matcher
    }

    pub fn ready(&self) -> bool {
        !self.templates.is_empty()
    }

    /// Best hit in a picture whose top-left is at `(ox, oy)` on the desktop,
    /// whatever its score.
    pub fn best_in(&self, haystack: &RgbImage, ox: i32, oy: i32) -> Option<Match> {
        let hay = planes(haystack, self.grayscale);
        let mut best: Option<Match> = None;
        for template in &self.templates {
            let Some((scores, rw, _)) = score_map(&hay, &planes(template, self.grayscale)) else { continue };
            let (index, score) = scores
                .iter()
                .enumerate()
                .fold((0, f32::MIN), |acc, (i, s)| if *s > acc.1 { (i, *s) } else { acc });
            if best.is_none_or(|b| score > b.confidence) {
                best = Some(Match {
                    x: (index % rw) as i32 + ox,
                    y: (index / rw) as i32 + oy,
                    width: template.width() as i32,
                    height: template.height() as i32,
                    confidence: score,
                });
            }
        }
        best
    }

    /// Grab the search area and look; `None` below the threshold.
    pub fn find(&mut self) -> Option<Match> {
        self.probe().filter(|m| m.confidence >= self.threshold)
    }

    /// Like `find`, but returns the best score seen even below the threshold.
    pub fn probe(&mut self) -> Option<Match> {
        if !self.ready() {
            return None;
        }
        match targets::capture(&self.region) {
            Ok((image, x, y)) => {
                self.area_error.clear();
                self.best_in(&image, x, y)
            }
            Err(message) => {
                self.area_error = message;
                None
            }
        }
    }
}

// ---------------------------------------------------------------------------
// screen change
// ---------------------------------------------------------------------------

/// Grey levels (0-255) a pixel must move before it counts as changed.
const PIXEL_TOLERANCE: i16 = 24;
/// Frames are shrunk to at most this many pixels on the long side.
const MAX_SIDE: u32 = 480;

fn prepare(image: &RgbImage) -> GrayImage {
    let mut gray = imageops::grayscale(image);
    let longest = gray.width().max(gray.height());
    if longest > MAX_SIDE {
        let factor = MAX_SIDE as f32 / longest as f32;
        let w = ((gray.width() as f32 * factor) as u32).max(1);
        let h = ((gray.height() as f32 * factor) as u32).max(1);
        gray = imageops::resize(&gray, w, h, imageops::FilterType::Triangle);
    }
    imageops::blur(&gray, 0.8)
}

/// Fraction (0..1) of pixels that changed between two prepared frames.
fn difference(before: &GrayImage, after: &GrayImage) -> f32 {
    if before.dimensions() != after.dimensions() {
        return 1.0;
    }
    let changed = before
        .as_raw()
        .iter()
        .zip(after.as_raw())
        .filter(|(a, b)| (**a as i16 - **b as i16).abs() > PIXEL_TOLERANCE)
        .count();
    changed as f32 / before.as_raw().len().max(1) as f32
}

/// Compares a capture target against a remembered baseline.
pub struct ChangeDetector {
    pub target: Value,
    pub threshold: f32,
    baseline: Option<GrayImage>,
    pub last_amount: f32,
    pub error: String,
    reported: String,
}

impl ChangeDetector {
    pub fn new(target: &Value, threshold: f32) -> Self {
        ChangeDetector {
            target: targets::normalize(target),
            threshold: threshold.max(0.0005),
            baseline: None,
            last_amount: 0.0,
            error: String::new(),
            reported: String::new(),
        }
    }

    /// The current error, but only the first time it is seen.
    pub fn take_error(&mut self) -> Option<String> {
        if self.error.is_empty() {
            self.reported.clear();
            return None;
        }
        if self.error != self.reported {
            self.reported = self.error.clone();
            return Some(self.error.clone());
        }
        None
    }

    fn sample(&mut self) -> Option<GrayImage> {
        match targets::capture(&self.target) {
            Ok((image, _, _)) => {
                self.error.clear();
                Some(prepare(&image))
            }
            Err(message) => {
                self.error = message;
                None
            }
        }
    }

    /// Take the current screen as the new "unchanged" picture.
    pub fn reset(&mut self) {
        self.baseline = self.sample();
    }

    /// How much changed since the baseline (0..1); takes one if missing.
    pub fn measure(&mut self) -> f32 {
        let Some(current) = self.sample() else {
            self.last_amount = 0.0;
            return 0.0;
        };
        match &self.baseline {
            Some(base) if base.dimensions() == current.dimensions() => {
                self.last_amount = difference(base, &current);
            }
            _ => {
                // first look, or the window was resized: start over from here
                self.baseline = Some(current);
                self.last_amount = 0.0;
            }
        }
        self.last_amount
    }

    pub fn changed(&mut self) -> bool {
        self.measure() >= self.threshold
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(w: u32, h: u32, seed: u32) -> RgbImage {
        let mut state = seed;
        RgbImage::from_fn(w, h, |_, _| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let v = (state >> 16) as u8;
            image::Rgb([v, v.wrapping_mul(3), v.wrapping_add(40)])
        })
    }

    #[test]
    fn finds_template() {
        let hay = noise(120, 90, 7);
        let template = imageops::crop_imm(&hay, 37, 21, 20, 15).to_image();
        for grayscale in [true, false] {
            let matcher = Matcher {
                threshold: 0.9,
                region: serde_json::json!([]),
                grayscale,
                templates: vec![template.clone()],
                error: None,
                area_error: String::new(),
            };
            let hit = matcher.best_in(&hay, 100, 200).unwrap();
            assert_eq!((hit.x, hit.y), (137, 221));
            assert!(hit.confidence > 0.99, "{}", hit.confidence);
        }
    }

    #[test]
    fn measures_change() {
        let a = prepare(&noise(64, 64, 1));
        assert_eq!(difference(&a, &a), 0.0);
        let b = prepare(&noise(64, 64, 2));
        assert!(difference(&a, &b) > 0.3);
    }
}
