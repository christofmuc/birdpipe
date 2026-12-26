use crate::{Backend, session, verify};
use anyhow::{Result, ensure};
use clap::ValueEnum;
use image::RgbImage;
#[cfg(test)]
use image::imageops;
use ort::{session::Session, value::TensorRef};
use serde::Serialize;
use std::path::Path;

mod rfdetr;

const INPUT: u32 = 800;
const BIRD: i64 = 16; // COCO category ID
pub const MASK: usize = 28;

#[derive(Clone, Copy, Debug, Default, ValueEnum, Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Faster,
    #[default]
    Mask,
    /// RF-DETR Seg Small (COCO instance segmentation)
    Rfdetr,
}

impl Kind {
    pub fn graph(self, dir: &Path, backend: Backend) -> Result<(std::path::PathBuf, String)> {
        if self == Self::Mask && matches!(backend, Backend::Coreml | Backend::CoremlGpu) {
            let name = "mask-coreml.onnx";
            let path = dir.join(name);
            if path.try_exists()? {
                return Ok((path, crate::models::pinned_hash(name)?));
            }
        }
        let name = match self {
            Self::Mask => "mask.onnx",
            Self::Faster => "faster.onnx",
            Self::Rfdetr => "rfdetr-seg-small.onnx",
        };
        let hash = match self {
            Self::Faster => {
                "3340f9a6e81b088c899b9dbe802f5012714a32c59c7a405db7d0581a8d5d7094".to_owned()
            }
            _ => crate::models::pinned_hash(name)?,
        };
        Ok((dir.join(name), hash))
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Rect(pub u32, pub u32, pub u32, pub u32);
impl Rect {
    pub fn width(self) -> u32 {
        self.2 - self.0
    }
    pub fn height(self) -> u32 {
        self.3 - self.1
    }
    pub fn area(self) -> f32 {
        self.width() as f32 * self.height() as f32
    }
    pub fn intersection(self, b: Self) -> f32 {
        self.2.min(b.2).saturating_sub(self.0.max(b.0)) as f32
            * self.3.min(b.3).saturating_sub(self.1.max(b.1)) as f32
    }
    // Distance from the optical center in fractions of the frame axes.
    pub fn distance(self, w: u32, h: u32) -> f32 {
        let dx = (self.0 as f32 + self.2 as f32) / (2. * w as f32) - 0.5;
        let dy = (self.1 as f32 + self.3 as f32) / (2. * h as f32) - 0.5;
        dx.hypot(dy)
    }
    pub fn clipped(self, w: u32, h: u32) -> bool {
        self.0 <= 4 || self.1 <= 4 || self.2 + 4 >= w || self.3 + 4 >= h
    }
}

pub struct Hit {
    pub bounds: Rect,
    pub score: f32,
    pub mask: Option<Vec<u8>>,
    pub tile: Rect,
}

fn origins(length: u32, size: u32) -> Vec<u32> {
    let last = length.saturating_sub(size);
    let steps = last.div_ceil(size * 3 / 4);
    (0..=steps)
        .map(|i| (i as u64 * last as u64 / steps.max(1) as u64) as u32)
        .collect()
}

fn tiles(w: u32, h: u32, side: u32) -> Vec<Rect> {
    let mut list = vec![Rect(0, 0, w, h)];
    if side > 0 && w.max(h) > side {
        for y in origins(h, side) {
            for x in origins(w, side) {
                list.push(Rect(x, y, (x + side).min(w), (y + side).min(h)));
            }
        }
    }
    list
}

struct Filter {
    first: usize,
    weights: Vec<f32>,
}

fn filters(input: u32, output: u32) -> Vec<Filter> {
    let ratio = input as f32 / output as f32;
    let support = ratio.max(1.);
    (0..output)
        .map(|pos| {
            let center = (pos as f32 + 0.5) * ratio;
            let first = (center - support).floor() as usize;
            let end = ((center + support).ceil() as usize).min(input as usize);
            let mut weights: Vec<_> = (first..end)
                .map(|i| (1. - ((i as f32 - (center - 0.5)) / support).abs()).max(0.))
                .collect();
            let sum = weights.iter().sum::<f32>();
            for w in &mut weights {
                *w /= sum;
            }
            Filter { first, weights }
        })
        .collect()
}

// Undo centered letterboxing and reject fragments touching an internal seam.
struct Window {
    size: u32,
    tile: Rect,
    width: u32,
    height: u32,
}
impl Window {
    fn new(tile: Rect) -> Self {
        let scale = INPUT as f64 / tile.width().max(tile.height()) as f64;
        let dim = |n: u32| (n as f64 * scale).round().max(1.) as u32;
        Self {
            size: INPUT,
            tile,
            width: dim(tile.width()),
            height: dim(tile.height()),
        }
    }

    // Same separable triangle filter and u8 rounding as imageops::resize.
    // Process one row at a time instead of a tile-sized RGBA32F intermediate.
    fn input(&self, img: &RgbImage) -> Vec<f32> {
        let t = self.tile;
        let (w, h) = (self.width as usize, self.height as usize);
        let side = self.size as usize;
        let plane = side * side;
        let mut pixels = vec![0.; 3 * plane];
        if w != side || h != side {
            for (p, mean) in pixels.chunks_exact_mut(plane).zip([0.485, 0.456, 0.406]) {
                p.fill(mean);
            }
        }
        let horizontal = filters(t.width(), self.width);
        let mut row = vec![0.; t.width() as usize * 3];
        let stride = img.width() as usize * 3;
        let rgb = img.as_raw();
        for (y, filter) in filters(t.height(), self.height).iter().enumerate() {
            row.fill(0.);
            for (i, &weight) in filter.weights.iter().enumerate() {
                let start = (t.1 as usize + filter.first + i) * stride + t.0 as usize * 3;
                let data = &rgb[start..start + row.len()];
                for (value, &channel) in row.iter_mut().zip(data) {
                    *value += channel as f32 * weight;
                }
            }
            let offset = (y + (side - h) / 2) * side + (side - w) / 2;
            for (x, f) in horizontal.iter().enumerate() {
                let mut color = [0.; 3];
                for (pixel, &weight) in row[3 * f.first..].chunks_exact(3).zip(&f.weights) {
                    for c in 0..3 {
                        color[c] += pixel[c] * weight;
                    }
                }
                for c in 0..3 {
                    pixels[c * plane + offset + x] = color[c].round() / 255.;
                }
            }
        }
        pixels
    }

    #[cfg(test)]
    fn reference_input(&self, img: &RgbImage) -> Vec<f32> {
        let t = self.tile;
        let crop = imageops::crop_imm(img, t.0, t.1, t.width(), t.height());
        let rgb = imageops::resize(
            &*crop,
            self.width,
            self.height,
            imageops::FilterType::Triangle,
        );
        let plane = (INPUT * INPUT) as usize;
        let mut pixels = vec![0.; 3 * plane];
        // Padding becomes zero after the model's ImageNet normalization.
        for (c, mean) in [0.485, 0.456, 0.406].into_iter().enumerate() {
            pixels[c * plane..(c + 1) * plane].fill(mean);
        }
        for (x, y, p) in rgb.enumerate_pixels() {
            let index =
                ((y + (INPUT - self.height) / 2) * INPUT + x + (INPUT - self.width) / 2) as usize;
            for c in 0..3 {
                pixels[index + c * plane] = p[c] as f32 / 255.;
            }
        }
        pixels
    }

    fn project(&self, b: &[f32], w: u32, h: u32) -> Option<Rect> {
        let t = self.tile;
        let convert = |v: f32, dim: u32, span: u32| {
            ((v - ((self.size - dim) / 2) as f32) * span as f32 / dim as f32)
                .round()
                .clamp(0., span as f32) as u32
        };
        let x = |v| t.0 + convert(v, self.width, t.width());
        let y = |v| t.1 + convert(v, self.height, t.height());
        let r = Rect(x(b[0]), y(b[1]), x(b[2]), y(b[3]));
        if r.2 <= r.0
            || r.3 <= r.1
            || (t.0 > 0 && r.0 <= t.0 + 4)
            || (t.1 > 0 && r.1 <= t.1 + 4)
            || (t.2 < w && r.2 + 4 >= t.2)
            || (t.3 < h && r.3 + 4 >= t.3)
        {
            None
        } else {
            Some(r)
        }
    }
}

fn reconcile(mut hits: Vec<Hit>) -> Vec<Hit> {
    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Hit> = Vec::new();
    for hit in hits {
        let a = hit.bounds;
        let duplicate = kept.iter().any(|other| {
            let b = other.bounds;
            let shared = a.intersection(b);
            shared > 0.35 * (a.area() + b.area() - shared) || shared > 0.55 * a.area().min(b.area())
        });
        if !duplicate {
            kept.push(hit);
        }
    }
    kept
}

#[derive(Default, Serialize)]
pub struct ScanStats {
    windows: usize,
    preparation_ms: f64,
    inference_ms: f64,
}

pub struct Detector {
    kind: Kind,
    model: Session,
    pub hash: String,
    threshold: f32,
    side: u32,
    recovery: Option<f32>,
}

impl Detector {
    pub fn load(
        dir: &Path,
        kind: Kind,
        backend: Backend,
        threshold: f32,
        side: u32,
        recovery: Option<f32>,
    ) -> Result<Self> {
        ensure!(
            (0.05..=1.).contains(&threshold),
            "Detector score must be in [0.05,1]"
        );
        ensure!(
            side == 0 || (128..=16384).contains(&side),
            "Use tile size 0 or 128..16384"
        );
        ensure!(
            recovery.is_none_or(|v| (0.05..threshold).contains(&v)),
            "Recovery threshold must be at least 0.05 and below --threshold"
        );
        let (path, hash) = kind.graph(dir, backend)?;
        verify(&path, &hash)?;
        Ok(Self {
            model: session(&path, backend)?,
            kind,
            hash,
            threshold,
            side,
            recovery,
        })
    }

    pub fn detect(&mut self, img: &RgbImage) -> Result<(Vec<Hit>, ScanStats)> {
        let mut stats = ScanStats::default();
        let (w, h) = img.dimensions();
        let mut hits = self.scan(img, tiles(w, h, self.side), &mut stats)?;
        // A bird larger than the fine tiles can be clipped in every window.
        // On an empty pass, retry at the frame short-side scale.
        if self.side > 0
            && w.min(h) > self.side
            && !hits.iter().any(|hit| hit.score >= self.threshold)
        {
            hits.extend(self.scan(img, tiles(w, h, w.min(h)).into_iter().skip(1), &mut stats)?);
        }
        Ok((
            select_photo(hits, self.threshold, self.recovery, w, h),
            stats,
        ))
    }

    fn scan(
        &mut self,
        img: &RgbImage,
        windows: impl IntoIterator<Item = Rect> + Send,
        stats: &mut ScanStats,
    ) -> Result<Vec<Hit>> {
        let (w, h) = img.dimensions();
        let mut hits = Vec::new();
        let rf = self.kind == Kind::Rfdetr;
        let floor = self.recovery.map_or(self.threshold, |_| 0.05);
        // Keep at most one preprocessed tile ahead of inference.
        // A rendezvous preserves scan order and bounds memory even for large photos.
        std::thread::scope(|scope| {
            let (send, receive) = std::sync::mpsc::sync_channel(0);
            scope.spawn(move || {
                for tile in windows {
                    let tick = std::time::Instant::now();
                    let (view, input) = if rf {
                        rfdetr::prepare(tile, img)
                    } else {
                        let view = Window::new(tile);
                        let input = view.input(img);
                        (view, input)
                    };
                    if send.send((view, input, crate::ms(tick))).is_err() {
                        break;
                    }
                }
            });
            for (view, input, prep) in receive {
                stats.windows += 1;
                stats.preparation_ms += prep;
                let tick = std::time::Instant::now();
                let tensor = TensorRef::from_array_view((
                    [1, 3, view.size as usize, view.size as usize],
                    input.as_slice(),
                ))?;
                let result = self.model.run(ort::inputs![tensor])?;
                stats.inference_ms += crate::ms(tick);
                if rf {
                    hits.extend(rfdetr::decode(&result, &view, floor, w, h)?);
                    continue;
                }
                let (_, boxes) = result["boxes"].try_extract_tensor::<f32>()?;
                let (_, scores) = result["scores"].try_extract_tensor::<f32>()?;
                let (_, labels) = result["labels"].try_extract_tensor::<i64>()?;
                let masks = result
                    .get("masks")
                    .map(|v| v.try_extract_tensor::<f32>())
                    .transpose()?
                    .map(|(_, m)| m);
                ensure!(
                    scores.len() == labels.len()
                        && boxes.len() == scores.len() * 4
                        && masks.is_none_or(|m| m.len() == scores.len() * MASK * MASK),
                    "Unexpected detector output"
                );
                for (i, &score) in scores.iter().enumerate() {
                    if labels[i] != BIRD || score < floor {
                        continue;
                    }
                    if let Some(bounds) = view.project(&boxes[i * 4..i * 4 + 4], w, h) {
                        let mask = masks.map(|m| {
                            m[i * MASK * MASK..(i + 1) * MASK * MASK]
                                .iter()
                                .map(|v| (v * 255.).round() as u8)
                                .collect()
                        });
                        hits.push(Hit {
                            bounds,
                            score,
                            mask,
                            tile: view.tile,
                        });
                    }
                }
            }
            Ok(hits)
        })
    }
}

// Keep normal NMS and threshold semantics for the primary detections.
// A distinct central proposal may be worth inspecting even in a multi-bird scene.
fn select_photo(hits: Vec<Hit>, threshold: f32, recovery: Option<f32>, w: u32, h: u32) -> Vec<Hit> {
    let Some(floor) = recovery else {
        return reconcile(hits.into_iter().filter(|x| x.score >= threshold).collect());
    };
    let (strong, mut weak): (Vec<_>, Vec<_>) = hits.into_iter().partition(|x| x.score >= threshold);
    let mut kept = reconcile(strong);
    let distance = |x: &Hit| x.bounds.distance(w, h);
    if kept.iter().all(|x| distance(x) > 0.15) {
        let priority = |x: &Hit| x.score / (1. + (distance(x) / 0.10).powi(2));
        let best = weak
            .iter()
            .enumerate()
            .filter(|(_, x)| {
                distance(x) <= 0.15
                    && kept
                        .iter()
                        .all(|other| other.bounds.intersection(x.bounds) == 0.)
            })
            .max_by(|(_, a), (_, b)| priority(a).total_cmp(&priority(b)));
        if let Some((i, hit)) = best
            && (!kept.is_empty()
                || hit.score * 2. >= weak.iter().map(|x| x.score).fold(0., f32::max))
        {
            kept.push(weak.swap_remove(i));
        }
    }
    if kept.is_empty() {
        weak.retain(|x| x.score >= floor);
        return select(weak, threshold);
    }
    kept
}

#[test]
fn central_rescue_is_limited_and_opt_in() {
    let hit = |x, score| Hit {
        bounds: Rect(x, 45, x + 10, 55),
        tile: Rect(0, 0, 100, 100),
        score,
        mask: None,
    };
    let find = |a, b| select_photo(vec![hit(5, a), hit(45, b)], 0.5, Some(0.15), 100, 100);
    assert_eq!(find(0.153, 0.117)[0].score, 0.117);
    assert_eq!(find(0.99, 0.069).len(), 2);
    assert_eq!(find(0.48, 0.06)[0].score, 0.48);
    assert_eq!(
        select_photo(vec![hit(45, 0.07)], 0.5, None, 100, 100).len(),
        0
    );
    assert_eq!(
        select_photo(vec![hit(45, 0.9), hit(47, 0.2)], 0.5, Some(0.15), 100, 100).len(),
        1
    );
}

fn select(mut hits: Vec<Hit>, threshold: f32) -> Vec<Hit> {
    if hits.iter().any(|h| h.score >= threshold) {
        hits.retain(|h| h.score >= threshold);
        reconcile(hits)
    } else {
        // Recover one lead. A weak, tightly cropped part can outscore an
        // enclosing full-bird detection from a coarser scale.
        let Some(best) = hits.iter().max_by(|a, b| a.score.total_cmp(&b.score)) else {
            return vec![];
        };
        let part = best.bounds;
        let view = best.tile;
        let min_score = best.score * 0.8;
        let wider = hits
            .iter()
            .enumerate()
            .filter(|(_, h)| {
                h.score >= min_score
                    && h.tile.area() > view.area()
                    && h.bounds.area() > part.area()
                    && h.bounds.intersection(part) >= 0.9 * part.area()
            })
            .max_by(|(_, a), (_, b)| a.score.total_cmp(&b.score));
        if let Some((index, _)) = wider {
            return vec![hits.swap_remove(index)];
        }
        hits.into_iter()
            .max_by(|a, b| a.score.total_cmp(&b.score))
            .into_iter()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires ORT_DYLIB_PATH, both Core ML detector assets and the field examples"]
    fn benchmark_coreml_detectors() -> Result<()> {
        let dir = Path::new("assets");
        ensure!(
            dir.join("mask-coreml.onnx").is_file(),
            "Prepare the optimized Mask R-CNN graph first"
        );
        let mut files = std::fs::read_dir("examples")?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        files.retain(|p| p.extension().is_some_and(|ext| ext == "jpg"));
        files.sort();
        ensure!(!files.is_empty(), "No example JPEGs");
        for kind in [Kind::Mask, Kind::Rfdetr] {
            let start = std::time::Instant::now();
            let mut detector = Detector::load(dir, kind, Backend::Coreml, 0.5, 960, Some(0.15))?;
            println!("{kind:?} {} load_ms={:.1}", detector.hash, crate::ms(start));
            for file in &files {
                let image = crate::preprocess::decode(file)?.into_rgb8();
                let start = std::time::Instant::now();
                let (hits, stats) = detector.detect(&image)?;
                let elapsed = crate::ms(start);
                println!(
                    "{kind:?} {} windows={} regions={} detection_ms={elapsed:.1} inference_ms={:.1}",
                    file.display(),
                    stats.windows,
                    hits.len(),
                    stats.inference_ms
                );
            }
        }
        Ok(())
    }

    #[test]
    fn backends_verify_the_same_original_detector_even_with_a_legacy_file() {
        let dir = std::env::temp_dir().join(format!("birdpipe-detectors-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        for (kind, stem) in [
            (Kind::Mask, "mask"),
            (Kind::Faster, "faster"),
            (Kind::Rfdetr, "rfdetr-seg-small"),
        ] {
            let legacy = dir.join(format!("{stem}-cuda.onnx"));
            let original = dir.join(format!("{stem}.onnx"));
            std::fs::write(&legacy, b"legacy").unwrap();
            std::fs::write(&original, b"invalid original").unwrap();
            for backend in [
                Backend::Cpu,
                Backend::Cuda,
                Backend::Cuda16,
                Backend::Coreml,
                Backend::CoremlGpu,
            ] {
                let err = Detector::load(&dir, kind, backend, 0.5, 960, None)
                    .err()
                    .unwrap();
                assert_eq!(
                    err.to_string(),
                    format!("SHA-256 mismatch for {}", original.display())
                );
            }
            std::fs::remove_file(legacy).unwrap();
            std::fs::remove_file(original).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn coreml_box_head_is_optional_verified_and_mask_only() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("birdpipe-coreml-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let optimized = dir.join("mask-coreml.onnx");
        std::fs::write(&optimized, b"wrong graph")?;
        for backend in [Backend::Coreml, Backend::CoremlGpu] {
            assert_eq!(
                Kind::Faster.graph(&dir, backend)?.0,
                dir.join("faster.onnx")
            );
            let err = Detector::load(&dir, Kind::Mask, backend, 0.5, 960, None)
                .err()
                .unwrap();
            assert_eq!(
                err.to_string(),
                format!("SHA-256 mismatch for {}", optimized.display())
            );
        }
        for backend in [Backend::Cpu, Backend::Cuda, Backend::Cuda16] {
            assert_eq!(Kind::Mask.graph(&dir, backend)?.0, dir.join("mask.onnx"));
        }
        std::fs::remove_file(optimized)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn recovery_never_adds_a_weak_candidate_to_a_confident_scene() {
        let hit = |score| Hit {
            bounds: Rect(0, 0, 20, 20),
            score,
            mask: None,
            tile: Rect(0, 0, 40, 40),
        };
        let weak = select(vec![hit(0.1), hit(0.2)], 0.5);
        assert_eq!(weak.len(), 1);
        assert_eq!(weak[0].score, 0.2);
        let strong = select(vec![hit(0.2), hit(0.8)], 0.5);
        assert_eq!(strong.len(), 1);
        assert_eq!(strong[0].score, 0.8);
        assert!(select(vec![], 0.5).is_empty());
    }
    #[test]
    fn recovery_prefers_a_similarly_scored_enclosing_view() {
        let part = Hit {
            bounds: Rect(120, 130, 200, 220),
            score: 0.25,
            mask: None,
            tile: Rect(100, 100, 230, 230),
        };
        let body = Hit {
            bounds: Rect(70, 110, 310, 270),
            score: 0.22,
            mask: None,
            tile: Rect(0, 0, 500, 500),
        };
        assert_eq!(
            select(vec![part, body], 0.5)[0].bounds,
            Rect(70, 110, 310, 270)
        );
    }
    #[test]
    fn tile_edges_and_padding() {
        assert_eq!(origins(1600, 960), [0, 640]);
        let v = Window::new(Rect(640, 0, 1600, 480));
        assert_eq!(
            v.project(&[100., 200., 800., 600.], 1600, 480),
            Some(Rect(760, 0, 1600, 480))
        );
        assert_eq!(v.project(&[1., 200., 800., 600.], 1600, 480), None);
    }
    #[test]
    fn removes_duplicates_and_nested_parts_but_keeps_neighbors() {
        let hit = |bounds, score| Hit {
            bounds,
            score,
            tile: Rect(0, 0, 300, 300),
            mask: None,
        };
        let hits = reconcile(vec![
            hit(Rect(15, 15, 35, 35), 0.7),
            hit(Rect(5, 5, 105, 105), 0.8),
            hit(Rect(0, 0, 100, 100), 0.9),
            hit(Rect(80, 0, 180, 100), 0.8),
        ]);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].score, 0.9);
    }
}

#[test]
fn detector_input_matches_reference_pixel_for_pixel() {
    let img = RgbImage::from_fn(1707, 1231, |x, y| {
        image::Rgb([(x * 17 + y * 23) as u8, (x ^ y) as u8, (x * y + 11) as u8])
    });
    for r in [
        Rect(0, 0, 1707, 1231),
        Rect(122, 16, 1082, 976),
        Rect(1, 1, 801, 801),
        Rect(1, 2, 129, 213),
        Rect(0, 0, 153, 1231),
        Rect(10, 11, 1011, 1012),
    ] {
        let view = Window::new(r);
        let reference = view.reference_input(&img);
        let actual = view.input(&img);
        let diff = reference
            .iter()
            .zip(&actual)
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(diff, 0, "{r:?}");
    }
}
