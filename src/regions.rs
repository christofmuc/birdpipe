use crate::{
    Args, Backend, DIM, REVISION,
    burst::Features,
    crops,
    detect::Hit,
    encode,
    input::Photo,
    ms, preprocess,
    species::{Bundle, Ranking, Suggestion},
};
use anyhow::{Context, Result};
use half::f16;
use image::RgbImage;
use ort::session::Session;
use serde_json::{Value, json};
use std::{io, time::Instant};

struct Classifier<'a> {
    bundle: &'a Bundle,
    session: &'a mut Session,
    half: bool,
    report: Option<&'a std::path::Path>,
    frame: usize,
    archive: Option<crate::evidence::Scores>,
}

impl<'a> Classifier<'a> {
    fn predict(
        &mut self,
        images: Vec<(&str, RgbImage)>,
        region: usize,
        views: &mut Value,
        occurrence: &crate::input::Occurrence,
    ) -> Result<Vec<Ranking<'a>>> {
        let n = images.len();
        let mut batch = Vec::new();
        let mut keys = Vec::new();
        for (kind, img) in images {
            let pixels = preprocess::append(img.into(), &mut batch);
            if let Some(dir) = self.report {
                let name = format!("views/{:04}-{region}-{kind}.png", self.frame);
                pixels.save(dir.join(&name))?;
                views[kind] = json!(name);
                keys.push(name);
            }
        }
        let reduced = self
            .half
            .then(|| batch.iter().copied().map(f16::from_f32).collect::<Vec<_>>());
        let ranks = encode(self.session, n, &batch, reduced.as_deref())?
            .chunks_exact(DIM)
            .map(|vector| {
                self.bundle
                    .rank(vector, &occurrence.names, occurrence.missing_factor())
            })
            .collect::<Result<Vec<_>>>()?;
        if let Some(scores) = &mut self.archive {
            for (key, rank) in keys.into_iter().zip(&ranks) {
                scores.push(key, rank)?;
            }
        }
        Ok(ranks)
    }
}

// A different confident bird can be real. Only suggest a fallback when a
// weak crop is contradicted by both a wider neighborhood and the frame.
fn fragment(
    original: (&str, f32),
    lifted: (&str, f32),
    context: (&str, f32),
    whole: (&str, f32),
) -> bool {
    original.0 != whole.0
        && lifted.0 != whole.0
        && original.1.max(lifted.1) < 0.8
        && context.0 != original.0
        && context.1 >= 0.85
        && whole.1 >= 0.9
}

fn top<'a>(list: &'a [Suggestion<'_>]) -> (&'a str, f32) {
    (list[0].id(), list[0].score())
}

fn classify(
    img: &RgbImage,
    hits: &[Hit],
    classifier: &mut Classifier,
    photo: &Photo,
    threshold: f32,
    mut overlay: Option<&mut RgbImage>,
) -> Result<(Value, Features)> {
    let occurrence = &photo.occurrence;
    let mut frame_views = Value::Null;
    let frame = classifier
        .predict(
            vec![("frame", img.clone())],
            0,
            &mut frame_views,
            occurrence,
        )?
        .pop()
        .unwrap();
    let whole = frame.visual;
    let mut features = Features {
        scene: frame.vector,
        subject: None,
    };
    let mut regions = Vec::new();
    let mut fallback = hits.iter().all(|h| h.score < threshold);
    for (i, hit) in hits.iter().enumerate() {
        let b = hit.bounds;
        let area = crops::crop_rect(b, img.dimensions(), false);
        let original = crops::square(img, area, None);
        let (lifted, gamma) = crops::shadow(original.clone());
        let mut views = Value::Null;
        let mut inputs = vec![("crop", original)];
        if gamma < 1. {
            inputs.push(("shadow", lifted));
        }
        if hit.mask.is_some() {
            inputs.push(("mask", crops::square(img, area, Some(hit))));
        }
        let mut ranks = classifier
            .predict(inputs, i + 1, &mut views, occurrence)?
            .into_iter();
        let original_rank = ranks.next().unwrap();
        let raw = original_rank.visual;
        if hits.len() == 1 {
            features.subject = Some(original_rank.vector);
        }
        let shadow_rank = if gamma < 1. { ranks.next() } else { None };
        let corrected = shadow_rank.as_ref().map(|rank| &rank.visual);
        let mask_rank = ranks.next();
        let masked = mask_rank.as_ref().map(|rank| &rank.visual);
        let a = top(&raw);
        let c = corrected.map(|s| top(s)).unwrap_or(a);
        let mut flags = Vec::new();
        let tentative = hit.score < threshold;
        if tentative {
            flags.push("tentative");
            if b.distance(img.width(), img.height()) <= 0.15 {
                flags.push("center_candidate");
            }
        }
        if b.clipped(img.width(), img.height()) {
            flags.push("clipped");
        }
        if hits
            .iter()
            .enumerate()
            .any(|(j, h)| j != i && b.intersection(h.bounds) > 0.)
        {
            flags.push("overlap");
        }
        // A small box overlapping a large box can be a head/body split.
        // Keep both candidates in case they are different birds.
        let split = hits.iter().enumerate().any(|(j, h)| {
            let small = b.area().min(h.bounds.area());
            i != j
                && b.intersection(h.bounds) > 0.1 * small
                && small < 0.6 * b.area().max(h.bounds.area())
        });
        if split {
            flags.push("possible_split");
        }
        if a.0 != c.0 {
            flags.push("shadow_disagreement");
        }
        if masked.is_some_and(|m| top(m).0 != a.0) {
            flags.push("mask_disagreement");
        }

        let mut context = None;
        let mut partial = false;
        if split || (a.0 != top(&whole).0 && a.1.max(c.1) < 0.8) {
            let wider = crops::crop_rect(b, img.dimensions(), true);
            let ranking = classifier
                .predict(
                    vec![("context", crops::square(img, wider, None))],
                    i + 1,
                    &mut views,
                    occurrence,
                )?
                .pop()
                .unwrap();
            partial = fragment(a, c, top(&ranking.visual), top(&whole));
            context = Some(
                json!({"crop":wider,"suggestions":ranking.visual,"weighted":ranking.weighted}),
            );
        }
        if partial {
            if let Some(rank) = &mask_rank
                && hits.len() == 1
            {
                features.subject = Some(rank.vector.clone());
            }
            flags.push("suspected_fragment");
            fallback = hits.len() == 1;
        }
        if let Some(canvas) = overlay.as_deref_mut() {
            crate::overlay::draw(
                canvas,
                img.dimensions(),
                hit,
                i + 1,
                partial || tentative || split,
            );
        }
        regions.push(json!({"views":views,"non_bird":original_rank.competition,"id":i+1,"box":b,"tile":hit.tile,"detection_score":hit.score,"center_distance":b.distance(img.width(),img.height()),
            "crop":area,"mask_28x28":hit.mask,"original":raw,"shadow_gamma":gamma,"shadow":corrected,
            "weighted":original_rank.weighted,"shadow_weighted":shadow_rank.as_ref().and_then(|r|r.weighted.as_ref()),
            "masked_weighted":mask_rank.as_ref().and_then(|r|r.weighted.as_ref()),"masked":masked,"context":context,"flags":flags}));
    }
    Ok((
        json!({"views":frame_views,"non_bird":frame.competition,"weighted":frame.weighted,"width":img.width(),"height":img.height(),"suggestions":whole,
        "photo_fallback":fallback,"regions":regions}),
        features,
    ))
}

pub fn run(
    args: &Args,
    photos: &[Photo],
    engine: &mut crate::Engine,
    start: Instant,
    reused: bool,
) -> Result<()> {
    let crate::Engine {
        bundle,
        encoder: session,
        detector,
    } = engine;
    let startup = ms(start);
    let mut classifier = Classifier {
        bundle,
        session,
        half: args.backend == Backend::Cuda16,
        report: args.report.as_deref(),
        frame: 0,
        archive: args
            .report
            .as_deref()
            .map(crate::evidence::Scores::create)
            .transpose()?,
    };
    let mut results = Vec::new();
    if let Some(dir) = &args.overlays {
        std::fs::create_dir_all(dir)?;
    }
    let mut features = Vec::new();
    // A worker outlives the caller and has no terminal. Use one byte per
    // classified photo in the fresh report directory for best-effort progress.
    let counter = args
        .report
        .as_ref()
        .filter(|_| args.worker_dir.is_some())
        .map(|dir| dir.join(".progress"));
    let mut progress = counter
        .as_ref()
        .and_then(|path| std::fs::File::create_new(path).ok());
    // Rendezvous bounds the pipeline to one image per stage and preserves order.
    std::thread::scope(|scope| -> Result<()> {
        let (tx, rx) = std::sync::mpsc::sync_channel(0);
        let producer = scope.spawn(|| -> Result<()> {
            let tx = tx;
            for (i, photo) in photos.iter().enumerate() {
                let path = &photo.path;
                let img = preprocess::decode(path)
                    .with_context(|| path.display().to_string())?
                    .into_rgb8();
                let t = Instant::now();
                let (hits, stats) = detector.detect(&img)?;
                let detection = ms(t);
                if tx.send((i, img, hits, stats, detection)).is_err() {
                    break;
                }
            }
            Ok(())
        });
        for (i, img, hits, stats, detection) in rx {
            classifier.frame = i;
            let photo = &photos[i];
            let path = &photo.path;
            let mut overlay = args
                .overlays
                .as_ref()
                .map(|_| crate::overlay::preview(&img));
            let t = Instant::now();
            let (mut row, frame) = classify(
                &img,
                &hits,
                &mut classifier,
                photo,
                args.threshold,
                overlay.as_mut(),
            )?;
            row["detector_stats"] = json!(stats);
            row["timing_ms"] = json!({"detection":detection,"classification_and_rendering":ms(t)});
            row["file"] = json!(path);
            if let (Some(dir), Some(canvas)) = (&args.overlays, overlay) {
                let file = dir.join(format!("overlay-{i}.jpg"));
                let mut writer =
                    io::BufWriter::new(std::fs::File::create_new(&file).with_context(|| {
                        format!(
                            "Use a fresh overlay directory, cannot create {}",
                            file.display()
                        )
                    })?);
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 92)
                    .encode_image(&canvas)?;
                io::Write::flush(&mut writer)?;
                row["overlay"] = json!(file);
            }
            features.push(frame);
            results.push(row);
            if let Some(file) = &mut progress {
                let _ = io::Write::write_all(file, b".");
            }
        }
        producer.join().expect("detector thread panicked")
    })?;
    let mut report = json!({"model_revision":REVISION,"non_bird_vectors_sha256":bundle.competitor_hash(),"taxonomy_revision":bundle.revision(),
        "backend":clap::ValueEnum::to_possible_value(&args.backend).unwrap().get_name(),
        "worker_pid":args.worker_dir.as_ref().map(|_| std::process::id()),"worker_reused":reused,"detector":args.detector,"detector_sha256":detector.hash,"threshold":args.threshold,"recovery_threshold":args.recovery_threshold,
        "tile_size":args.tile_size,"startup_ms":startup,"results":results});
    if let Some(scores) = classifier.archive {
        let dir = args.report.as_deref().context("Missing report directory")?;
        report["evidence_sha256"] = json!(scores.finish(dir, bundle, photos, &report)?);
        report["evidence_version"] = json!(1);
    }
    let result = crate::review::finish(args, photos, &features, report);
    if let (Some(file), Some(path)) = (progress, counter) {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
    result
}

#[test]
fn fallback_protects_confident_second_species() {
    let frame = ("grebe", 0.99);
    assert!(fragment(("duck", 0.2), ("duck", 0.3), frame, frame));
    assert!(!fragment(("duck", 0.9), ("duck", 0.3), frame, frame));
    assert!(!fragment(
        ("duck", 0.2),
        ("duck", 0.3),
        ("duck", 0.9),
        frame
    ));
}
