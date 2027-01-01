use super::*;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Labels {
    by_photo: BTreeMap<String, BTreeSet<String>>,
    names: BTreeMap<String, String>,
    custom: usize,
    revision: Option<u64>,
    digest: String,
    boxes: Vec<(String, String, [f64; 4])>,
    negatives: Vec<(String, [f64; 4])>,
}
#[derive(Deserialize)]
struct LabelRow {
    photo_id: String,
    taxon_id: String,
}

impl Labels {
    fn insert(&mut self, photo: &str, taxon: &str) -> Result<()> {
        ensure!(
            !photo.trim().is_empty() && !taxon.trim().is_empty(),
            "Empty photo_id or taxon_id"
        );
        ensure!(
            self.by_photo
                .entry(photo.to_owned())
                .or_default()
                .insert(taxon.to_owned()),
            "Duplicate label {photo} / {taxon}"
        );
        Ok(())
    }
    fn csv(bytes: &[u8]) -> Result<Self> {
        let mut labels = Self {
            digest: evidence::hash(bytes),
            ..Self::default()
        };
        for row in csv::Reader::from_reader(bytes).deserialize::<LabelRow>() {
            let row = row?;
            labels.insert(&row.photo_id, &row.taxon_id)?;
        }
        Ok(labels)
    }

    fn from_export(doc: &Value, report: &Value) -> Result<Self> {
        ensure!(
            doc["version"] == 1
                && doc["taxonomy_revision"].is_string()
                && doc["taxonomy_revision"] == report["taxonomy_revision"],
            "Incompatible label export or taxonomy revision"
        );
        let mut labels = Self {
            revision: Some(
                doc["revision"]
                    .as_u64()
                    .context("Missing review revision")?,
            ),
            ..Self::default()
        };
        for obs in doc["observations"]
            .as_array()
            .context("Missing observations")?
        {
            let id = obs["photo_id"].as_str().context("Missing photo ID")?;
            let Some(taxon) = obs["taxon"]["id"].as_str() else {
                labels.custom += 1;
                continue;
            };
            labels.insert(id, taxon)?;
            if let Some(name) = obs["taxon"]["common"].as_str() {
                labels.names.insert(taxon.into(), name.into());
            }
            for e in obs["evidence"].as_array().into_iter().flatten() {
                if !e["box"].is_null() {
                    labels.boxes.push((
                        id.into(),
                        taxon.into(),
                        serde_json::from_value(e["box"].clone())?,
                    ));
                }
            }
        }
        Ok(labels)
    }

    fn load(path: &Path, report: &Value) -> Result<Self> {
        if path.extension().is_some_and(|x| x == "csv") && path.is_file() {
            return Self::csv(&fs::read(path)?);
        }
        let source = if path.is_file()
            && path.extension().is_some_and(|ext| ext == "json")
            && !path
                .file_name()
                .is_some_and(|n| n == "results.json" || n == "feedback.json")
        {
            path.to_owned()
        } else {
            feedback::directory(path)?.join("observations.json")
        };
        let bytes = fs::read(&source).with_context(|| {
            format!(
                "Reading {}. Supply --labels for an unreviewed report.",
                source.display()
            )
        })?;
        let doc: Value = serde_json::from_slice(&bytes)?;
        let mut labels = Self::from_export(&doc, report)?;
        labels.digest = evidence::hash(&bytes);
        let dir = source.parent().context("Missing label directory")?;
        let results = dir.join("results.json");
        if source.file_name().is_some_and(|n| n == "observations.json") && results.try_exists()? {
            let raw = fs::read(results)?;
            ensure!(
                doc["report_sha256"] == evidence::hash(&raw),
                "Labels do not belong to their source report"
            );
            let original: Value = serde_json::from_slice(&raw)?;
            ensure!(
                original["taxonomy_revision"] == doc["taxonomy_revision"],
                "Label taxonomy mismatch"
            );
            let rows = original["results"]
                .as_array()
                .context("Missing source photos")?;
            let targets: BTreeMap<_, _> = report["results"]
                .as_array()
                .context("Missing target photos")?
                .iter()
                .filter_map(|row| Some((row["photo_id"].as_str()?, row)))
                .collect();
            let mut ids = HashSet::new();
            for row in rows {
                let id = row["photo_id"].as_str().context("Missing source ID")?;
                if let Some(other) = targets.get(id) {
                    for key in ["width", "height", "photo_sha256"] {
                        if !row[key].is_null() && !other[key].is_null() {
                            ensure!(row[key] == other[key], "Photo {id} differs in {key}");
                        }
                    }
                    let time = &row["metadata"]["capture_time"];
                    let other_time = &other["metadata"]["capture_time"];
                    ensure!(
                        time.is_null() || other_time.is_null() || *time == *other_time,
                        "Capture time differs for {id}"
                    );
                }
                ensure!(ids.insert(id), "Duplicate source ID");
            }
            ensure!(
                labels.by_photo.keys().all(|id| ids.contains(id.as_str())),
                "Unknown source photo"
            );
        }
        let feedback = dir.join("feedback.json");
        if source.file_name().is_some_and(|n| n == "observations.json") && feedback.try_exists()? {
            let saved: Value = serde_json::from_slice(&fs::read(feedback)?)?;
            ensure!(
                saved["version"] == 1
                    && saved["revision"] == doc["revision"]
                    && saved["report_sha256"] == doc["report_sha256"],
                "Stale observations or mismatched feedback"
            );
            let mut accepted = BTreeMap::<String, BTreeSet<String>>::new();
            for (id, photo) in saved["photos"]
                .as_object()
                .context("Missing feedback photos")?
            {
                for region in photo["regions"]
                    .as_object()
                    .context("Missing decisions")?
                    .values()
                {
                    if let Some(t) = region["accepted"]["id"].as_str() {
                        accepted.entry(id.clone()).or_default().insert(t.into());
                    }
                    if region["status"] == "non_bird" && region["detector_box"].is_array() {
                        labels.negatives.push((
                            id.clone(),
                            serde_json::from_value(region["detector_box"].clone())?,
                        ));
                    }
                }
            }
            ensure!(
                accepted == labels.by_photo,
                "Accepted IDs disagree with observations"
            );
        }
        Ok(labels)
    }
}

fn overlap(a: [f64; 4], b: [f64; 4]) -> f64 {
    let area = |v: [f64; 4]| (v[2] - v[0]).max(0.) * (v[3] - v[1]).max(0.);
    let intersection = area([
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]);
    intersection / (area(a) + area(b) - intersection)
}

fn closest(row: &Value, b: [f64; 4]) -> Result<(f64, Option<&Value>)> {
    let w = row["width"].as_f64().context("Missing image width")?;
    let h = row["height"].as_f64().context("Missing image height")?;
    ensure!(
        w > 0. && h > 0. && b.iter().all(|x| (0.0..=1.).contains(x)) && b[0] < b[2] && b[1] < b[3],
        "Invalid observation box"
    );
    let mut best = (0., None);
    for r in row["regions"].as_array().context("Missing regions")? {
        let [l, t, right, bottom]: [f64; 4] = serde_json::from_value(r["box"].clone())?;
        let iou = overlap(b, [l / w, t / h, right / w, bottom / h]);
        if iou > best.0 {
            best = (iou, Some(r))
        }
    }
    Ok(best)
}

fn region_metrics(labels: &Labels, index: &BTreeMap<&str, &Value>) -> Result<Value> {
    let (mut matched, mut top1, mut top2, mut negatives) = (0, 0, 0, 0);
    for (id, taxon, b) in &labels.boxes {
        let (iou, r) = closest(index[id.as_str()], *b)?;
        if let Some(r) = r.filter(|_| iou >= 0.5) {
            matched += 1;
            let list = r["weighted"]
                .as_array()
                .or_else(|| r["original"].as_array())
                .context("Missing crop ranking")?;
            let rank = list.iter().position(|t| t["id"] == taxon.as_str());
            top1 += usize::from(rank == Some(0));
            top2 += usize::from(rank.is_some_and(|k| k < 2));
        }
    }
    for (id, b) in &labels.negatives {
        let row = index
            .get(id.as_str())
            .with_context(|| format!("Unmatched negative photo {id}"))?;
        negatives += usize::from(closest(row, *b)?.0 >= 0.5);
    }
    Ok(
        json!({"iou_threshold":0.5,"accepted_boxes":labels.boxes.len(),"matched_boxes":matched,
       "crop_top1":top1,"crop_top2":top2,"non_bird_boxes":labels.negatives.len(),"non_bird_overlaps":negatives}),
    )
}

// CSV cells originate in user-provided filenames and labels.
fn cell(s: &str) -> String {
    if s.trim_start().starts_with(['=', '+', '-', '@']) {
        format!("'{s}")
    } else {
        s.into()
    }
}

fn measure(labels: &Labels, rows: &[Value]) -> Result<(Value, Vec<u8>)> {
    let index: BTreeMap<_, _> = rows
        .iter()
        .map(|r| (r["photo_id"].as_str().unwrap(), r))
        .collect();
    let mut species = BTreeSet::new();
    for (id, set) in &labels.by_photo {
        ensure!(
            index.contains_key(id.as_str()),
            "Label photo_id absent from target report: {id}"
        );
        species.extend(set.iter().map(String::as_str));
    }
    ensure!(!species.is_empty(), "No labels with taxon IDs to evaluate");
    let mut csv = csv::Writer::from_writer(Vec::new());
    csv.write_record([
        "photo_id",
        "accepted_ids",
        "accepted_names",
        "primary_id",
        "primary_name",
        "outcome",
        "method",
        "needs_review",
        "matched_taxa",
        "regions",
    ])?;
    let (mut exact, mut changed, mut genus, mut unresolved, mut non_bird, mut any) =
        (0, 0, 0, 0, 0, 0);
    let (mut flagged, mut flagged_scored, mut clear_matches, mut observations) = (0, 0, 0, 0);
    let mut wrong_clear = vec![];
    for row in rows {
        let id = row["photo_id"].as_str().unwrap();
        let v = &row["verdict"];
        let primary = &v["primary"];
        let t = primary["id"].as_str().unwrap_or_default();
        let review = row["needs_review"] == true;
        flagged += usize::from(review);
        let mut hits = 0;
        let mut accepted = String::new();
        let mut names = String::new();
        let outcome = if let Some(set) = labels.by_photo.get(id) {
            accepted = set.iter().cloned().collect::<Vec<_>>().join("|");
            names = set
                .iter()
                .filter_map(|k| labels.names.get(k).map(String::as_str))
                .collect::<Vec<_>>()
                .join("|");
            observations += set.len();
            hits = set
                .iter()
                .filter(|key| {
                    v["taxa"]
                        .as_array()
                        .is_some_and(|xs| xs.iter().any(|x| x["id"] == key.as_str()))
                })
                .count();
            any += hits;
            flagged_scored += usize::from(review);
            if !review && !set.contains(t) {
                wrong_clear.push(id);
            }
            if t.is_empty() {
                if v["method"] == "non_bird" {
                    non_bird += 1;
                    "non_bird"
                } else {
                    unresolved += 1;
                    "unresolved"
                }
            } else if primary["rank"] == "genus" {
                genus += 1;
                "genus"
            } else if set.contains(t) {
                exact += 1;
                clear_matches += usize::from(!review);
                "match"
            } else {
                changed += 1;
                "different"
            }
        } else {
            "unscored"
        };
        csv.write_record([
            cell(id),
            cell(&accepted),
            cell(&names),
            cell(t),
            cell(primary["common"].as_str().unwrap_or_default()),
            outcome.into(),
            v["method"].as_str().unwrap_or_default().into(),
            review.to_string(),
            hits.to_string(),
            row["regions"].as_array().unwrap().len().to_string(),
        ])?;
    }
    let scored = labels.by_photo.len();
    let m = json!({"version":1,"policy":POLICY,"labels_sha256":labels.digest,"review_revision":labels.revision,
        "photos":rows.len(),"scored_photos":scored,"unscored_photos":rows.len()-scored,"observations":observations,
        "custom_excluded":labels.custom,"distinct_species":species.len(),"observations_in_verdict_taxa":any,
        "primary":{"match":exact,"different":changed,"genus":genus,"unresolved":unresolved,"non_bird":non_bird},
        "review":{"flagged":flagged,"flagged_scored":flagged_scored,"clear_scored":scored-flagged_scored,
          "clear_matches":clear_matches,"clear_disagreements":wrong_clear},
        "regions":region_metrics(labels,&index)?});
    Ok((m, csv.into_inner()?))
}

pub(super) fn compare(path: &Path, report: &Value, rows: &[Value]) -> Result<(Value, Vec<u8>)> {
    let labels = Labels::load(path, report)?;
    let (mut metrics, bytes) = measure(&labels, rows)?;
    metrics["detector"] = report["detector"].clone();
    eprintln!(
        "{} / {} labelled photos agree, {} unscored",
        metrics["primary"]["match"], metrics["scored_photos"], metrics["unscored_photos"]
    );
    Ok((metrics, bytes))
}
