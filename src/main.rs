mod analyze;
mod batch;
mod burst;
mod crops;
mod detect;
mod evidence;
mod feedback;
mod fusion;
mod input;
mod models;
mod overlay;
mod place;
mod preprocess;
mod preview;
mod profile;
mod regions;
mod replay;
mod review;
mod species;
mod verdict;
mod worker;

use anyhow::{Context, Result, ensure};
use clap::{Parser, ValueEnum};
use half::f16;
use ort::{
    execution_providers::cuda::{CUDAExecutionProvider, CuDNNConvAlgorithmSearch},
    session::Session,
    value::TensorRef,
};
use preprocess::SIDE;
use serde_json::json;
use sha2::{Digest, Sha256};
use species::{Bundle, DIM};
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
    time::Instant,
};

const RUNTIME_RELEASE: &str = "1.32.0";
const REVISION: &str = "5280f05d0c7f5d048a9fe8a20cd3546efb1c9624";

#[derive(Debug, Clone, Copy, ValueEnum, PartialEq)]
enum Backend {
    Cpu,
    Cuda,
    Cuda16,
    /// Accelerate detection with Core ML (all compute units). Keep BioCLIP on CPU.
    Coreml,
    /// Accelerate detection with Core ML (CPU and GPU). Keep BioCLIP on CPU.
    CoremlGpu,
}

#[derive(Clone, clap::Subcommand)]
enum Action {
    /// Analyze photos or folders and open a local HTML report
    Analyze(analyze::AnalyzeOptions),
    /// Recompute photo verdicts from saved evidence without inference
    #[command(visible_alias = "replay")]
    Verdict(replay::Options),
    /// Compare replayed verdicts with accepted observations or independent labels
    Evaluate(replay::Evaluation),
    /// Edit an existing report locally without running inference
    Review(feedback::Options),
    /// Install or verify the pinned model files
    #[command(subcommand)]
    Models(models::Action),
    /// Check the runtime and verify model files
    Doctor(models::Options),
}

#[derive(Clone, Parser)]
#[command(subcommand_negates_reqs = true, args_conflicts_with_subcommands = true)]
#[command(version, about = "Rank bird species locally with BioCLIP 2.5 Huge")]
struct Args {
    #[command(subcommand)]
    command: Option<Action>,
    /// Process a Lightroom batch directory containing job.json
    #[arg(long, conflicts_with_all=["images","manifest","resolve_place","worker_dir"])]
    batch: Option<PathBuf>,
    /// Resolve a place and print the local monthly GBIF cache path, without inference
    #[arg(long, requires="place_cache", conflicts_with_all=["images","manifest","worker_dir"])]
    resolve_place: Option<String>,
    /// Cache directory, repeat for additional read locations
    #[arg(long, requires = "resolve_place")]
    place_cache: Vec<PathBuf>,
    /// Allow online geocoding and GBIF cache fills
    #[arg(long, requires = "resolve_place")]
    online: bool,
    /// Print the resolved area as JSON without downloading occurrence counts
    #[arg(long, requires = "resolve_place")]
    area_only: bool,
    #[arg(long, default_value = "assets/models")]
    models: PathBuf,
    #[arg(long, default_value = "assets/birds")]
    bundle: PathBuf,
    /// CPU and CUDA use FP32. CUDA16 uses FP16.
    #[arg(long, value_enum, default_value = "cpu")]
    backend: Backend,
    /// Timed batch repetitions after the first run and two additional warmups
    #[arg(long, default_value_t = 0)]
    benchmark: u32,
    /// Include image vectors for offline validation
    #[arg(long)]
    embeddings: bool,
    /// Locate birds using the selected local ONNX model
    #[arg(long,conflicts_with_all=["embeddings","benchmark"])]
    detector: Option<detect::Kind>,
    #[arg(long, default_value = "assets")]
    detector_dir: PathBuf,
    /// Bird detection score cutoff
    #[arg(long, default_value_t = 0.5, requires = "detector")]
    threshold: f32,
    /// Enable recovery with this cutoff plus one tentative central proposal down to 0.05
    #[arg(long, requires = "detector")]
    recovery_threshold: Option<f32>,
    /// Overlapping square tile size in pixels, or 0 for full frame only
    #[arg(long, default_value_t = 960, requires = "detector")]
    tile_size: u32,
    /// Write review overlays here
    #[arg(long, requires = "detector")]
    overlays: Option<PathBuf>,
    /// Version 1 JSON photo list with optional metadata overrides
    #[arg(long, conflicts_with = "images")]
    manifest: Option<PathBuf>,
    /// Use a named area or seasonal site JSON or a directory of monthly lists
    #[arg(long)]
    occurrences: Option<PathBuf>,
    /// Create a new local review directory containing HTML, JSON and photos
    #[arg(long)]
    report: Option<PathBuf>,
    /// Extract camera JPEGs from NEFs to a new directory without loading models
    #[arg(long, conflicts_with_all=["report","detector","overlays","embeddings","benchmark"])]
    extract_previews: Option<PathBuf>,
    /// Reuse detector and encoder sessions through this private local directory
    #[arg(long, requires_all=["manifest","report","detector"], conflicts_with="overlays")]
    worker_dir: Option<PathBuf>,
    /// Release worker sessions this many seconds after the last completed request
    #[arg(long, default_value_t=300, value_parser=clap::value_parser!(u64).range(1..), requires="worker_dir")]
    idle_seconds: u64,
    #[arg(long, hide = true, requires = "worker_dir")]
    serve: Option<String>,
    /// JPEG or PNG files (NEFs with --extract-previews)
    #[arg(required_unless_present_any = ["manifest","resolve_place","batch"])]
    images: Vec<PathBuf>,
}

fn verify(path: &Path, expected: &str) -> Result<()> {
    let mut hash = Sha256::new();
    io::copy(
        &mut File::open(path).with_context(|| path.display().to_string())?,
        &mut hash,
    )?;
    ensure!(
        format!("{:x}", hash.finalize()) == expected,
        "SHA-256 mismatch for {}",
        path.display()
    );
    Ok(())
}

fn model(root: &Path, half: bool) -> Result<PathBuf> {
    models::encoder(root, if half { Backend::Cuda16 } else { Backend::Cpu })
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}

fn session(graph: &Path, backend: Backend) -> Result<Session> {
    let mut builder = Session::builder()?;
    if matches!(backend, Backend::Coreml | Backend::CoremlGpu) {
        use ort::execution_providers::coreml::{
            CoreMLComputeUnits, CoreMLExecutionProvider, CoreMLModelFormat,
        };
        ensure!(cfg!(target_os = "macos"), "Core ML requires macOS");
        let units = if backend == Backend::CoremlGpu {
            CoreMLComputeUnits::CPUAndGPU
        } else {
            CoreMLComputeUnits::All
        };
        builder = builder.with_execution_providers([CoreMLExecutionProvider::default()
            .with_model_format(CoreMLModelFormat::MLProgram)
            .with_static_input_shapes(true)
            .with_compute_units(units)
            .build()
            .error_on_failure()])?;
    } else if backend != Backend::Cpu {
        builder = builder.with_execution_providers([CUDAExecutionProvider::default()
            .with_conv_algorithm_search(CuDNNConvAlgorithmSearch::Heuristic)
            .build()
            .error_on_failure()])?;
    }
    Ok(builder.commit_from_file(graph)?)
}
fn encode(
    session: &mut Session,
    n: usize,
    batch: &[f32],
    reduced: Option<&[f16]>,
) -> Result<Vec<f32>> {
    let shape = [n, 3, SIDE, SIDE];

    let outputs = if let Some(data) = reduced {
        session.run(ort::inputs!["image"=>TensorRef::from_array_view((shape,data))?])?
    } else {
        session.run(ort::inputs!["image"=>TensorRef::from_array_view((shape,batch))?])?
    };
    let embedding = &outputs["embedding"];
    let (dims, values) = if reduced.is_some() {
        let (dims, v) = embedding.try_extract_tensor::<f16>()?;
        (dims, v.iter().map(|x| x.to_f32()).collect())
    } else {
        let (dims, v) = embedding.try_extract_tensor::<f32>()?;
        (dims, v.to_vec())
    };
    ensure!(**dims == [n as i64, DIM as i64], "Unexpected output shape");
    Ok(values)
}
fn main() -> Result<()> {
    let args = Args::parse();
    if let Some(action) = args.command {
        return match action {
            Action::Analyze(opts) => analyze::run(opts),
            Action::Verdict(opts) => replay::run(opts, None),
            Action::Evaluate(opts) => replay::evaluate(opts),
            Action::Review(opts) => feedback::run(opts),
            Action::Models(action) => models::run(action),
            Action::Doctor(opts) => models::doctor(opts),
        };
    }
    if let Some(dir) = args.batch {
        return batch::run(&dir);
    }
    if let Some(term) = &args.resolve_place {
        return place::run(term, &args.place_cache, args.online, args.area_only);
    }
    if args.worker_dir.is_some() {
        return worker::dispatch(args);
    }
    run(args, &mut None)
}

struct Engine {
    bundle: Bundle,
    encoder: Session,
    detector: detect::Detector,
}

fn run(args: Args, cache: &mut Option<Engine>) -> Result<()> {
    let start = Instant::now();
    if let Some(dir) = args.extract_previews {
        return preview::extract(dir, input::entries(args.manifest.as_deref(), &args.images)?);
    }
    let photos = input::load(
        args.manifest.as_deref(),
        &args.images,
        args.occurrences.as_deref(),
    )?;
    if let Some(dir) = &args.report {
        ensure!(!dir.exists(), "Choose a new report directory");
        ensure!(
            !args.overlays.as_ref().is_some_and(|p| p.starts_with(dir)),
            "Keep --overlays outside the new report directory"
        );
    }
    let encoder_backend = match args.backend {
        Backend::Coreml | Backend::CoremlGpu => {
            ensure!(args.detector.is_some(), "Core ML requires --detector");
            Backend::Cpu
        }
        backend => backend,
    };
    let half = args.backend == Backend::Cuda16;
    let runtime = std::env::var("ORT_DYLIB_PATH").with_context(|| {
        format!("Set ORT_DYLIB_PATH to the ONNX Runtime {RUNTIME_RELEASE} shared library")
    })?;
    ensure!(
        Path::new(&runtime).is_absolute() && Path::new(&runtime).is_file(),
        "ORT_DYLIB_PATH must point to an existing absolute library path"
    );
    if let Some(kind) = args.detector {
        let reused = cache.is_some();
        if !reused {
            let graph = model(&args.models, half)?;
            *cache = Some(Engine {
                bundle: Bundle::load(&args.bundle).context("Reading species bundle")?,
                encoder: session(&graph, encoder_backend)?,
                detector: detect::Detector::load(
                    &args.detector_dir,
                    kind,
                    args.backend,
                    args.threshold,
                    args.tile_size,
                    args.recovery_threshold,
                )?,
            });
        }
        if let Some(dir) = &args.report {
            review::prepare(dir)?;
        }
        return regions::run(&args, &photos, cache.as_mut().unwrap(), start, reused);
    }
    let verification = Instant::now();
    let graph = model(&args.models, half)?;
    let verify_ms = ms(verification);
    let bundle = Bundle::load(&args.bundle).context("Reading species bundle")?;
    let load = Instant::now();
    let mut session = session(&graph, encoder_backend)?;
    let session_ms = ms(load);
    let startup_ms = ms(start);
    if let Some(dir) = &args.report {
        review::prepare(dir)?;
    }
    let n = photos.len();
    let mut dimensions = Vec::new();
    let mut batch = Vec::with_capacity(n * 3 * SIDE * SIDE);
    let (mut decode_ms, mut preprocess_ms) = (0., 0.);
    for photo in &photos {
        let path = &photo.path;
        let t = Instant::now();
        let image = preprocess::decode(path).with_context(|| path.display().to_string())?;
        dimensions.push((image.width(), image.height()));
        decode_ms += ms(t);
        let t = Instant::now();
        preprocess::append(image, &mut batch);
        preprocess_ms += ms(t);
    }
    let t = Instant::now();
    let reduced = half.then(|| batch.iter().copied().map(f16::from_f32).collect::<Vec<_>>());
    preprocess_ms += ms(t);
    let mut infer = || encode(&mut session, n, &batch, reduced.as_deref());
    let t = Instant::now();
    let vectors = infer()?;
    let first_inference_ms = ms(t);
    let warm_batch_ms = if args.benchmark > 0 {
        infer()?;
        infer()?;
        let t = Instant::now();
        for _ in 0..args.benchmark {
            infer()?;
        }
        Some(ms(t) / args.benchmark as f64)
    } else {
        None
    };
    let t = Instant::now();
    let mut results = Vec::new();
    let mut features = Vec::new();
    for ((photo, vector), (w, h)) in photos.iter().zip(vectors.chunks_exact(DIM)).zip(dimensions) {
        let ranking = bundle.rank(
            vector,
            &photo.occurrence.names,
            photo.occurrence.missing_factor(),
        )?;
        let mut row = json!({"non_bird":ranking.competition,"file":photo.path,"width":w,"height":h,"regions":[],"suggestions":ranking.visual,"weighted":ranking.weighted});
        features.push(burst::Features {
            scene: ranking.vector,
            subject: None,
        });
        if args.embeddings {
            row["embedding"] = json!(vector);
        }
        results.push(row);
    }
    let report = json!({
        "model_revision":REVISION,"non_bird_vectors_sha256":bundle.competitor_hash(),"taxonomy_revision":bundle.revision(),
        "backend":args.backend.to_possible_value().unwrap().get_name(),
        "timing_ms":{"startup":startup_ms,"model_verify":verify_ms,"session":session_ms,
            "decode":decode_ms,"preprocess":preprocess_ms,"first_inference":first_inference_ms,
            "warm_batch":warm_batch_ms,"ranking_and_results":ms(t)},
        "warm_images_per_second":warm_batch_ms.map(|v|1000.*n as f64/v),
        "results":results
    });
    review::finish(&args, &photos, &features, report)
}
