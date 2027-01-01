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
const POLICY: &str = "legacy-v1";

#[derive(Clone, clap::Args)]
pub struct Options {
    /// Report directory, run, numbered batch or results.json
    report: PathBuf,
    /// Write a new directory instead of printing JSON to stdout
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Fail if any saved verdict, review flag or supporting region decision differs
    #[arg(long)]
    check: bool,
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
    let source = args.labels.unwrap_or_else(|| args.opts.report.clone());
    run(args.opts, Some(source))
}

fn validate(row: &Value) -> Result<()> {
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
        ranking(&row["suggestions"]) && (row["weighted"].is_null() || ranking(&row["weighted"])),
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

fn replay(report: &Value, rows: &mut [Value]) -> Result<Value> {
    let saved = report["results"].as_array().context("Missing results")?;
    ensure!(
        !rows.is_empty() && rows.len() == saved.len(),
        "Incomplete evidence"
    );
    let mut seen = HashSet::new();
    let mut differences = vec![];
    let mut results = vec![];
    for (row, old) in rows.iter_mut().zip(saved) {
        let id = old["photo_id"].as_str().context("Missing photo ID")?;
        ensure!(
            !id.is_empty() && seen.insert(id) && row["photo_id"] == id,
            "Duplicate or mismatched photo ID {id}"
        );
        validate(row).with_context(|| format!("Invalid evidence for {id}"))?;
        review::replay(row, old);
        let output = decision(row);
        let expected = decision(old);
        if output != expected {
            let fields: Vec<_> = output
                .as_object()
                .unwrap()
                .keys()
                .filter(|k| expected[*k] != output[*k])
                .collect();
            differences.push(json!({"photo_id":id,"fields":fields}));
        }
        results.push(output);
    }
    Ok(
        json!({"version":1,"policy":POLICY,"evidence_version":report["evidence_version"],
        "detector":report["detector"],"model_revision":report["model_revision"],"taxonomy_revision":report["taxonomy_revision"],
        "photos":rows.len(),"needs_review":rows.iter().filter(|r|r["needs_review"]==true).count(),
        "differences":differences,"results":results}),
    )
}

fn write_json(dir: &Path, file: &str, v: &Value) -> Result<()> {
    let mut writer = std::io::BufWriter::new(fs::File::create_new(dir.join(file))?);
    serde_json::to_writer_pretty(&mut writer, v)?;
    writer.flush()?;
    Ok(())
}

pub fn run(opts: Options, labels: Option<PathBuf>) -> Result<()> {
    let dir = feedback::directory(&opts.report)?;
    let bytes = fs::read(dir.join("results.json"))?;
    let report: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        report["version"] == 1 && report["detector"].is_string(),
        "Expected a version 1 detector report"
    );
    let mut rows = evidence::read(&dir, &report)?;
    let mut out = replay(&report, &mut rows)?;
    out["report_sha256"] = json!(evidence::hash(&bytes));
    let diff = &out["differences"];
    eprintln!(
        "{} photos, {} need review, {} replay differences",
        rows.len(),
        out["needs_review"],
        diff.as_array().unwrap().len()
    );
    ensure!(
        !opts.check || diff == &json!([]),
        "Replay differs from saved decisions: {diff}"
    );
    let mut eval = labels
        .map(|path| evaluation::compare(&path, &report, &rows))
        .transpose()?;
    if let Some((metrics, _)) = &mut eval {
        metrics["report_sha256"] = out["report_sha256"].clone();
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
