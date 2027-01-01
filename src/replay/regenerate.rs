//! Materialize a separate, editable report. Never modify the source review.
use super::*;

fn asset<'a>(item: &'a Value, folder: &str) -> Result<&'a str> {
    let name = item.as_str().context("Missing report asset")?;
    ensure!(
        name.split_once('/').is_some_and(|(d, _)| d == folder) && feedback::valid_asset(name),
        "Invalid asset {name}"
    );
    Ok(name)
}

fn photo_hash(root: &Path, row: &Value) -> Result<String> {
    let path = root.join(asset(&row["report_image"], "photos")?);
    Ok(evidence::hash(
        &fs::read(&path).with_context(|| path.display().to_string())?,
    ))
}

fn match_review(src: &Path, reviewed: &Path, report: &mut Value, previous: &Value) -> Result<()> {
    ensure!(
        previous["version"] == 1
            && previous["taxonomy_revision"] == report["taxonomy_revision"]
            && previous["detector"] == report["detector"]
            && previous["detector_sha256"] == report["detector_sha256"],
        "Feedback detector or taxonomy mismatch"
    );
    let old = previous["results"]
        .as_array()
        .context("Missing reviewed photos")?;
    let rows = report["results"].as_array_mut().unwrap();
    ensure!(rows.len() == old.len(), "Different photo counts");
    for (row, before) in rows.iter_mut().zip(old) {
        let id = &row["photo_id"];
        ensure!(
            ["photo_id", "width", "height", "metadata"]
                .iter()
                .all(|k| row[*k] == before[*k])
                && row["occurrence"]["place"] == before["occurrence"]["place"],
            "Different photo identity or metadata for {id}"
        );
        let boxes = |p: &Value| {
            p["regions"].as_array().map(|rs| {
                rs.iter()
                    .map(|r| json!([r["id"], r["box"]]))
                    .collect::<Vec<_>>()
            })
        };
        ensure!(
            boxes(row) == boxes(before),
            "Different detector boxes for {id}"
        );
        if src != reviewed {
            ensure!(
                photo_hash(reviewed, before)? == photo_hash(src, row)?,
                "Different image bytes for {id}"
            );
            row["file"] = before["file"].clone();
        }
    }
    Ok(())
}

pub(super) fn write(
    src: &Path,
    dest: &Path,
    from: Option<&Path>,
    mut report: Value,
    rows: Vec<Value>,
    out: &Value,
) -> Result<()> {
    ensure!(!dest.try_exists()?, "Choose a new report directory");
    let reviewed = from
        .map(feedback::directory)
        .transpose()?
        .unwrap_or_else(|| src.to_owned());
    let bytes = fs::read(reviewed.join("results.json"))?;
    let previous: Value = serde_json::from_slice(&bytes)?;
    let digest = evidence::hash(&bytes);
    let feedback = feedback::snapshot(&reviewed, &digest, from.is_some())?;
    let fusion = out["policy"] == "regions-v1";
    for (old, mut row) in report["results"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(rows)
    {
        for key in [
            "file",
            "report_image",
            "timing_ms",
            "detector_stats",
            "manifest_overrides",
            "metadata",
            "occurrence",
            "burst",
            "surprises",
            "photo_fallback",
            "photo_sha256",
        ] {
            if let Some(value) = old.get(key) {
                row[key] = value.clone();
            }
        }
        if fusion {
            row["photo_fallback"] = json!(false);
            if let Some(alerts) = row["surprises"].as_array_mut() {
                alerts.retain(|a| a["region"].is_number());
            }
        }
        *old = row;
    }
    if feedback.is_some() {
        match_review(src, &reviewed, &mut report, &previous)?;
    }
    for key in ["policy", "profile", "profile_sha256"] {
        report.as_object_mut().unwrap().remove(key);
        if let Some(v) = out.get(key) {
            report[key] = v.clone();
        }
    }
    report["source_report_sha256"] = out["report_sha256"].clone();
    if feedback.is_some() {
        report["feedback_source_sha256"] = json!(digest);
    }
    review::prepare(dest)?;
    for row in report["results"].as_array().unwrap() {
        let name = asset(&row["report_image"], "photos")?;
        fs::copy(src.join(name), dest.join(name))?;
        if let Some(expected) = row["photo_sha256"].as_str() {
            ensure!(
                photo_hash(dest, row)? == expected,
                "Image hash mismatch for {name}"
            );
        }
        for item in std::iter::once(row).chain(row["regions"].as_array().unwrap()) {
            for path in item["views"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.values())
            {
                let view = asset(path, "views")?;
                fs::copy(src.join(view), dest.join(view))?;
            }
        }
    }
    if report["evidence_version"] == 1 {
        for name in [evidence::FILE, "scores.f32"] {
            fs::copy(src.join(name), dest.join(name))?;
        }
    }
    let layout = crate::batch::Layout::load(None, true).ok();
    review::render(dest, &report, layout.as_ref().map(|l| l.bundle.as_path()))?;
    if let Some(snapshot) = feedback {
        snapshot.save_copy(dest, &report)?;
    }
    Ok(())
}
