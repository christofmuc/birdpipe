use crate::{crops, detect::Hit};
use image::{Rgb, RgbImage, imageops};

pub fn preview(img: &RgbImage) -> RgbImage {
    let (w, h) = img.dimensions();
    let scale = (1280. / w.max(h) as f32).min(1.);
    imageops::thumbnail(
        img,
        (w as f32 * scale).round().max(1.) as u32,
        (h as f32 * scale).round().max(1.) as u32,
    )
}

pub fn draw(out: &mut RgbImage, (w, h): (u32, u32), hit: &Hit, id: usize, partial: bool) {
    let b = hit.bounds;
    let color = if partial {
        Rgb([255, 90, 30])
    } else if b.clipped(w, h) {
        Rgb([255, 209, 35])
    } else {
        Rgb([42, 255, 190])
    };
    let (ow, oh) = out.dimensions();
    let sx = ow as f32 / w as f32;
    let sy = oh as f32 / h as f32;
    let x0 = (b.0 as f32 * sx) as u32;
    let y0 = (b.1 as f32 * sy) as u32;
    let x1 = ((b.2 as f32 * sx).ceil() as u32).min(ow);
    let y1 = ((b.3 as f32 * sy).ceil() as u32).min(oh);
    for y in y0..y1 {
        for x in x0..x1 {
            let p = out.get_pixel_mut(x, y);
            if x == x0 || x + 1 == x1 || y == y0 || y + 1 == y1 {
                *p = color;
            } else {
                let a = 0.32 * crops::alpha(hit, (x as f32 / sx) as u32, (y as f32 / sy) as u32);
                for i in 0..3 {
                    p[i] = (p[i] as f32 * (1. - a) + color[i] as f32 * a) as u8;
                }
            }
        }
    }
    const DIGITS: [u16; 10] = [
        0o75557, 0o26227, 0o71747, 0o71717, 0o55711, 0o74717, 0o74757, 0o71111, 0o75757, 0o75717,
    ];
    let label = id.to_string();
    let left = x0.min(ow.saturating_sub(8 * label.len() as u32));
    for (i, digit) in label.bytes().enumerate() {
        let bits = DIGITS[(digit - b'0') as usize];
        for y in 0..12 {
            for x in 0..8 {
                let ink = x < 6
                    && (1..11).contains(&y)
                    && (bits >> (14 - 3 * ((y - 1) / 2) - x / 2)) & 1 != 0;
                let px = left + i as u32 * 8 + x;
                let py = y0.saturating_sub(12) + y;
                if px < ow && py < oh {
                    out.put_pixel(px, py, if ink { Rgb([0; 3]) } else { color });
                }
            }
        }
    }
}
