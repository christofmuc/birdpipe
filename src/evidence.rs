//! Model evidence lives outside the HTML and user-editable files.
//! The binary matrix is streamed so memory use does not grow with view count.
use crate::{
    input::Photo,
    species::{Bundle, Ranking},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::Path,
};

const MATRIX: &str = "scores.f32";
pub const FILE: &str = "evidence.json";

pub fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub struct Scores {
    file: BufWriter<File>,
    hash: Sha256,
    views: Vec<Value>,
}

impl Scores {
    pub fn create(dir: &Path) -> Result<Self> {
        Ok(Self {
            file: BufWriter::new(File::create_new(dir.join(MATRIX))?),
            hash: Sha256::new(),
            views: Vec::new(),
        })
    }

    pub fn push(&mut self, view: String, rank: &Ranking<'_>) -> Result<()> {
        let bytes: Vec<_> = rank.logits.iter().flat_map(|x| x.to_le_bytes()).collect();
        self.file.write_all(&bytes)?;
        self.hash.update(&bytes);
        self.views
            .push(json!({"view":view,"non_bird":rank.competition}));
        Ok(())
    }

    pub fn finish(
        mut self,
        dir: &Path,
        bundle: &Bundle,
        photos: &[Photo],
        raw: &Value,
    ) -> Result<String> {
        self.file.flush()?;
        let mut archive = raw.clone();
        let rows = archive["results"]
            .as_array_mut()
            .context("Missing evidence rows")?;
        ensure!(rows.len() == photos.len(), "Incomplete evidence");
        let mut priors = serde_json::Map::new();
        for (row, p) in rows.iter_mut().zip(photos) {
            crate::review::attach_metadata(row, p);
            row["stream"] = json!(p.stream);
            let occ = &p.occurrence;
            if !occ.names.is_empty() {
                let key = format!(
                    "{}-{}",
                    row["occurrence"]["sha256"]
                        .as_str()
                        .context("Missing occurrence digest")?,
                    p.meta.month.unwrap_or_default()
                );
                priors.entry(key.clone()).or_insert_with(|| {
                    json!({
                        "names":occ.names,"missing_factor":occ.missing_factor(),
                        "annual":occ.coverage.as_ref().map(|c|&c.annual)
                    })
                });
                row["prior_key"] = json!(key);
            }
        }
        archive["priors"] = Value::Object(priors);
        archive["version"] = json!(1);
        archive["scores"] = json!({"format":"logits-f32le","sha256":format!("{:x}",self.hash.finalize()),
            "views":self.views,"bundle":bundle.score_schema()});
        let bytes = serde_json::to_vec(&archive)?;
        File::create_new(dir.join(FILE))?.write_all(&bytes)?;
        Ok(hash(&bytes))
    }
}

// Older reports have the same visual inputs for the legacy policy, but
// no dense scores. Never substitute a field derived by the original verdict.
pub fn legacy(row: &Value) -> Value {
    let mut raw = row.clone();
    if let Some(obj) = raw.as_object_mut() {
        obj.retain(|key, _| {
            matches!(
                key.as_str(),
                "photo_id"
                    | "metadata"
                    | "width"
                    | "height"
                    | "occurrence"
                    | "suggestions"
                    | "weighted"
                    | "non_bird"
                    | "regions"
                    | "views"
            )
        });
    }
    if let Some(regions) = raw["regions"].as_array_mut() {
        for r in regions {
            if let Some(obj) = r.as_object_mut() {
                obj.retain(|key, _| {
                    matches!(
                        key.as_str(),
                        "id" | "box"
                            | "crop"
                            | "tile"
                            | "detection_score"
                            | "center_distance"
                            | "flags"
                            | "mask_28x28"
                            | "non_bird"
                            | "original"
                            | "weighted"
                            | "masked"
                            | "masked_weighted"
                            | "shadow"
                            | "shadow_weighted"
                            | "shadow_gamma"
                            | "context"
                            | "views"
                    )
                });
            }
        }
    }
    raw
}

pub fn read(
    dir: &Path,
    report: &Value,
    dense: bool,
) -> Result<(Vec<Value>, Option<crate::fusion::Matrix>)> {
    if report.get("evidence_version").is_none() {
        ensure!(
            !dense,
            "regions-v1 needs evidence.json and scores.f32. Reanalyze this older report first."
        );
        return Ok((
            report["results"]
                .as_array()
                .context("Missing results")?
                .iter()
                .map(legacy)
                .collect(),
            None,
        ));
    }
    ensure!(
        report["evidence_version"] == 1,
        "Unsupported evidence version"
    );
    let bytes = fs::read(dir.join(FILE)).context("Missing evidence.json")?;
    ensure!(
        report["evidence_sha256"] == hash(&bytes),
        "Evidence hash mismatch"
    );
    let mut d: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        d["version"] == 1 && d["scores"]["format"] == "logits-f32le",
        "Unsupported evidence format"
    );
    for key in [
        "detector",
        "backend",
        "detector_sha256",
        "model_revision",
        "taxonomy_revision",
        "threshold",
        "tile_size",
        "recovery_threshold",
        "non_bird_vectors_sha256",
    ] {
        ensure!(report[key] == d[key], "Evidence mismatch for {key}");
    }
    let scores = &d["scores"];
    let cols = scores["bundle"]["labels"]
        .as_array()
        .context("Missing label catalog")?
        .len();
    let rows = scores["views"]
        .as_array()
        .context("Missing score index")?
        .len();
    let mut digest = Sha256::new();
    let mut file = File::open(dir.join(MATRIX))?;
    let mut data = Vec::new();
    let size = if dense {
        use io::Read;
        file.read_to_end(&mut data)?;
        digest.update(&data);
        data.len()
    } else {
        io::copy(&mut file, &mut digest)? as usize
    };
    ensure!(
        cols > 0
            && rows > 0
            && cols.checked_mul(rows).and_then(|n| n.checked_mul(4)) == Some(size)
            && scores["sha256"] == format!("{:x}", digest.finalize()),
        "Invalid score matrix"
    );
    let rows = std::mem::take(
        d["results"]
            .as_array_mut()
            .context("Missing evidence rows")?,
    );
    let matrix = dense
        .then(|| crate::fusion::Matrix::new(d, data))
        .transpose()?;
    Ok((rows, matrix))
}
