//! Offline replay. Inference and human labels must never be inputs to each other.
use crate::{evidence, feedback, review};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

mod evaluation;
mod regenerate;

#[derive(Clone, clap::Args)]
pub struct Options {
    /// Report directory, run, numbered batch or results.json
    input: PathBuf,
    /// Create a new standalone review report with these verdicts
    #[arg(long)]
    report: Option<PathBuf>,
    /// Import feedback from a reviewed copy with identical photos and boxes
    #[arg(long, requires = "report")]
    feedback_from: Option<PathBuf>,
    /// Write a new directory instead of printing JSON to stdout
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Fail if any saved verdict, review flag or supporting region decision differs
    #[arg(long)]
    check: bool,
    /// legacy-v1, regions-v1 or a TOML file for region fusion
    #[arg(long, default_value = "legacy-v1")]
    profile: PathBuf,
}
#[derive(Clone, clap::Args)]
pub struct Evaluation {
    #[command(flatten)]
    opts: Options,
    /// Reviewed run, observations.json or a photo_id,taxon_id CSV. Defaults to this report.
    #[arg(long)]
    labels: Option<PathBuf>,
}

pub fn evaluate(args: Evaluation) -> Result<()> {
    let source = args.labels.unwrap_or_else(|| args.opts.input.clone());
    run(args.opts, Some(source))
}

fn validate(row: &Value, legacy: bool) -> Result<()> {
    fn ranking(items: &Value) -> bool {
        items.as_array().is_some_and(|xs| {
            !xs.is_empty()
                && xs.iter().all(|s| {
                    s["id"].is_string()
                        && s["scientific"].is_string()
                        && s["score"]
                            .as_f64()
                            .is_some_and(|v| (0.0..=1.0).contains(&v))
                })
        })
    }
    ensure!(
        !legacy
            || (ranking(&row["suggestions"])
                && (row["weighted"].is_null() || ranking(&row["weighted"]))),
        "Invalid frame ranking"
    );
    let mut ids = HashSet::new();
    for r in row["regions"]
        .as_array()
        .context("Missing detector regions")?
    {
        ensure!(
            ids.insert(r["id"].as_u64().context("Invalid region ID")?)
                && r["flags"].is_array()
                && r["detection_score"].is_number()
                && r["center_distance"].is_number()
                && ranking(&r["original"])
                && [
                    "weighted",
                    "masked",
                    "masked_weighted",
                    "shadow",
                    "shadow_weighted"
                ]
                .iter()
                .all(|k| r[*k].is_null() || ranking(&r[*k])),
            "Invalid or duplicate region evidence"
        );
    }
    Ok(())
}

fn decision(row: &Value) -> Value {
    let mut v = json!({});
    for key in [
        "photo_id",
        "verdict",
        "clear_region",
        "needs_review",
        "review_reasons",
        "diagnostics",
        "frame_review_reasons",
        "suggestion_source",
    ] {
        v[key] = row[key].clone();
    }
    v["suggestion_id"] = row["suggestion"]["id"].clone();
    let regions: Vec<_> = row["regions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            json!({
            "id":r["id"],"suggestion_id":r["suggestion"]["id"],"source":r["suggestion_source"],
            "recovered":r["recovered"],"review_reasons":r["review_reasons"]
            })
        })
        .collect();
    v["regions"] = Value::Array(regions);
    v
}

fn replay(
    report: &Value,
    rows: &mut [Value],
    engine: Option<(&crate::profile::Profile, &crate::fusion::Matrix)>,
) -> Result<Value> {
    let saved = report["results"].as_array().context("Missing results")?;
    ensure!(
        !rows.is_empty() && rows.len() == saved.len(),
        "Incomplete evidence"
    );
    let mut seen = HashSet::new();
    let mut differences = vec![];
    let mut primary_changes = 0;
    let mut review_changes = 0;
    let mut results = vec![];
    for (row, old) in rows.iter_mut().zip(saved) {
        let id = old["photo_id"].as_str().context("Missing photo ID")?;
        ensure!(
            !id.is_empty() && seen.insert(id) && row["photo_id"] == id,
            "Duplicate or mismatched photo ID {id}"
        );
        validate(row, engine.is_none()).with_context(|| format!("Invalid evidence for {id}"))?;
        if let Some((profile, matrix)) = engine {
            // Preserve a diagnostic frame ranking for explicit inspection.
            for key in ["suggestion", "suggestion_source", "frame_review_reasons"] {
                row[key] = old[key].clone();
            }
            matrix
                .decide(row, profile)
                .with_context(|| format!("Scoring {id}"))?;
        } else {
            review::replay(row, old);
        }
        let output = decision(row);
        let expected = decision(old);
        primary_changes +=
            usize::from(output["verdict"]["primary"]["id"] != expected["verdict"]["primary"]["id"]);
        review_changes += usize::from(output["needs_review"] != expected["needs_review"]);
        if output != expected {
            let fields: Vec<_> = output
                .as_object()
                .unwrap()
                .keys()
                .filter(|k| expected[*k] != output[*k])
                .collect();
            differences.push(json!({"photo_id":id,"fields":fields}));
        }
        let mut output = output;
        if engine.is_some() {
            output["trace"] = row["trace"].clone();
        }
        results.push(output);
    }
    Ok(
        json!({"version":1,"policy":if engine.is_some(){"regions-v1"}else{"legacy-v1"},"evidence_version":report["evidence_version"],
        "detector":report["detector"],"model_revision":report["model_revision"],"taxonomy_revision":report["taxonomy_revision"],
        "photos":rows.len(),"needs_review":rows.iter().filter(|r|r["needs_review"]==true).count(),
        "primary_changes":primary_changes,"review_changes":review_changes,"differences":differences,"results":results}),
    )
}

fn write_json(dir: &Path, file: &str, v: &Value) -> Result<()> {
    let mut writer = std::io::BufWriter::new(fs::File::create_new(dir.join(file))?);
    serde_json::to_writer_pretty(&mut writer, v)?;
    writer.flush()?;
    Ok(())
}

pub fn run(opts: Options, labels: Option<PathBuf>) -> Result<()> {
    let dir = feedback::directory(&opts.input)?;
    let bytes = fs::read(dir.join("results.json"))?;
    let report: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        report["version"] == 1 && report["detector"].is_string(),
        "Expected a version 1 detector report"
    );
    let profile = crate::profile::Profile::load(&opts.profile)?;
    let (mut rows, matrix) = evidence::read(&dir, &report, profile.is_some())?;
    let mut out = replay(&report, &mut rows, profile.as_ref().zip(matrix.as_ref()))?;
    if let Some(p) = profile {
        out["profile"] = json!(p);
        out["profile_sha256"] = json!(evidence::hash(&serde_json::to_vec(&out["profile"])?));
    }
    out["report_sha256"] = json!(evidence::hash(&bytes));
    let diff = &out["differences"];
    eprintln!(
        "{} photos, {} need review, {} full decision differences, {} primary changes, {} review changes",
        rows.len(),
        out["needs_review"],
        diff.as_array().unwrap().len(),
        out["primary_changes"],
        out["review_changes"]
    );
    ensure!(
        !opts.check || diff == &json!([]),
        "Replay differs from saved decisions: {diff}"
    );
    let mut eval = labels
        .map(|path| evaluation::compare(&path, &report, &rows))
        .transpose()?;
    if let Some((metrics, _)) = &mut eval {
        for key in ["report_sha256", "policy", "profile_sha256", "profile"] {
            if let Some(value) = out.get(key) {
                metrics[key] = value.clone();
            }
        }
    }
    if let Some(dest) = &opts.report {
        regenerate::write(
            &dir,
            dest,
            opts.feedback_from.as_deref(),
            report,
            rows,
            &out,
        )?;
        eprintln!("Review report: {}", dest.display());
        if opts.output.is_none() && eval.is_none() {
            return Ok(());
        }
    }
    if let Some(output) = opts.output {
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::create_dir(&output).context("Choose a new output directory")?;
        write_json(&output, "verdicts.json", &out)?;
        if let Some((metrics, ledger)) = eval {
            write_json(&output, "evaluation.json", &metrics)?;
            fs::write(output.join("photos.csv"), ledger)?;
        }
        println!("{}", output.display());
    } else {
        if let Some((metrics, _)) = eval {
            out["evaluation"] = metrics;
        }
        serde_json::to_writer_pretty(std::io::stdout().lock(), &out)?;
        println!();
    }
    Ok(())
}

// Send only policy-dependent fields. Images, boxes and the human review stay shared.
pub(crate) fn review_profiles(dir: &Path, report: &Value, files: &[PathBuf]) -> Result<Value> {
    use crate::profile::Profile;
    if report["evidence_version"].is_null() {
        ensure!(
            files.is_empty(),
            "Profile switching requires archived scores"
        );
        return Ok(json!([]));
    }
    let base = report["policy"].as_str().unwrap_or("legacy-v1");
    let mut choices = vec![];
    if base != "legacy-v1" {
        choices.push(("legacy-v1".to_string(), None));
    }
    let standard = Profile::load(Path::new("regions-v1"))?;
    if base != "regions-v1" || json!(standard) != report["profile"] {
        choices.push(("regions-v1".to_owned(), standard));
    }
    for file in files {
        let name = file
            .file_name()
            .context("Expected a TOML file")?
            .to_string_lossy()
            .into_owned();
        let profile = Profile::load(file)?.context("Expected a region profile")?;
        ensure!(
            name != base && !choices.iter().any(|(n, _)| n == &name),
            "Duplicate profile name {name}"
        );
        choices.push((name, Some(profile)));
    }
    let (raw, matrix) = evidence::read(dir, report, choices.iter().any(|(_, p)| p.is_some()))?;
    let mut alternatives = vec![];
    let pick = |x: &Value, keys: &[&str]| {
        let mut v = json!({});
        for key in keys {
            v[*key] = x[*key].clone();
        }
        v
    };
    for (name, profile) in choices {
        let mut rows = raw.clone();
        replay(report, &mut rows, profile.as_ref().zip(matrix.as_ref()))?;
        for (row, old) in rows.iter_mut().zip(report["results"].as_array().unwrap()) {
            let mut delta = pick(
                row,
                &[
                    "photo_id",
                    "verdict",
                    "trace",
                    "diagnostics",
                    "review_reasons",
                    "needs_review",
                    "clear_region",
                    "suggestion",
                    "suggestion_source",
                    "frame_review_reasons",
                ],
            );
            delta["surprises"] = old["surprises"].clone();
            if profile.is_some()
                && let Some(alerts) = delta["surprises"].as_array_mut()
            {
                alerts.retain(|a| a["region"].is_number());
            }
            let before = old["regions"].as_array().context("Missing saved regions")?;
            let regions = row["regions"]
                .as_array()
                .context("Missing evidence regions")?;
            ensure!(
                before.len() == regions.len()
                    && before
                        .iter()
                        .zip(regions)
                        .all(|(a, b)| a["id"] == b["id"] && a["box"] == b["box"]),
                "Different saved region geometry"
            );
            delta["regions"] = Value::Array(
                regions
                    .iter()
                    .map(|r| {
                        pick(
                            r,
                            &[
                                "suggestion",
                                "suggestion_source",
                                "review_reasons",
                                "uncertainty",
                                "recovered",
                                "fused",
                            ],
                        )
                    })
                    .collect(),
            );
            *row = delta;
        }
        let hash = profile
            .as_ref()
            .map(|p| evidence::hash(&serde_json::to_vec(&json!(p)).unwrap()));
        alternatives.push(json!({"name":name,"profile":profile,"hash":hash,"results":rows}));
    }
    Ok(Value::Array(alternatives))
}
