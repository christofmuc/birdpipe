//! Host-independent Lightroom job processing. The only program we launch is
//! this executable. A job cannot supply a launcher, library path or command.
mod evaluation;
mod summary;
#[cfg(test)]
mod tests;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    env,
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Job {
    mode: String,
    #[serde(default)]
    show_progress: bool,
    backend: String,
    #[serde(default)]
    detector: crate::detect::Kind,
    photos: Vec<Value>,
    #[serde(default)]
    trial: bool,
    #[serde(default)]
    compare: bool,
    #[serde(default)]
    canceled: bool,
    #[serde(default)]
    online: bool,
    place: Option<String>,
    keyword_root: Option<String>,
    started: Option<String>,
    render_seconds: Option<f64>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Install {
    models: Option<PathBuf>,
    bundle: Option<PathBuf>,
    detector_dir: Option<PathBuf>,
    runtime: Option<PathBuf>,
    library_dirs: Vec<PathBuf>,
    cache: Option<PathBuf>,
    cuda_cache: Option<PathBuf>,
}
pub(crate) fn cache_dir() -> Result<PathBuf> {
    if cfg!(windows) {
        return Ok(
            PathBuf::from(env::var_os("LOCALAPPDATA").context("Missing LOCALAPPDATA")?)
                .join("Birdpipe"),
        );
    }
    let home = PathBuf::from(env::var_os("HOME").context("Missing HOME")?);
    Ok(home.join(if cfg!(target_os = "macos") {
        "Library/Caches/Birdpipe"
    } else {
        ".cache/birdpipe"
    }))
}
pub(crate) struct Layout {
    pub models: PathBuf,
    pub bundle: PathBuf,
    pub detector: PathBuf,
    pub runtime: PathBuf,
    pub cache: PathBuf,
    pub libraries: Vec<PathBuf>,
    cuda_cache: PathBuf,
    base: PathBuf,
}
impl Layout {
    pub fn load(root: Option<&Path>, standalone: bool) -> Result<Self> {
        let exe = env::current_exe()?;
        let base = exe.parent().unwrap();
        let config = base.join("birdpipe.json");
        let install: Install = if config.try_exists()? {
            serde_json::from_slice(&fs::read(config)?)
                .context("Reading birdpipe.json beside the executable")?
        } else {
            Install::default()
        };
        let cache = match install.cache {
            Some(p) => base.join(p),
            None => cache_dir()?,
        };
        let assets = base.join("assets");

        let runtime = install
            .runtime
            .map(|p| base.join(p))
            .or_else(|| env::var_os("ORT_DYLIB_PATH").map(PathBuf::from))
            .unwrap_or_else(|| {
                let library = format!(
                    "{}onnxruntime{}",
                    env::consts::DLL_PREFIX,
                    env::consts::DLL_SUFFIX
                );
                let bundled = assets
                    .join("onnxruntime")
                    .join(crate::RUNTIME_RELEASE)
                    .join("lib")
                    .join(&library);
                if bundled.is_file() {
                    bundled
                } else {
                    base.join(library)
                }
            });
        let mut libraries: Vec<_> = install.library_dirs.iter().map(|p| base.join(p)).collect();
        if let Some(parent) = runtime.parent() {
            libraries.push(parent.into())
        }
        libraries.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
        let cuda_cache = install
            .cuda_cache
            .map_or_else(|| cache.join("cuda-cache"), |p| base.join(p));
        let resolve = |configured: Option<PathBuf>, suffix: &str| {
            if let Some(root) = root {
                return root.join(suffix);
            }
            if let Some(p) = configured {
                return base.join(p);
            }
            if standalone {
                return cache.join("Models").join(suffix);
            }
            assets.join(suffix)
        };
        Ok(Self {
            models: resolve(install.models, "models"),
            bundle: resolve(install.bundle, "birds"),
            detector: resolve(install.detector_dir, ""),
            runtime,
            cache,
            libraries,
            cuda_cache,
            base: base.into(),
        })
    }
}

fn engine(dir: &Path, job: &Job, layout: &Layout) -> Result<()> {
    let cache = &layout.cache;
    let mut cmd = Command::new(env::current_exe()?);
    cmd.env("PATH", env::join_paths(&layout.libraries)?)
        .env("ORT_DYLIB_PATH", &layout.runtime)
        .arg("--models")
        .arg(&layout.models)
        .arg("--bundle")
        .arg(&layout.bundle)
        .arg("--detector-dir")
        .arg(&layout.detector)
        .args([
            "--backend",
            &job.backend,
            "--detector",
            clap::ValueEnum::to_possible_value(&job.detector)
                .unwrap()
                .get_name(),
            "--recovery-threshold",
            "0.15",
        ])
        .arg("--manifest")
        .arg(dir.join("manifest.json"))
        .arg("--report")
        .arg(dir.join("report"))
        .arg("--worker-dir")
        .arg(cache.join("Workers"));
    if matches!(job.backend.as_str(), "cuda" | "cuda16") {
        let cuda = &layout.cuda_cache;
        fs::create_dir_all(cuda)?;
        cmd.env("CUDA_CACHE_PATH", cuda)
            .env("CUDA_CACHE_MAXSIZE", "1073741824");
    }
    if let Some(term) = &job.place {
        let mut roots = vec![cache.join("Places")];
        if cfg!(windows) {
            roots.push(cache.join("../BIDPIPE/Places"));
        }
        roots.push(layout.base.join("Places"));
        match crate::place::counts(term, &roots, job.online) {
            Ok(path) => {
                fs::write(
                    dir.join("place-source.txt"),
                    path.to_string_lossy().as_bytes(),
                )?;
                fs::copy(path, dir.join("place.json"))?;
                cmd.arg("--occurrences").arg(dir.join("place.json"));
            }
            Err(err) => fs::write(
                dir.join("place-warning.txt"),
                format!("Visual only. {err:#}"),
            )?,
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // The worker can outlive both this process and its engine client.
        // Keep the original caller's capture pipes out of both children.
        crate::worker::detach_pipes()?;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(File::create(dir.join("engine.log"))?)
        .spawn()?;
    let status = if job.mode == "standalone" && job.show_progress {
        let total = job.photos.iter().filter(|p| p["file"].is_string()).count();
        crate::analyze::wait_for_report(&mut child, &dir.join("report"), total)?
    } else {
        child.wait()?
    };
    ensure!(status.success(), "Engine failed ({status}). See engine.log");
    Ok(())
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn read(path: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
fn save(path: &Path, v: &Value) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(v)?)?;
    Ok(())
}
fn manifest(dir: &Path, name: &str, items: &[Value]) -> Result<PathBuf> {
    let path = dir.join(name);
    save(&path, &json!({"version":1,"photos":items}))?;
    Ok(path)
}
// Explicit allowlist prevents catalog labels from leaking into inference.
fn inputs(job: &Job, field: &str) -> Vec<Value> {
    job.photos
        .iter()
        .filter(|p| !text(&p[field]).is_empty())
        .map(|p| {
            json!({
            "id":p["id"],"file":p[field],"stream":p["stream"],
            "metadata":p.get("metadata").cloned().unwrap_or_else(||json!({}))
            })
        })
        .collect()
}
fn extract(dir: &Path, job: &mut Job) -> Result<()> {
    let sources = inputs(job, "original");
    let previews = dir.join("previews");
    let mut rows = HashMap::new();
    if !sources.is_empty() {
        let path = manifest(dir, "sources.json", &sources)?;
        let result =
            crate::preview::extract(previews.clone(), crate::input::entries(Some(&path), &[])?);
        if let Err(e) = result {
            fs::write(dir.join("extract.log"), format!("{e:#}"))?;
            if !previews.join("extraction.json").exists() || previews.join("manifest.json").exists()
            {
                return Err(e);
            }
        }
        for r in list(&read(&previews.join("extraction.json"))?) {
            rows.insert(text(&r["id"]).to_owned(), r.clone());
        }
    }
    for p in &mut job.photos {
        if p["file"].is_string() {
            continue;
        }
        let row = rows.remove(text(&p["id"])).unwrap_or_default();
        p["extraction_ms"] = row["extraction_ms"].clone();
        if let Some(file) = row["file"].as_str() {
            p["file"] = json!(previews.join(file));
            p["metadata"] = row["metadata"].clone();
        } else if p["error"].is_null() {
            p["error"] = json!(
                row["error"]
                    .as_str()
                    .unwrap_or("No original path available")
            )
        }
    }
    Ok(())
}

pub fn run(dir: &Path) -> Result<()> {
    run_with(dir, None)
}
pub(crate) fn run_with(dir: &Path, layout: Option<&Layout>) -> Result<()> {
    let result = process(dir, layout);
    if let Err(e) = &result {
        let _ = fs::write(dir.join("runner.log"), format!("{e:#}"));
    }
    result
}
fn process(dir: &Path, layout: Option<&Layout>) -> Result<()> {
    let dir = std::path::absolute(dir)?;
    let name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .context("Expected numbered batch")?;
    ensure!(
        name.bytes().all(|b| b.is_ascii_digit()),
        "Expected numbered batch"
    );
    let mut job: Job =
        serde_json::from_slice(&fs::read(dir.join("job.json"))?).context("Reading job.json")?;
    ensure!(
        !job.canceled && !job.photos.is_empty(),
        "Canceled or empty job"
    );
    ensure!(
        (matches!(job.mode.as_str(), "embedded" | "lightroom")
            || (layout.is_some() && job.mode == "standalone"))
            && <crate::Backend as clap::ValueEnum>::from_str(&job.backend, false).is_ok(),
        "Unknown mode or backend"
    );
    ensure!(
        !job.compare || (job.trial && dir.parent().unwrap().ends_with(&job.mode)),
        "Invalid paired trial"
    );
    let embedded = job.mode == "embedded";
    let mixed = job.mode == "standalone";
    let mut ids = HashSet::new();
    for p in &job.photos {
        let id = text(&p["id"]);
        ensure!(
            !id.is_empty() && ids.insert(id),
            "Missing or duplicate photo ID"
        );
        ensure!(
            !embedded || p["file"].is_null(),
            "Embedded inputs must use original"
        );
    }
    let _lock =
        File::create_new(dir.join("batch.started")).context("Use a fresh batch directory")?;
    if embedded || mixed {
        extract(&dir, &mut job)?
    }
    if !embedded && !mixed {
        for photo in &mut job.photos {
            if !Path::new(text(&photo["file"])).is_file() {
                photo["file"] = Value::Null;
                if photo["error"].is_null() {
                    photo["error"] = json!("Lightroom render missing");
                }
            }
        }
    }
    let mut photos = inputs(&job, "file");
    let start = Instant::now();
    let mut report = json!({"results":[]});
    if !photos.is_empty() {
        manifest(&dir, "manifest.json", &photos)?;
        let desktop;
        let layout = match layout {
            Some(l) => l,
            None => {
                desktop = Layout::load(None, false)?;
                &desktop
            }
        };
        engine(&dir, &job, layout)?;
        report = read(&dir.join("report/results.json"))?;
        let results = list(&report["results"]);
        ensure!(
            report["version"] == 1 && results.len() == photos.len(),
            "Incomplete report"
        );
        for (photo, r) in photos.iter_mut().zip(results) {
            let image = Path::new(text(&r["report_image"]));
            ensure!(
                photo["id"] == r["photo_id"]
                    && image.starts_with("photos")
                    && image
                        .components()
                        .all(|c| matches!(c, std::path::Component::Normal(_)))
                    && dir.join("report").join(image).is_file(),
                "Missing or mismatched report photo"
            );
            photo["file"] = json!(Path::new("report").join(image));
        }
        manifest(&dir, "manifest.json", &photos)?;
        let previews = dir.join("previews");
        if (embedded || mixed) && previews.join("manifest.json").is_file() {
            fs::remove_file(dir.join("previews/manifest.json"))?;
            for p in &job.photos {
                if let Some(path) = p["file"]
                    .as_str()
                    .map(Path::new)
                    .filter(|p| p.parent() == Some(&previews))
                {
                    fs::remove_file(path)?;
                }
            }
        }
        if job.place.is_some()
            && !dir.join("place-warning.txt").exists()
            && !results
                .iter()
                .any(|r| r["occurrence"]["status"] == "available")
        {
            fs::write(
                dir.join("place-warning.txt"),
                "Visual only. No matching monthly data for these photos.",
            )?;
        }
    }
    summary::finish(&dir, &job, &report, start.elapsed().as_secs_f64())?;
    fs::write(dir.join("processed.txt"), photos.len().to_string())?;
    Ok(())
}
