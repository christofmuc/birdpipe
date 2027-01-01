use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

pub const DIM: usize = 1024;

#[derive(Deserialize, Serialize)]
struct Label {
    id: String,
    scientific: String,
    common: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    group: Option<String>,
}

#[derive(Deserialize)]
struct Manifest {
    version: u32,
    taxonomy_revision: String,
    logit_scale: f32,
    vectors_sha256: String,
    labels: Vec<Label>,
}

pub struct Bundle {
    manifest: Manifest,
    vectors: Vec<f32>,
    competitors: Option<Box<Bundle>>,
}

#[derive(Serialize)]
pub struct Suggestion<'a> {
    #[serde(flatten)]
    label: &'a Label,
    score: f32,
    cosine_similarity: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    occurrence: Option<crate::input::Prior>,
}

impl Suggestion<'_> {
    pub fn id(&self) -> &str {
        &self.label.id
    }
    pub fn score(&self) -> f32 {
        self.score
    }
}

#[derive(Serialize)]
pub struct Competition<'a> {
    #[serde(flatten)]
    label: &'a Label,
    cosine_similarity: f32,
    margin: f32,
    threshold: f32,
    rejected: bool,
}

pub struct Ranking<'a> {
    /// Unweighted logits in bundle order, before either ranking is sorted.
    pub logits: Vec<f32>,
    pub visual: Vec<Suggestion<'a>>,
    pub weighted: Option<Vec<Suggestion<'a>>>,
    pub vector: Vec<f32>,
    pub competition: Option<Competition<'a>>,
}
impl Bundle {
    pub fn load(dir: &Path) -> Result<Self> {
        let mut birds = Self::read(dir)?;
        let other = dir.join("nonbirds");
        if other.try_exists()? {
            let negatives = Self::read(&other)?;
            ensure!(
                negatives.revision() == birds.revision()
                    && negatives.manifest.logit_scale == birds.manifest.logit_scale
                    && negatives.manifest.labels.iter().all(|l| l
                        .group
                        .as_deref()
                        .is_some_and(|g| !g.is_empty() && g != "Aves")),
                "Incompatible non-bird bundle"
            );
            birds.competitors = Some(Box::new(negatives));
        }
        Ok(birds)
    }

    pub fn score_schema(&self) -> serde_json::Value {
        serde_json::json!({"labels": self.manifest.labels, "logit_scale":self.manifest.logit_scale,
            "vectors_sha256":self.manifest.vectors_sha256})
    }

    pub fn competitor_hash(&self) -> Option<&str> {
        self.competitors
            .as_ref()
            .map(|b| b.manifest.vectors_sha256.as_str())
    }

    fn read(dir: &Path) -> Result<Self> {
        let manifest: Manifest = serde_json::from_slice(&fs::read(dir.join("bundle.json"))?)?;
        ensure!(
            manifest.version == 1 && !manifest.taxonomy_revision.is_empty(),
            "Invalid bundle version or taxonomy revision"
        );
        ensure!(
            manifest.logit_scale.is_finite() && manifest.logit_scale > 0.,
            "Invalid logit scale"
        );
        let mut ids = HashSet::new();
        ensure!(
            !manifest.labels.is_empty()
                && manifest
                    .labels
                    .iter()
                    .all(|l| !l.id.is_empty() && !l.scientific.is_empty() && ids.insert(&l.id)),
            "Empty or duplicate label"
        );
        let raw = fs::read(dir.join("vectors.f32"))?;
        ensure!(
            raw.len() == manifest.labels.len() * DIM * 4,
            "Wrong vector file length"
        );
        ensure!(
            format!("{:x}", Sha256::digest(&raw)) == manifest.vectors_sha256,
            "Bundle hash mismatch"
        );
        let vectors: Vec<_> = raw
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        ensure!(
            vectors
                .chunks_exact(DIM)
                .all(|row| (dot(row, row) - 1.).abs() < 0.001),
            "Expected normalized label vectors"
        );
        Ok(Self {
            manifest,
            vectors,
            competitors: None,
        })
    }

    pub fn revision(&self) -> &str {
        &self.manifest.taxonomy_revision
    }

    pub fn rank(
        &self,
        image: &[f32],
        names: &HashMap<String, crate::input::Prior>,
        missing_factor: f32,
    ) -> Result<Ranking<'_>> {
        ensure!(
            image.len() == DIM && (dot(image, image) - 1.).abs() < 0.01,
            "Invalid image embedding"
        );
        let mut logits: Vec<_> = self
            .vectors
            .chunks_exact(DIM)
            .enumerate()
            .map(|(i, row)| (i, dot(row, image) * self.manifest.logit_scale))
            .collect();
        ensure!(
            logits.iter().all(|(_, v)| v.is_finite()),
            "Non-finite logit"
        );
        let unsorted = logits.iter().map(|(_, v)| *v).collect();
        let visual = self.top_five(&mut logits, names, image);
        // Compare raw visual logits. Bird-only softmax scores and geographic
        // boosts can both look compelling when the subject is not a bird.
        let competition = self.competitors.as_ref().map(|other| {
            let (index, similarity) = other
                .vectors
                .chunks_exact(DIM)
                .enumerate()
                .map(|(i, row)| (i, dot(row, image)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            let margin = similarity * self.manifest.logit_scale - logits[0].1;
            let threshold = 2.0;
            Competition {
                label: &other.manifest.labels[index],
                cosine_similarity: other.cosine(index, image),
                margin,
                threshold,
                rejected: margin >= threshold,
            }
        });
        let mut matched = false;
        if !names.is_empty() {
            for (i, v) in &mut logits {
                if let Some(prior) = names.get(&self.manifest.labels[*i].scientific) {
                    *v += prior.factor.ln();
                    matched = true;
                } else {
                    *v += missing_factor.ln();
                }
            }
        }
        let weighted = matched.then(|| self.top_five(&mut logits, names, image));
        Ok(Ranking {
            logits: unsorted,
            visual,
            weighted,
            vector: image.to_vec(),
            competition,
        })
    }

    // Only measure returned candidates. Use the original vectors even when
    // the ranking includes a place prior, and account for FP16 norm drift.
    fn cosine(&self, index: usize, image: &[f32]) -> f32 {
        let label = &self.vectors[index * DIM..(index + 1) * DIM];
        (dot(label, image) / (dot(label, label) * dot(image, image)).sqrt()).clamp(-1., 1.)
    }

    fn top_five(
        &self,
        logits: &mut [(usize, f32)],
        names: &HashMap<String, crate::input::Prior>,
        image: &[f32],
    ) -> Vec<Suggestion<'_>> {
        logits.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let max = logits[0].1;
        let sum: f32 = logits.iter().map(|(_, v)| (v - max).exp()).sum();
        logits
            .iter()
            .take(5)
            .map(|&(i, v)| Suggestion {
                label: &self.manifest.labels[i],
                occurrence: names.get(&self.manifest.labels[i].scientific).copied(),
                score: (v - max).exp() / sum,
                cosine_similarity: self.cosine(i, image),
            })
            .collect()
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    // Independent accumulators allow SIMD without enabling fast math.
    let mut lanes = [0.0; 8];
    for (x, y) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for i in 0..8 {
            lanes[i] += x[i] * y[i];
        }
    }
    lanes.iter().sum()
}

#[test]
fn ranking_uses_all_labels_and_breaks_ties_in_bundle_order() {
    let labels = (0..6)
        .map(|i| Label {
            id: i.to_string(),
            scientific: format!("species-{i}"),
            common: String::new(),
            group: None,
        })
        .collect();
    let mut vectors = vec![0.; DIM * 6];
    for i in 0..6 {
        vectors[i * DIM + usize::from(i != 4)] = 1.;
    }
    let bundle = Bundle {
        manifest: Manifest {
            version: 1,
            taxonomy_revision: "v".into(),
            logit_scale: 2.,
            vectors_sha256: String::new(),
            labels,
        },
        vectors,
        competitors: None,
    };
    let ranks = bundle
        .rank(&bundle.vectors[4 * DIM..5 * DIM], &HashMap::new(), 1.)
        .unwrap();
    assert_eq!(ranks.logits, [0., 0., 0., 0., 2., 0.]);
    let top = ranks.visual;
    assert_eq!(
        top.iter().map(|x| x.label.id.as_str()).collect::<Vec<_>>(),
        ["4", "0", "1", "2", "3"]
    );
    assert!((top[0].score - 1. / (1. + 5. * (-2f32).exp())).abs() < 1e-6);
    assert_eq!(top[0].cosine_similarity, 1.);
    assert_eq!(top[1].cosine_similarity, 0.);
    // A species outside the visual top five can move up without erasing any visual result.
    let mut image = vec![0.; DIM];
    image[2] = 1.;
    let prior = crate::input::Prior {
        factor: 2.,
        reports: Some(20),
        frequency: Some(0.5),
    };
    let ranks = bundle
        .rank(
            &image,
            &HashMap::from([("species-5".to_owned(), prior)]),
            1.,
        )
        .unwrap();
    assert_eq!(ranks.visual[0].id(), "0");
    assert!(ranks.visual.iter().all(|s| s.id() != "5"));
    let weighted = ranks.weighted.unwrap();
    assert_eq!(weighted[0].id(), "5");
    assert_eq!(weighted[0].cosine_similarity, 0.);
    // Near-unit embeddings need normalization even when the score saturates.
    image[2] = 0.8;
    image[0] = -0.6;
    for v in &mut image {
        *v *= 0.998;
    }
    assert!((bundle.cosine(4, &image) + 0.6).abs() < 1e-6);
}

#[test]
fn competition_is_visual_even_with_a_strong_place_prior() -> Result<()> {
    let bank = |name: &str, axis: usize| {
        let mut vectors = vec![0.; DIM];
        vectors[axis] = 1.;
        Bundle {
            manifest: Manifest {
                version: 1,
                taxonomy_revision: "test".into(),
                logit_scale: 10.,
                vectors_sha256: String::new(),
                labels: vec![Label {
                    id: name.into(),
                    scientific: name.into(),
                    common: String::new(),
                    group: None,
                }],
            },
            vectors,
            competitors: None,
        }
    };
    let mut birds = bank("bird", 0);
    assert!(
        birds
            .rank(&birds.vectors, &HashMap::new(), 1.)?
            .competition
            .is_none()
    );
    let other = bank("mammal", 1);
    let image = other.vectors.clone();
    birds.competitors = Some(Box::new(other));
    let prior = crate::input::Prior {
        factor: 4.,
        reports: Some(100),
        frequency: None,
    };
    let ranks = birds.rank(&image, &HashMap::from([("bird".to_string(), prior)]), 1.)?;
    assert_eq!(ranks.visual[0].score(), 1.);
    assert_eq!(ranks.visual[0].cosine_similarity, 0.);
    let competition = ranks.competition.unwrap();
    assert!(competition.rejected);
    assert_eq!(competition.cosine_similarity, 1.);
    assert_eq!(competition.margin, 10.);
    assert!(
        !birds
            .rank(&birds.vectors, &HashMap::new(), 1.)?
            .competition
            .unwrap()
            .rejected
    );
    Ok(())
}
