//! Human decisions are versioned separately from immutable inference results.
mod server;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
pub use server::run;
pub(crate) fn valid_asset(route: &str) -> bool {
    server::asset(route).is_some()
}
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, clap::Args)]
pub struct Options {
    /// Run directory, numbered batch, report directory, index.html or results.json
    report: PathBuf,
    /// Print the local session URL without launching the browser
    #[arg(long)]
    no_open: bool,
    /// Optional matching species bundle directory for searching other birds
    #[arg(long)]
    bundle: Option<PathBuf>,
    /// Additional TOML verdict profile for the photo selector (repeatable)
    #[arg(long = "profile", value_name = "FILE")]
    profiles: Vec<PathBuf>,
}

#[derive(Deserialize, Serialize, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Taxon {
    id: Option<String>,
    common: String,
    scientific: String,
}
impl Taxon {
    fn key(&self) -> String {
        self.id.clone().unwrap_or_else(|| {
            format!(
                "manual:{}",
                if self.scientific.is_empty() {
                    &self.common
                } else {
                    &self.scientific
                }
                .trim()
                .to_lowercase()
            )
        })
    }
    fn check(&self) -> Result<()> {
        ensure!(
            !self.common.trim().is_empty() || !self.scientific.trim().is_empty(),
            "Missing species name"
        );
        ensure!(
            self.common.len() <= 256
                && self.scientific.len() <= 256
                && self
                    .id
                    .as_ref()
                    .is_none_or(|v| !v.is_empty() && v.len() <= 128),
            "Invalid species"
        );
        Ok(())
    }
}
#[derive(Deserialize, Serialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Draft,
    Confirmed,
    NoBird,
    Unresolved,
    Skipped,
}
#[derive(Deserialize, Serialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum RegionStatus {
    Bird,
    Muted,
    NonBird,
    Undecided,
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "snake_case")]
enum Confidence {
    Certain,
    Probable,
    Uncertain,
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct Decision {
    status: RegionStatus,
    accepted: Option<Taxon>,
    rejected: Vec<Taxon>,
    confidence: Confidence,
    // Normalized left, top, right, bottom. Detector boxes come from the report.
    manual_box: Option<[f64; 4]>,
    #[serde(default)]
    predicted: Option<Taxon>,
    #[serde(default)]
    detector_box: Option<[f64; 4]>,
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct Review {
    status: Status,
    notes: String,
    regions: BTreeMap<String, Decision>,
    #[serde(default)]
    reviewed_at: String,
    #[serde(default)]
    source: Value,
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
struct Feedback {
    version: u32,
    report_sha256: String,
    revision: u64,
    photos: BTreeMap<String, Review>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    revision: u64,
    changes: BTreeMap<String, Option<Review>>,
}

fn now() -> String {
    let time = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    chrono::DateTime::from_timestamp_millis(time.as_millis() as i64)
        .unwrap()
        .to_rfc3339()
}

fn validate(review: &mut Review, photo: &Value) -> Result<()> {
    ensure!(
        review.notes.len() <= 8192 && review.regions.len() <= 1000,
        "Review too large"
    );
    let (w, h) = (
        photo["width"].as_f64().context("Missing width")?,
        photo["height"].as_f64().context("Missing height")?,
    );
    ensure!(w > 0. && h > 0., "Empty photo");
    review.source = json!({"file":photo["file"],"width":w,"height":h,"metadata":photo["metadata"],"place":photo["occurrence"]["place"]});
    let mut accepted = false;
    for (key, r) in &mut review.regions {
        r.detector_box = None;
        let predicted = if let Some([l, t, right, b]) = r.manual_box {
            ensure!(
                key.strip_prefix('m')
                    .and_then(|v| v.parse::<u32>().ok())
                    .is_some()
                    && l >= 0.
                    && t >= 0.
                    && right <= 1.
                    && b <= 1.
                    && l < right
                    && t < b,
                "Invalid manual region"
            );
            &Value::Null
        } else if key == "frame" {
            &photo["suggestion"]
        } else {
            let region = photo["regions"]
                .as_array()
                .and_then(|rows| {
                    rows.iter()
                        .find(|row| row["id"].as_u64().is_some_and(|id| id.to_string() == *key))
                })
                .context("Unknown detector region")?;
            let [l, t, right, b]: [f64; 4] = serde_json::from_value(region["box"].clone())?;
            r.detector_box = Some([l / w, t / h, right / w, b / h]);
            &region["suggestion"]
        };
        r.predicted = predicted["id"].as_str().map(|id| Taxon {
            id: Some(id.into()),
            common: predicted["common"].as_str().unwrap_or_default().into(),
            scientific: predicted["scientific"].as_str().unwrap_or_default().into(),
        });
        let mut keys = HashSet::new();
        for taxon in &r.rejected {
            taxon.check()?;
            ensure!(keys.insert(taxon.key()), "Duplicate rejection");
        }
        if let Some(taxon) = &r.accepted {
            taxon.check()?;
            ensure!(
                !taxon
                    .id
                    .as_deref()
                    .is_some_and(|id| id.starts_with("genus:")),
                "A genus is not a species"
            );
            ensure!(
                r.status == RegionStatus::Bird && !keys.contains(&taxon.key()),
                "Conflicting region choices"
            );
            accepted = true;
        }
        ensure!(
            review.status != Status::NoBird || r.status != RegionStatus::Bird,
            "Photo still contains accepted birds"
        );
    }
    ensure!(
        review.status != Status::Confirmed || accepted,
        "Confirm at least one species first"
    );
    Ok(())
}

impl Feedback {
    fn apply(&self, report: &Value, update: Update) -> Result<Self> {
        ensure!(
            update.revision == self.revision,
            "This report changed in another tab. Reload before editing."
        );
        let mut next = self.clone();
        let timestamp = now();
        ensure!(!update.changes.is_empty(), "No changes supplied");
        for (id, review) in update.changes {
            let photo = report["results"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["photo_id"] == id)
                .context("Unknown photo ID")?;
            if let Some(mut review) = review {
                validate(&mut review, photo)?;
                review.reviewed_at = timestamp.clone();
                next.photos.insert(id, review);
            } else {
                next.photos.remove(&id);
            }
        }
        next.revision += 1;
        Ok(next)
    }

    fn exports(&self, report: &Value) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut observations = Vec::new();
        let mut csv = csv::Writer::from_writer(Vec::new());
        csv.write_record([
            "photo_id",
            "source_file",
            "capture_time",
            "latitude",
            "longitude",
            "place",
            "taxon_id",
            "common",
            "scientific",
            "regions",
            "confidence",
            "notes",
            "reviewed_at",
        ])?;
        for (id, review) in &self.photos {
            // Acceptance belongs to the subject. Photo status only tracks review progress.
            // A second box on the same species supplies evidence, not a census.
            let mut taxa = BTreeMap::new();
            for (key, region) in &review.regions {
                if let Some(t) = &region.accepted {
                    let (_, evidence) = taxa.entry(t.key()).or_insert_with(|| (t, Vec::new()));
                    evidence.push(json!({"region_id":key,"confidence":region.confidence,"manual":region.manual_box.is_some(),"box":region.manual_box.or(region.detector_box),"predicted":region.predicted}));
                }
            }
            for (taxon, evidence) in taxa.values() {
                let s = &review.source;
                let meta = &s["metadata"];
                let record = json!({"photo_id":id,"source":s,"taxon":taxon,"evidence":evidence,"reviewed_at":review.reviewed_at,"notes":review.notes});
                let join = |key: &str| {
                    evidence
                        .iter()
                        .filter_map(|e| e[key].as_str())
                        .collect::<Vec<_>>()
                        .join("|")
                };
                let string = |v: &Value| match v {
                    Value::Null => String::new(),
                    Value::String(t) => t.clone(),
                    v => v.to_string(),
                };
                let cells = [
                    id.clone(),
                    string(&s["file"]),
                    string(&meta["capture_time"]),
                    string(&meta["latitude"]),
                    string(&meta["longitude"]),
                    string(&s["place"]),
                    taxon.id.clone().unwrap_or_default(),
                    taxon.common.clone(),
                    taxon.scientific.clone(),
                    join("region_id"),
                    join("confidence"),
                    review.notes.clone(),
                    review.reviewed_at.clone(),
                ];
                csv.write_record(cells.into_iter().enumerate().map(|(i, c)| {
                    if !matches!(i, 3 | 4) && c.trim_start().starts_with(['=', '+', '-', '@']) {
                        format!("'{c}")
                    } else {
                        c
                    }
                }))?;
                observations.push(record);
            }
        }
        let doc = json!({"version":1,"report_sha256":self.report_sha256,"revision":self.revision,"model_revision":report["model_revision"],"taxonomy_revision":report["taxonomy_revision"],"observations":observations});
        Ok((serde_json::to_vec_pretty(&doc)?, csv.into_inner()?))
    }
}

fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_added_extension(format!("{}.tmp", std::process::id()));
    let mut f = File::create_new(&tmp)?;
    let result = (|| -> Result<()> {
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result.with_context(|| format!("Writing {}", path.display()))
}

pub(crate) fn directory(path: &Path) -> Result<PathBuf> {
    let path = if path.is_file() {
        path.parent().context("Invalid report file")?
    } else {
        path
    };
    let root = std::path::absolute(path)?;
    for dir in [root.clone(), root.join("report")] {
        if dir.join("results.json").is_file() {
            return Ok(dir);
        }
    }
    let mut found = Vec::new();
    for entry in fs::read_dir(&root).with_context(|| format!("Opening {}", root.display()))? {
        let entry = entry?;
        let dir = entry.path().join("report");
        if entry
            .file_name()
            .to_string_lossy()
            .bytes()
            .all(|c| c.is_ascii_digit())
            && dir.join("results.json").is_file()
        {
            found.push(dir)
        }
    }
    ensure!(
        found.len() == 1,
        "Expected one report. For a split run choose a numbered batch such as 000001."
    );
    Ok(found.pop().unwrap())
}

#[cfg(test)]
mod tests;
pub(crate) struct Snapshot(Feedback);

pub(crate) fn snapshot(dir: &Path, hash: &str, required: bool) -> Result<Option<Snapshot>> {
    let file = dir.join("feedback.json");
    if !file.try_exists()? {
        ensure!(
            !required
                && !dir.join("observations.json").exists()
                && !dir.join("observations.csv").exists(),
            "Missing feedback.json for saved decisions"
        );
        return Ok(None);
    }
    let f: Feedback = serde_json::from_slice(&fs::read(file)?)?;
    ensure!(
        f.version == 1 && f.report_sha256 == hash,
        "Feedback belongs to a different report"
    );
    let path = dir.join("observations.json");
    if path.try_exists()? {
        let doc: Value = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(
            doc["revision"] == f.revision && doc["report_sha256"] == hash,
            "Stale observation export"
        );
    }
    Ok(Some(Snapshot(f)))
}

impl Snapshot {
    pub(crate) fn save_copy(mut self, dir: &Path, report: &Value) -> Result<()> {
        let f = &mut self.0;
        for (id, review) in &mut f.photos {
            validate(
                review,
                report["results"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|r| r["photo_id"] == *id)
                    .context("Unknown saved photo")?,
            )?;
        }
        f.report_sha256 = crate::evidence::hash(&fs::read(dir.join("results.json"))?);
        let (json, csv) = f.exports(report)?;
        fs::write(dir.join("feedback.json"), serde_json::to_vec_pretty(f)?)?;
        fs::write(dir.join("observations.json"), json)?;
        fs::write(dir.join("observations.csv"), csv)?;
        Ok(())
    }
}
