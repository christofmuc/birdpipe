use crate::{Backend, batch::Layout, verify};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, clap::Subcommand)]
pub enum Action {
    /// Download BioCLIP and RF-DETR. Add --from to import prepared bundles
    Install(Install),
    /// Repair files to match this Birdpipe release
    Update(Install),
    /// Verify the selected files without network access
    Status(Options),
}

#[derive(Clone, clap::Args)]
pub struct Options {
    /// Root containing models/, birds/ and detector graphs
    #[arg(long)]
    pub model_dir: Option<PathBuf>,
    /// Default to CUDA16 with a detected Windows CUDA stack, otherwise CPU
    #[arg(long)]
    pub backend: Option<Backend>,
}
#[derive(Clone, clap::Args)]
pub struct Install {
    #[command(flatten)]
    opts: Options,
    /// Directory containing pinned birds/ bundles and optional local model files
    #[arg(long)]
    from: Option<PathBuf>,
    /// Install just the public BioCLIP encoder
    #[arg(long)]
    encoder_only: bool,
    /// Import only, never connect to Hugging Face
    #[arg(long)]
    offline: bool,
}

#[derive(Deserialize)]
struct Manifest {
    version: u32,
    files: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    path: String,
    size: u64,
    sha256: String,
    url: Option<String>,
    #[serde(default)]
    optional: bool,
}
impl Asset {
    fn dest(&self, l: &Layout) -> PathBuf {
        if let Some(p) = self.path.strip_prefix("models/") {
            l.models.join(p)
        } else if let Some(p) = self.path.strip_prefix("birds/") {
            l.bundle.join(p)
        } else {
            l.detector.join(&self.path)
        }
    }
    fn sized(&self, p: &Path) -> bool {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.len() == self.size)
    }
    fn check(&self, p: &Path) -> Result<()> {
        ensure!(self.sized(p), "Missing or wrong size: {}", p.display());
        verify(p, &self.sha256)
    }

    fn fetch(&self, part: &Path, url: &str, quiet: bool) -> Result<()> {
        let start = match fs::metadata(part) {
            Ok(m) if m.len() < self.size => m.len(),
            Ok(m) if m.len() == self.size && self.check(part).is_ok() => return Ok(()),
            _ => 0,
        };
        if !quiet {
            eprintln!("Downloading {} ({start}/{} bytes)", self.path, self.size);
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(90)))
            .timeout_recv_body(Some(Duration::from_secs(1800)))
            .build()
            .into();
        let mut req = agent.get(url).header("Accept-Encoding", "identity");
        if start > 0 {
            req = req.header("Range", format!("bytes={start}-"));
        }
        let mut res = req.call()?;
        let status = res.status().as_u16();
        let range = res
            .headers()
            .get("Content-Range")
            .map(|v| v.to_str())
            .transpose()?
            .map(String::from);
        self.receive(
            part,
            start,
            status,
            range.as_deref(),
            res.body_mut().as_reader(),
            quiet,
        )
    }
    fn receive(
        &self,
        part: &Path,
        start: u64,
        status: u16,
        range: Option<&str>,
        body: impl Read,
        quiet: bool,
    ) -> Result<()> {
        let offset = match status {
            200 => 0,
            206 => {
                let expected = format!("bytes {start}-{}/{}", self.size - 1, self.size);
                ensure!(range == Some(&expected), "Unexpected Content-Range");
                start
            }
            _ => anyhow::bail!("Unexpected HTTP status {status}"),
        };
        let mut f = File::options()
            .create(true)
            .write(true)
            .truncate(offset == 0)
            .append(offset != 0)
            .open(part)?;
        ensure!(f.metadata()?.len() == offset, "Partial file changed");
        let mut body = body.take(self.size - offset + 1);
        let mut n = 0;
        loop {
            let bytes = io::copy(&mut body.by_ref().take(64 * 1024 * 1024), &mut f)?;
            if bytes == 0 {
                break;
            }
            n += bytes;
            if !quiet {
                eprintln!(
                    "{}  {} / {} MiB",
                    self.path,
                    (offset + n) >> 20,
                    self.size >> 20
                );
            }
        }
        ensure!(
            offset + n == self.size,
            "Unexpected length for {}. Run install again to retry.",
            self.path
        );
        f.sync_all()?;
        Ok(())
    }
    fn install(&self, dest: &Path, source: Option<&Path>, quiet: bool) -> Result<()> {
        fs::create_dir_all(dest.parent().unwrap())?;
        let part = dest.with_added_extension("part");
        if let Some(src) = source {
            if !quiet {
                eprintln!("Importing {}", src.display());
            }
            fs::copy(src, &part)?;
        } else {
            self.fetch(&part, self.url.as_deref().context("No public URL")?, quiet)?;
        }
        if let Err(e) = self.check(&part) {
            fs::remove_file(&part)?;
            return Err(e);
        }
        fs::rename(part, dest)?;
        Ok(())
    }
}

fn manifest() -> Result<Manifest> {
    let m: Manifest = serde_json::from_str(include_str!("../models.json"))?;
    ensure!(m.version == 1, "Unknown asset manifest");
    Ok(m)
}

pub fn pinned_hash(path: &str) -> Result<String> {
    manifest()?
        .files
        .into_iter()
        .find(|a| a.path == path)
        .map(|a| a.sha256)
        .with_context(|| format!("Missing model pin for {path}"))
}

fn files(backend: Backend, encoder_only: bool) -> Result<Vec<Asset>> {
    let m = manifest()?;
    let prefix = if backend == Backend::Cuda16 {
        "models/fp16/"
    } else {
        "models/fp32/"
    };
    Ok(m.files
        .into_iter()
        .filter(|a| !a.optional)
        .filter(|a| a.path.starts_with(prefix) || (!encoder_only && !a.path.starts_with("models/")))
        .collect())
}
pub fn encoder(root: &Path, backend: Backend) -> Result<PathBuf> {
    let mut graph = None;
    for asset in files(backend, true)? {
        let path = root.join(
            asset
                .path
                .strip_prefix("models/")
                .context("Invalid encoder path")?,
        );
        asset.check(&path)?;
        if path.ends_with("encoder.onnx") {
            graph = Some(path)
        }
    }
    graph.context("Missing encoder in manifest")
}

impl Options {
    pub fn resolve(&self) -> Result<(Layout, Backend)> {
        let root = self
            .model_dir
            .as_ref()
            .map(std::path::absolute)
            .transpose()?;
        let layout = Layout::load(root.as_deref(), true)?;
        let backend = self.backend.unwrap_or_else(|| {
            let has = |file: &str| layout.libraries.iter().any(|d| d.join(file).is_file());
            if cfg!(windows)
                && has("onnxruntime_providers_cuda.dll")
                && has("cudnn64_9.dll")
                && has("cublas64_12.dll")
                && has("nvcuda.dll")
            {
                Backend::Cuda16
            } else {
                Backend::Cpu
            }
        });
        Ok((layout, backend))
    }
}
fn status(layout: &Layout, backend: Backend) -> Result<()> {
    let mut ok = true;
    for a in files(backend, false)? {
        let p = a.dest(layout);
        match a.check(&p) {
            Ok(()) => eprintln!("OK {}", p.display()),
            Err(e) => {
                ok = false;
                eprintln!("{e:#}");
            }
        }
    }
    ensure!(
        ok,
        "Run birdpipe models install --from <prepared-assets> with the same model options. See SETUP.md"
    );
    Ok(())
}
pub fn doctor(opts: Options) -> Result<()> {
    let (layout, backend) = opts.resolve()?;
    eprintln!("Backend {backend:?}");
    let version = crate::review::library_version(&layout.runtime);
    match &version {
        Ok(v) => eprintln!("ONNX Runtime {v} at {}", layout.runtime.display()),
        Err(e) => eprintln!("Cannot load {}: {e:#}", layout.runtime.display()),
    }
    let models = status(&layout, backend);
    ensure!(
        version? == crate::RUNTIME_RELEASE,
        "Expected ONNX Runtime {}",
        crate::RUNTIME_RELEASE
    );
    models
}

fn install_files(backend: Backend, encoder_only: bool, import: bool) -> Result<Vec<Asset>> {
    let mut assets = files(backend, encoder_only)?;
    if !import {
        // A public download must not depend on unpublished label bundles.
        assets.retain(|asset| asset.url.is_some());
    }
    Ok(assets)
}

pub fn run(action: Action) -> Result<()> {
    match action {
        Action::Status(opts) => {
            let (l, b) = opts.resolve()?;
            eprintln!("Backend {b:?}");
            status(&l, b)
        }
        Action::Install(i) | Action::Update(i) => {
            let (l, b) = i.opts.resolve()?;
            eprintln!("Backend {b:?}");
            prepare(
                &l,
                install_files(b, i.encoder_only, i.from.is_some())?,
                i.from.as_deref(),
                !i.offline,
                true,
                false,
            )?;
            if !i.encoder_only && i.from.is_none() {
                eprintln!(
                    "BioCLIP and RF-DETR ready. Species bundles are separate. Use models install --from <prepared-assets> or analyze --bundle <directory>."
                );
            }
            Ok(())
        }
    }
}

pub fn prepare_analysis(
    layout: &Layout,
    backend: Backend,
    detector: crate::detect::Kind,
    custom_bundle: bool,
    download: bool,
    quiet: bool,
) -> Result<()> {
    let (graph, _) = detector.graph(&layout.detector, backend)?;
    let mut assets = files(backend, true)?;
    if custom_bundle {
        // The worker verifies vectors against the user-supplied bundle manifest.
        ensure!(
            layout.bundle.join("bundle.json").is_file()
                && layout.bundle.join("vectors.f32").is_file(),
            "Missing bundle.json or vectors.f32 in {}",
            layout.bundle.display()
        );
    } else {
        assets.extend(
            manifest()?
                .files
                .into_iter()
                .filter(|a| a.path.starts_with("birds/") && !a.optional),
        );
    }
    if detector == crate::detect::Kind::Faster {
        // Faster R-CNN is a local export without an installer entry.
        ensure!(
            graph.is_file(),
            "Missing {}. See DETECTION.md",
            graph.display()
        );
    } else {
        assets.push(
            manifest()?
                .files
                .into_iter()
                .find(|a| a.dest(layout) == graph)
                .with_context(|| format!("Missing detector pin for {}", graph.display()))?,
        );
    }
    prepare(layout, assets, None, download, false, quiet)
}

// Inference verifies the graphs again when starting a worker. Avoid rereading
// gigabytes on every warm invocation. Explicit installs always verify all files.
fn prepare(
    l: &Layout,
    assets: Vec<Asset>,
    from: Option<&Path>,
    download: bool,
    verify_all: bool,
    quiet: bool,
) -> Result<()> {
    let ready = |a: &Asset| {
        let p = a.dest(l);
        if verify_all || a.path.ends_with("bundle.json") {
            a.check(&p).is_ok()
        } else {
            a.sized(&p)
        }
    };
    if !verify_all && assets.iter().all(ready) {
        return Ok(());
    }
    fs::create_dir_all(&l.models)?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(l.models.join(".install.lock"))?;
    lock.lock()?;
    let mut pending = Vec::new();
    let mut missing = Vec::new();
    for a in assets {
        let dest = a.dest(l);
        if ready(&a) {
            continue;
        }
        let source = from.map(|p| p.join(&a.path)).filter(|p| p.is_file());
        if let Some(p) = &source {
            a.check(p)?;
        } else if !download || a.url.is_none() || (!verify_all && dest.try_exists()?) {
            missing.push(a.path.clone());
            continue;
        }
        pending.push((a, dest, source));
    }
    if !missing.is_empty() {
        let hint = if missing.iter().any(|name| name.starts_with("birds/")) {
            "Import prepared bundles with birdpipe models install --from <prepared-assets> or use analyze --bundle <directory>."
        } else if missing.iter().any(|name| name.starts_with("mask")) {
            "Prepare the selected Mask R-CNN graph as described in DETECTION.md."
        } else {
            "Run birdpipe models install with the same backend and model directory."
        };
        anyhow::bail!(
            "Missing or invalid: {}. {hint} See SETUP.md",
            missing.join(", ")
        );
    }
    for (a, dest, src) in pending {
        a.install(&dest, src.as_deref(), quiet)
            .with_context(|| format!("Installing {}", dest.display()))?;
    }
    if !quiet {
        eprintln!("Encoder directory: {}", l.models.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    #[test]
    fn manifest_matches_inference() -> Result<()> {
        assert_eq!(pinned_hash("mask-coreml.onnx")?.len(), 64);
        assert_eq!(pinned_hash("rfdetr-seg-small.onnx")?.len(), 64);
        for (backend, len) in [
            (Backend::Cpu, 2),
            (Backend::Coreml, 2),
            (Backend::CoremlGpu, 2),
            (Backend::Cuda, 2),
            (Backend::Cuda16, 1),
        ] {
            let assets = files(backend, false)?;
            assert_eq!(assets.len(), len + 5);
            assert!(assets.iter().all(|a| !a.optional));
            for a in &assets {
                assert_eq!(a.sha256.len(), 64);
                if a.path == "rfdetr-seg-small.onnx" {
                    assert_eq!(
                        a.sha256,
                        crate::detect::Kind::Rfdetr
                            .graph(Path::new("."), backend)?
                            .1
                    );
                }
                if a.path.starts_with("models/") {
                    assert_eq!(
                        a.url.as_deref().unwrap(),
                        format!(
                            "https://huggingface.co/christofmuc/bioclip-2.5-vith14-onnx/resolve/{}/{}",
                            crate::REVISION,
                            &a.path[7..]
                        )
                    );
                }
            }
            assert_eq!(files(backend, true)?.len(), len);
        }
        Ok(())
    }
    #[test]
    fn public_install_includes_only_the_encoder_and_default_detector() -> Result<()> {
        for backend in [
            Backend::Cpu,
            Backend::Coreml,
            Backend::CoremlGpu,
            Backend::Cuda,
            Backend::Cuda16,
        ] {
            let public = install_files(backend, false, false)?;
            let encoder = install_files(backend, true, false)?;
            assert!(encoder.iter().all(|a| a.path.starts_with("models/")));
            assert_eq!(public.len(), encoder.len() + 1);
            assert!(public.iter().all(|a| {
                a.url
                    .as_deref()
                    .is_some_and(|url| url.starts_with("https://"))
            }));
            assert!(public.iter().any(|a| a.path == "rfdetr-seg-small.onnx"));
            let full = install_files(backend, false, true)?;
            assert_eq!(
                full.iter().filter(|a| a.path.starts_with("birds/")).count(),
                4
            );
            assert!(!full.iter().any(|a| a.path.starts_with("mask")));
        }
        Ok(())
    }

    #[test]
    fn offline_analysis_checks_only_the_selected_detector() -> Result<()> {
        let root = std::env::temp_dir().join(format!("birdpipe-preflight-{}", std::process::id()));
        fs::create_dir(&root)?;
        let layout = Layout::load(Some(&root), true)?;
        for (detector, wanted, unwanted) in [
            (
                crate::detect::Kind::Mask,
                "mask.onnx",
                "rfdetr-seg-small.onnx",
            ),
            (
                crate::detect::Kind::Rfdetr,
                "rfdetr-seg-small.onnx",
                "mask.onnx",
            ),
        ] {
            let error = prepare_analysis(&layout, Backend::Coreml, detector, false, false, true)
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(wanted) && !error.contains(unwanted),
                "{error}"
            );
            assert!(error.contains("birds/bundle.json"), "{error}");
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn resume_restart_verify_and_preserve_existing() -> Result<()> {
        let root = std::env::temp_dir().join(format!("birdpipe-install-{}", std::process::id()));
        fs::create_dir_all(&root)?;
        let dest = root.join("encoder");
        let part = dest.with_added_extension("part");
        let a = Asset {
            path: "test".into(),
            size: 6,
            sha256: format!("{:x}", Sha256::digest(b"abcdef")),
            url: None,
            optional: false,
        };
        assert!(a.receive(&part, 0, 200, None, &b"abc"[..], true).is_err());
        assert!(
            a.receive(&part, 3, 206, Some("bytes 1-3/6"), &b"def"[..], true)
                .is_err()
        );
        assert_eq!(fs::read(&part)?, b"abc");
        a.receive(&part, 3, 206, Some("bytes 3-5/6"), &b"def"[..], true)?;
        a.check(&part)?;
        a.receive(&part, 3, 200, None, &b"abcdef"[..], true)?;
        a.check(&part)?;
        let source = root.join("source");
        fs::write(&dest, "old")?;
        fs::write(&source, "xxxxxx")?;
        assert!(a.install(&dest, Some(&source), true).is_err());
        assert!(!part.exists());
        assert_eq!(fs::read(&dest)?, b"old");
        fs::write(&source, "abcdef")?;
        a.install(&dest, Some(&source), true)?;
        a.check(&dest)?;
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
