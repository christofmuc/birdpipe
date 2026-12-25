use anyhow::Result;
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::path::Path;

pub const SIDE: usize = 224;
const MEAN: [f32; 3] = [0.48145466, 0.4578275, 0.40821073];
#[allow(clippy::excessive_precision)] // Preserve the published constants verbatim.
const STD: [f32; 3] = [0.26862954, 0.26130258, 0.27577711];

pub fn decode(path: &Path) -> Result<DynamicImage> {
    let mut decoder = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

// Pillow's bicubic kernel, with a wider footprint for antialiased downsampling.
fn cubic(x: f64) -> f64 {
    if x < 1.0 {
        ((1.5 * x - 2.5) * x) * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

struct Filter {
    start: usize,
    weights: Vec<i32>,
}

// Compute only the output pixels kept by torchvision's center crop.
fn filters(input: usize, short: usize) -> Vec<Filter> {
    let resized = input * SIDE / short;
    let offset = ((resized - SIDE) as f64 / 2.0).round_ties_even() as usize;
    let scale = input as f64 / resized as f64;
    let width = scale.max(1.0);
    (offset..offset + SIDE)
        .map(|p| {
            let center = (p as f64 + 0.5) * scale;
            let start = (center - 2.0 * width + 0.5) as usize;
            let end = input.min((center + 2.0 * width + 0.5) as usize);
            let kernel = (start..end).map(|i| cubic(((i as f64 - center + 0.5) / width).abs()));
            let sum: f64 = kernel.clone().sum();
            let weights = kernel
                .map(|w| (w / sum * (1 << 22) as f64).round() as i32)
                .collect();
            Filter { start, weights }
        })
        .collect()
}

// The intermediate pass is rounded and clipped to 8 bits too.
fn sample(data: &[u8], stride: usize, f: &Filter) -> [u8; 3] {
    let mut rgb = [1 << 21; 3];
    for (i, weight) in f.weights.iter().enumerate() {
        let base = (i + f.start) * stride;
        for c in 0..3 {
            rgb[c] += data[base + c] as i32 * weight;
        }
    }
    rgb.map(|v| (v >> 22).clamp(0, 255) as u8)
}

pub fn append(image: DynamicImage, batch: &mut Vec<f32>) -> image::RgbImage {
    let rgb = image.into_rgb8();
    let (w, h) = (rgb.width() as usize, rgb.height() as usize);
    let horizontal = filters(w, w.min(h));
    let vertical = filters(h, w.min(h));
    let mut rows = Vec::with_capacity(h * SIDE * 3);
    for row in rgb.as_raw().chunks_exact(w * 3) {
        for filter in &horizontal {
            rows.extend(sample(row, 3, filter));
        }
    }
    let base = batch.len();
    batch.resize(base + 3 * SIDE * SIDE, 0.0);
    let mut pixels = image::RgbImage::new(SIDE as u32, SIDE as u32);
    for (y, filter) in vertical.iter().enumerate() {
        for x in 0..SIDE {
            let pixel = sample(&rows[x * 3..], SIDE * 3, filter);
            pixels.put_pixel(x as u32, y as u32, image::Rgb(pixel));
            for c in 0..3 {
                batch[base + (c * SIDE + y) * SIDE + x] =
                    (pixel[c] as f32 / 255.0 - MEAN[c]) / STD[c];
            }
        }
    }
    pixels
}

#[test]
fn crop_rounds_to_even_and_preserves_rgb_planes() {
    let rgb = image::RgbImage::from_fn(227, 224, |x, _| image::Rgb([x as u8, 128, 255]));
    let mut batch = Vec::new();
    append(rgb.into(), &mut batch);
    for (i, value) in [2., 128., 255.].into_iter().enumerate() {
        assert_eq!(batch[i * SIDE * SIDE], (value / 255. - MEAN[i]) / STD[i]);
    }
}

#[test]
fn jpeg_exif_rotation_is_applied_before_cropping() -> Result<()> {
    use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder};
    let mut bytes = vec![];
    let mut encoder = JpegEncoder::new(&mut bytes);
    // Little-endian TIFF with orientation 6 (90 degrees clockwise).
    encoder.set_exif_metadata(vec![
        73, 73, 42, 0, 8, 0, 0, 0, 1, 0, 18, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
    ])?;
    encoder.write_image(&[127; 6], 3, 2, ExtendedColorType::L8)?;
    let path =
        std::env::temp_dir().join(format!("birdpipe-{}-orientation.jpg", std::process::id()));
    std::fs::File::create_new(&path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes))?;
    let result = decode(&path);
    std::fs::remove_file(&path)?;
    let image = result?;
    assert_eq!((image.width(), image.height()), (2, 3));
    Ok(())
}

#[test]
fn downsizing_antialiases_alternating_columns() {
    let stripes = image::RgbImage::from_fn(448, 448, |x, _| {
        image::Rgb(if x % 2 == 0 { [0; 3] } else { [255; 3] })
    });
    let mut batch = Vec::new();
    append(stripes.into(), &mut batch);
    assert_eq!(batch[112 * SIDE + 112], (128.0 / 255.0 - MEAN[0]) / STD[0]);
}
