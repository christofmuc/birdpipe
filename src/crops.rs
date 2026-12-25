use crate::detect::{Hit, MASK, Rect};
use image::{Rgb, RgbImage};

// Center a square on the bird, shifting it inside the frame where possible.
// Use neutral padding on the shorter axis to avoid BioCLIP cropping off wings.
pub fn crop_rect(b: Rect, (w, h): (u32, u32), context: bool) -> Rect {
    let span = b.width().max(b.height());
    let size = if context {
        span * 5
    } else {
        // Small detections often cover just the torso of a flying bird.
        span + 2 * (span / 4).max(24.min(span / 2))
    };
    let start = |l: u32, r: u32, limit: u32| {
        ((l + r) / 2)
            .saturating_sub(size / 2)
            .min(limit.saturating_sub(size))
    };
    let x = start(b.0, b.2, w);
    let y = start(b.1, b.3, h);
    Rect(x, y, (x + size).min(w), (y + size).min(h))
}

pub fn alpha(hit: &Hit, x: u32, y: u32) -> f32 {
    let b = hit.bounds;
    let Some(mask) = &hit.mask else { return 0. };
    if x < b.0 || x >= b.2 || y < b.1 || y >= b.3 {
        return 0.;
    }
    let index = |offset: u32, span: u32| {
        ((offset as f32 + 0.5) * MASK as f32 / span as f32 - 0.5).clamp(0., (MASK - 1) as f32)
    };
    let u = index(x - b.0, b.width());
    let v = index(y - b.1, b.height());
    let left = u.floor() as usize;
    let right = u.ceil() as usize;
    let row = |i: usize| {
        mask[i * MASK + left] as f32 * (1. - u.fract()) + mask[i * MASK + right] as f32 * u.fract()
    };
    (row(v.floor() as usize) * (1. - v.fract()) + row(v.ceil() as usize) * v.fract()) / 255.
}

pub fn square(img: &RgbImage, area: Rect, subject: Option<&Hit>) -> RgbImage {
    let side = area.width().max(area.height());
    let dx = (side - area.width()) / 2;
    let dy = (side - area.height()) / 2;
    let mut out = RgbImage::from_pixel(side, side, Rgb([123, 116, 104]));
    for y in area.1..area.3 {
        for x in area.0..area.2 {
            let mut p = *img.get_pixel(x, y);
            if let Some(hit) = subject {
                // Retain background texture and uncertain flight feathers.
                let a = 0.35 + 0.65 * alpha(hit, x, y);
                for c in &mut p.0 {
                    *c = (*c as f32 * a + 128. * (1. - a)).round() as u8;
                }
            }
            out.put_pixel(dx + x - area.0, dy + y - area.1, p);
        }
    }
    out
}

pub fn shadow(mut rgb: RgbImage) -> (RgbImage, f32) {
    let mut histogram = [0u32; 256];
    for p in rgb.pixels() {
        let [r, g, b] = p.0.map(u32::from);
        histogram[((299 * r + 587 * g + 114 * b + 500) / 1000) as usize] += 1;
    }
    let quantile = |percent: u64| {
        let target = rgb.width() as u64 * rgb.height() as u64 * percent / 100;
        let mut sum = 0;
        for (i, &n) in histogram.iter().enumerate() {
            sum += n as u64;
            if sum > target {
                return i as f32 / 255.;
            }
        }
        1.
    };
    let mut gamma = (0.48f32.ln() / quantile(50).clamp(0.01, 0.99).ln()).clamp(0.4, 1.);
    if quantile(10) < 0.3 {
        gamma = gamma.min(0.65);
    }
    if gamma < 1. {
        let lut: [u8; 256] =
            std::array::from_fn(|i| (255. * (i as f32 / 255.).powf(gamma)).round() as u8);
        for p in rgb.as_mut() {
            *p = lut[*p as usize];
        }
    }
    (rgb, gamma)
}

#[test]
fn edge_crop_keeps_entire_wingspan() {
    let img = RgbImage::from_pixel(100, 50, Rgb([0, 0, 0]));
    let area = crop_rect(Rect(5, 20, 100, 30), img.dimensions(), false);
    assert_eq!(area, Rect(0, 0, 100, 50));
    let result = square(&img, area, None);
    assert_eq!(result.dimensions(), (100, 100));
    assert_eq!(result.get_pixel(99, 50), &Rgb([0, 0, 0]));
}

#[test]
fn mask_stays_in_box_and_shadow_lifts_dark_pixels() {
    let hit = Hit {
        bounds: Rect(1, 1, 3, 3),
        mask: Some(vec![255; MASK * MASK]),
        tile: Rect(0, 0, 4, 4),
        score: 1.,
    };
    let img = RgbImage::from_pixel(4, 4, Rgb([10; 3]));
    let masked = square(&img, hit.tile, Some(&hit));
    assert_eq!(masked.get_pixel(1, 1), img.get_pixel(1, 1));
    assert!(masked.get_pixel(3, 3)[0] > 10);
    assert!(shadow(img).0.get_pixel(1, 1)[0] > 10);
}
