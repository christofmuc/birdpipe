// RF-DETR Seg Small exported with raw COCO logits and window-relative masks.
use super::{BIRD, Hit, MASK, Rect, Window};
use anyhow::{Result, ensure};
use image::RgbImage;
use ort::session::SessionOutputs;

const SIDE: u32 = 384;

pub(super) fn prepare(tile: Rect, img: &RgbImage) -> (Window, Vec<f32>) {
    // The exported model expects a square stretch, including for the full frame.
    let view = Window {
        tile,
        width: SIDE,
        height: SIDE,
        size: SIDE,
    };
    let mut input = view.input(img);
    for (plane, (mean, std)) in input.chunks_exact_mut((SIDE * SIDE) as usize).zip([
        (0.485, 0.229),
        (0.456, 0.224),
        (0.406, 0.225),
    ]) {
        for v in plane {
            *v = (*v - mean) / std;
        }
    }
    (view, input)
}

fn sigmoid(x: f32) -> f32 {
    1. / (1. + (-x).exp())
}

// Sample the full-window mask logits at the centers of the 28x28 box grid.
// Use the actual clipped, rounded box so the mask stays aligned at frame edges.
fn local_mask(data: &[f32], side: usize, t: Rect, b: Rect) -> Vec<u8> {
    let pos = |i: usize, offset: u32, span: u32, dim: u32| {
        let v = offset as f32 + (i as f32 + 0.5) * span as f32 / MASK as f32;
        (v * side as f32 / dim as f32 - 0.5).clamp(0., (side - 1) as f32)
    };
    let mut mask = Vec::with_capacity(MASK * MASK);
    for y in 0..MASK {
        let v = pos(y, b.1 - t.1, b.height(), t.height());
        for x in 0..MASK {
            let u = pos(x, b.0 - t.0, b.width(), t.width());
            let row = |j: usize| {
                data[j * side + u.floor() as usize] * (1. - u.fract())
                    + data[j * side + u.ceil() as usize] * u.fract()
            };
            let logit =
                row(v.floor() as usize) * (1. - v.fract()) + row(v.ceil() as usize) * v.fract();
            mask.push((255. * sigmoid(logit)).round() as u8);
        }
    }
    mask
}

pub(super) fn decode(
    out: &SessionOutputs<'_>,
    view: &Window,
    floor: f32,
    w: u32,
    h: u32,
) -> Result<Vec<Hit>> {
    let (bs, boxes) = out["dets"].try_extract_tensor::<f32>()?;
    let (ls, labels) = out["labels"].try_extract_tensor::<f32>()?;
    let (ms, masks) = out["masks"].try_extract_tensor::<f32>()?;
    ensure!(
        bs.len() == 3
            && bs[0] == 1
            && bs[2] == 4
            && **ls == [1, bs[1], 91]
            && ms.len() == 4
            && ms[0] == 1
            && ms[1] == bs[1]
            && ms[2] > 0
            && ms[2] == ms[3],
        "Unexpected RF-DETR output shapes: {bs:?}, {ls:?}, {ms:?}"
    );
    let side = ms[2] as usize;
    let mut hits = Vec::new();
    for ((b, l), m) in boxes
        .chunks_exact(4)
        .zip(labels.chunks_exact(91))
        .zip(masks.chunks_exact(side * side))
    {
        let score = sigmoid(l[BIRD as usize]);
        if !score.is_finite() || score < floor {
            continue;
        }
        let [cx, cy, bw, bh] = [b[0], b[1], b[2], b[3]];
        let xyxy =
            [cx - bw / 2., cy - bh / 2., cx + bw / 2., cy + bh / 2.].map(|v| v * SIDE as f32);
        if let Some(bounds) = view.project(&xyxy, w, h) {
            hits.push(Hit {
                bounds,
                score,
                mask: Some(local_mask(m, side, view.tile, bounds)),
                tile: view.tile,
            });
        }
    }
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stretches_and_normalizes_rgb() {
        let image = RgbImage::from_pixel(100, 50, image::Rgb([255, 0, 128]));
        let (view, input) = prepare(Rect(0, 0, 100, 50), &image);
        assert_eq!(
            view.project(&[96., 96., 288., 288.], 100, 50),
            Some(Rect(25, 13, 75, 38))
        );
        for (plane, expected) in input.chunks_exact(384 * 384).zip([
            (1. - 0.485) / 0.229,
            -0.456 / 0.224,
            (128. / 255. - 0.406) / 0.225,
        ]) {
            assert!(plane.iter().all(|x| (x - expected).abs() < 1e-5));
        }
    }

    #[test]
    fn samples_mask_inside_offset_box() {
        let tile = Rect(100, 50, 300, 150);
        let b = Rect(200, 50, 300, 100);
        let mask = local_mask(&[-10., 10., -10., -10.], 2, tile, b);
        assert_eq!(mask.len(), MASK * MASK);
        assert_eq!(mask[MASK - 1], 255);
        assert!(mask[MASK * (MASK - 1)] < 5);
        assert_eq!(local_mask(&[0.], 1, tile, tile), vec![128; MASK * MASK]);
    }
}
