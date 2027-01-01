use crate::{batch, models};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::SystemTime,
};

#[derive(Clone, clap::Args)]
pub struct AnalyzeOptions {
    /// JPEG, PNG or Nikon NEF files, or directories
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    /// Include subdirectories
    #[arg(short, long)]
    recursive: bool,
    /// New report directory (default birdpipe-<timestamp> in current directory)
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Use monthly occurrence counts for this place
    #[arg(long)]
    place: Option<String>,
    /// Allow geocoding and GBIF lookups if the place isn't cached
    #[arg(long, requires = "place", conflicts_with = "offline")]
    online: bool,
    /// Disable automatic model downloads and online place lookup
    #[arg(long)]
    offline: bool,
    /// Leave the report closed
    #[arg(long)]
    no_open: bool,
    /// Suppress progress messages, keeping warnings, errors and the report path
    #[arg(short, long)]
    quiet: bool,
    /// Split into reports of at most N photos (default: one report for all photos)
    #[arg(long,value_parser=clap::value_parser!(u32).range(1..))]
    batch_size: Option<u32>,
    /// Region detector for all photos in this run
    #[arg(long, value_enum, default_value = "rfdetr")]
    detector: crate::detect::Kind,
    /// Use a locally prepared species bundle instead of the release bundle
    #[arg(long)]
    bundle: Option<PathBuf>,
    #[command(flatten)]
    models: models::Options,
}

fn extension(p: &Path) -> String {
    p.extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}
fn collect(p: &Path, recursive: bool, out: &mut Vec<PathBuf>) -> Result<()> {
    if p.is_file() {
        ensure!(
            matches!(extension(p).as_str(), "jpg" | "jpeg" | "png" | "nef"),
            "Unsupported photo {}",
            p.display()
        );
        out.push(p.into());
        return Ok(());
    }
    if p.join(".birdpipe").exists()
        || (p.join("index.html").exists()
            && (p.join("reports.html").exists() || p.join("results.json").exists()))
    {
        return Ok(());
    }
    for entry in fs::read_dir(p).with_context(|| format!("Reading {}", p.display()))? {
        let entry = entry?;
        let t = entry.file_type()?;
        let child = entry.path();
        if (recursive && t.is_dir() && !child.is_symlink())
            || (t.is_file() && matches!(extension(&child).as_str(), "jpg" | "jpeg" | "png" | "nef"))
        {
            collect(&child, recursive, out)?;
        }
    }
    Ok(())
}
fn photo(p: &Path, id: usize) -> Result<Value> {
    let path = p.to_str().context("Non-UTF8 photo path")?;
    let name = p
        .file_name()
        .and_then(|f| f.to_str())
        .context("Missing filename")?;
    let mut row =
        json!({"id":format!("{id:06}-{name}"),"stream":p.parent().and_then(Path::to_str)});
    if extension(p) == "nef" {
        row["original"] = json!(path)
    } else if let Err(e) = image::image_dimensions(p) {
        eprintln!("Skipping {path}: {e}");
        row["error"] = json!(format!("{path}: {e}"));
    } else {
        row["file"] = json!(path)
    }
    Ok(row)
}

pub(crate) fn wait_for_report(
    child: &mut std::process::Child,
    report: &Path,
    total: usize,
) -> Result<std::process::ExitStatus> {
    use std::{io::IsTerminal, time::Duration};
    let path = report.join(".progress");
    let terminal = std::io::stderr().is_terminal();
    let mut last = 0;
    eprintln!("Analyzing {total} photos...");
    loop {
        if let Some(status) = child.try_wait()? {
            if terminal && last > 0 {
                eprintln!();
            }
            return Ok(status);
        }
        // Opening the file gets the current length even while the worker
        // still holds its write handle on Windows.
        if let Ok(meta) = fs::File::open(&path).and_then(|f| f.metadata()) {
            let n = meta.len() as usize;
            if n > last && n <= total {
                let pct = 100 * n / total;
                if terminal {
                    eprint!("\rAnalyzing {n}/{total} ({pct}%)");
                } else if last == 0 || n == total || pct / 5 > (100 * last / total) / 5 {
                    eprintln!("Analyzing {n}/{total} ({pct}%)");
                }
                last = n;
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn report_path(output: &Path, single: bool) -> PathBuf {
    if single {
        output.join("000001").join("report").join("index.html")
    } else {
        output.join("index.html")
    }
}

pub fn run(opts: AnalyzeOptions) -> Result<()> {
    let mut files = Vec::new();
    for p in &opts.inputs {
        collect(&std::path::absolute(p)?, opts.recursive, &mut files)?;
    }
    files.sort();
    files.dedup();
    ensure!(!files.is_empty(), "No JPEG, PNG or NEF photos found");
    let output = std::path::absolute(opts.output.unwrap_or_else(|| {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        format!("birdpipe-{}", now.as_millis()).into()
    }))?;
    ensure!(
        !output.try_exists()?,
        "Choose a new report directory. {} exists",
        output.display()
    );
    if !opts.quiet {
        eprintln!("Found {} photos", files.len());
    }
    let (mut layout, backend) = opts.models.resolve()?;
    if !opts.quiet {
        eprintln!("Backend {backend:?}, detector {:?}", opts.detector);
    }
    ensure!(
        layout.runtime.is_absolute() && layout.runtime.is_file(),
        "ONNX Runtime missing at {}. Set ORT_DYLIB_PATH or see SETUP.md",
        layout.runtime.display()
    );
    if let Some(dir) = &opts.bundle {
        layout.bundle = std::path::absolute(dir)?;
    }
    models::prepare_analysis(
        &layout,
        backend,
        opts.detector,
        opts.bundle.is_some(),
        !opts.offline,
        opts.quiet,
    )?;
    let backend = clap::ValueEnum::to_possible_value(&backend).unwrap();
    let backend = backend.get_name();
    fs::create_dir_all(output.parent().context("Invalid output path")?)?;
    fs::create_dir(&output)?;
    fs::write(output.join(".birdpipe"), "1")?;
    let size = opts.batch_size.map_or(files.len(), |n| n as usize);
    let batches = files.chunks(size);
    let count = batches.len();
    let mut done = 0usize;
    for (i, batch) in batches.enumerate() {
        let dir = output.join(format!("{:06}", i + 1));
        fs::create_dir(&dir)?;
        if !opts.quiet {
            if count > 1 {
                eprintln!("Batch {}/{count} ({} photos)", i + 1, batch.len());
            }
            eprintln!("Preparing photos...");
        }
        let photos = batch
            .iter()
            .enumerate()
            .map(|(j, p)| photo(p, i * size + j + 1))
            .collect::<Result<Vec<_>>>()?;
        let job = json!({"mode":"standalone","showProgress":!opts.quiet,"backend":backend,"detector":opts.detector,"place":opts.place,"online":opts.online,"photos":photos});
        fs::write(dir.join("job.json"), serde_json::to_vec_pretty(&job)?)?;
        batch::run_with(&dir, Some(&layout))
            .with_context(|| format!("Processing {}", dir.display()))?;
        if let Ok(w) = fs::read_to_string(dir.join("place-warning.txt")) {
            eprintln!("{w}")
        }
        done += fs::read_to_string(dir.join("processed.txt"))?.parse::<usize>()?;
        if !opts.quiet {
            eprintln!("Analyzed {done} of {} photos", files.len());
        }
    }
    let report = report_path(&output, count == 1 && done == files.len());
    println!("{}", report.display());
    if !opts.no_open {
        let opener = if cfg!(windows) {
            "explorer.exe"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        if let Err(e) = Command::new(opener).arg(&report).spawn() {
            eprintln!("Could not open report: {e}")
        }
    }
    ensure!(
        done == files.len(),
        "{} photos skipped. See the report for details",
        files.len() - done
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    #[test]
    fn report_paths_use_native_separators() -> Result<()> {
        let root = std::path::absolute("results/my shoot")?;
        for single in [true, false] {
            let path = report_path(&root, single);
            let expected = if single {
                ["000001", "report", "index.html"].join(std::path::MAIN_SEPARATOR_STR)
            } else {
                "index.html".to_owned()
            };
            assert_eq!(path.strip_prefix(&root)?.as_os_str(), expected.as_str());
            #[cfg(windows)]
            assert!(!path.to_string_lossy().contains('/'));
        }
        Ok(())
    }

    #[test]
    fn one_report_unless_explicitly_split() {
        for (extra, expected, quiet) in [
            (vec![], None, false),
            (vec!["--batch-size", "50", "-q"], Some(50), true),
            (vec!["--quiet"], None, true),
        ] {
            let args = crate::Args::try_parse_from(
                ["birdpipe", "analyze", "folder"].into_iter().chain(extra),
            )
            .unwrap();
            let Some(crate::Action::Analyze(opts)) = args.command else {
                panic!()
            };
            assert_eq!(opts.detector, crate::detect::Kind::Rfdetr);
            assert_eq!(opts.batch_size, expected);
            assert_eq!(opts.quiet, quiet);
        }
    }

    #[test]
    fn command_lines() {
        for args in [
            "analyze folder --no-open",
            "analyze folder --backend coreml --detector rfdetr --bundle birds",
            "analyze folder --detector faster",
            "--backend coreml-gpu --detector mask photo.jpg",
            "review folder --no-open --bundle birds",
            "verdict results --check",
            "replay results --output new",
            "evaluate results --labels curated.csv --check",
            "models install --encoder-only",
            "models update --offline",
            "doctor",
            "--batch run",
            "photo.jpg",
        ] {
            assert!(
                crate::Args::try_parse_from(
                    std::iter::once("birdpipe").chain(args.split_whitespace())
                )
                .is_ok(),
                "{args}"
            );
        }
        for args in [
            "analyze",
            "analyze x --batch-size 0",
            "analyze x --detector unknown",
            "analyze x --place Utah --offline --online",
        ] {
            assert!(
                crate::Args::try_parse_from(
                    std::iter::once("birdpipe").chain(args.split_whitespace())
                )
                .is_err()
            );
        }
    }
    #[test]
    fn mixed_scan_excludes_reports() -> Result<()> {
        let root = std::env::temp_dir().join(format!("birdpipe-scan-{}", std::process::id()));
        fs::create_dir_all(root.join("sub"))?;
        fs::create_dir_all(root.join("old"))?;
        for p in [
            "a.NEF",
            "a.txt",
            "sub/b.JpEg",
            "old/.birdpipe",
            "old/overlay.png",
        ] {
            fs::write(root.join(p), "")?;
        }
        let mut v = vec![];
        collect(&root, false, &mut v)?;
        assert_eq!(v, vec![root.join("a.NEF")]);
        assert!(photo(&v[0], 1)?["original"].is_string());
        v.clear();
        collect(&root, true, &mut v)?;
        v.sort();
        assert_eq!(v, vec![root.join("a.NEF"), root.join("sub/b.JpEg")]);
        assert!(photo(&v[1], 2)?["error"].is_string());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
