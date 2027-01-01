//! Offline region policy. No scene, context, fragment, burst or feedback inputs.
use crate::profile::Profile;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub struct Matrix {
    labels: Vec<Value>,
    index: HashMap<String, usize>,
    data: Vec<u8>,
    priors: HashMap<String, Vec<f64>>,
}

struct Candidate {
    taxon: Value,
    region: Value,
    priority: f64,
    clear: bool,
}

impl Matrix {
    pub fn new(mut archive: Value, data: Vec<u8>) -> Result<Self> {
        let labels = std::mem::take(
            archive["scores"]["bundle"]["labels"]
                .as_array_mut()
                .context("Missing labels")?,
        );
        let mut ids = HashSet::new();
        for l in &labels {
            ensure!(
                ids.insert(l["id"].as_str().context("Missing taxon ID")?)
                    && l["scientific"]
                        .as_str()
                        .is_some_and(|s| !s.trim().is_empty()),
                "Invalid taxonomy"
            );
        }
        let mut index = HashMap::new();
        for (i, v) in archive["scores"]["views"]
            .as_array()
            .context("Missing views")?
            .iter()
            .enumerate()
        {
            let name = v["view"].as_str().context("Missing view key")?;
            ensure!(
                index.insert(name.to_owned(), i).is_none(),
                "Duplicate view {name}"
            );
        }
        let mut priors = HashMap::new();
        for (key, p) in archive["priors"].as_object().context("Missing priors")? {
            let factors = labels
                .iter()
                .map(|l| {
                    let name = l["scientific"].as_str().unwrap();
                    let factor = p["names"][name]["factor"]
                        .as_f64()
                        .or_else(|| p["missing_factor"].as_f64())
                        .context("Missing prior factor")?;
                    ensure!(factor > 0., "Invalid prior factor");
                    Ok(factor.ln())
                })
                .collect::<Result<Vec<_>>>()?;
            priors.insert(key.clone(), factors);
        }
        Ok(Self {
            labels,
            index,
            data,
            priors,
        })
    }

    fn view(&self, name: &str) -> Result<&[u8]> {
        let i = *self
            .index
            .get(name)
            .with_context(|| format!("Unknown view {name}"))?;
        let width = self.labels.len() * 4;
        self.data
            .get(i * width..(i + 1) * width)
            .context("Incomplete matrix")
    }

    fn region(
        &self,
        r: &Value,
        prior: Option<&[f64]>,
        profile: &Profile,
    ) -> Result<(Option<Candidate>, Value)> {
        let f = &profile.fusion;
        let d = &profile.decision;
        let detector = r["detection_score"].as_f64().context("Missing detection")?;
        let distance = r["center_distance"].as_f64().context("Missing distance")?;
        ensure!(
            (0.0..=1.0).contains(&detector) && distance >= 0.,
            "Invalid detection"
        );
        let competition = &r["non_bird"];
        let bird = if f.non_bird && !competition.is_null() {
            let margin = competition["margin"]
                .as_f64()
                .context("Missing non-bird margin")?;
            let threshold = competition["threshold"]
                .as_f64()
                .context("Missing non-bird threshold")?;
            1. / (1. + (margin - threshold).exp())
        } else {
            1.
        };
        let presence = detector * bird;
        let center = 1. - f.center * distance.min(1.);
        let mut trace = json!({"region":r["id"],"detector":detector,"bird_factor":bird,"presence":presence,"center_factor":center});
        // Normalize available weights before pooling. Repeated copies of a
        // crop cannot sharpen its distribution by counting as extra birds.
        let mut views = vec![];
        for (kind, w) in [("crop", f.crop), ("mask", f.mask), ("shadow", f.shadow)] {
            if w > 0.
                && let Some(key) = r["views"][kind].as_str()
            {
                views.push((kind, w, self.view(key)?));
            }
        }
        if views.is_empty() {
            trace["decision"] = json!("no_enabled_view");
            return Ok((None, trace));
        }
        let total: f64 = views.iter().map(|v| v.1).sum();
        trace["weights"] = json!({});
        for (kind, w, _) in &views {
            trace["weights"][*kind] = json!(w / total);
        }
        trace["geography"] = json!(if prior.is_some() { f.geography } else { 0. });
        let logit = |data: &[u8], i: usize| {
            f32::from_le_bytes(data[i * 4..i * 4 + 4].try_into().unwrap()) as f64
        };
        let geo = |i: usize| f.geography * prior.map_or(0., |p| p[i]);
        let mut scores = Vec::with_capacity(self.labels.len());
        let mut first = 0;
        for i in 0..self.labels.len() {
            let visual: f64 = views.iter().map(|(_, w, data)| w * logit(data, i)).sum();
            let z = visual / (total * f.temperature) + geo(i);
            ensure!(z.is_finite(), "Invalid region logits");
            scores.push(z);
            if z > scores[first] {
                first = i;
            }
        }
        let best = scores[first];
        let mut sum = 0.;
        let mut second = None;
        for (i, x) in scores.iter_mut().enumerate() {
            *x = (*x - best).exp();
            sum += *x;
            if i != first && second.is_none_or(|(_, v)| *x > v) {
                second = Some((i, *x));
            }
        }
        let top = 1. / sum;
        let gap = top - second.map_or(0., |(_, x)| x / sum);
        let genus = |i: usize| {
            self.labels[i]["scientific"]
                .as_str()
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
        };
        let name = genus(first);
        let genus_mass = scores
            .iter()
            .enumerate()
            .filter(|(i, _)| genus(*i) == name)
            .map(|(_, s)| s)
            .sum::<f64>()
            / sum;
        let explain = |i: usize| {
            let mut terms = json!({"geography":geo(i)});
            for (kind, w, data) in &views {
                terms[*kind] = json!(w * logit(data, i) / (total * f.temperature));
            }
            json!({"id":self.labels[i]["id"],"score":scores[i]/sum,"logit_terms":terms})
        };
        // Select the leading five across the entire taxonomy, preserving
        // taxonomy order for ties. Never normalize over the shortlist.
        let mut order: Vec<_> = (0..scores.len()).collect();
        let cmp = |a: &usize, b: &usize| scores[*b].total_cmp(&scores[*a]).then(a.cmp(b));
        if order.len() > 5 {
            order.select_nth_unstable_by(5, cmp);
            order.truncate(5);
        }
        order.sort_by(cmp);
        trace["ranking"] = Value::Array(
            order
                .into_iter()
                .map(|i| {
                    let mut s = self.labels[i].clone();
                    s["score"] = json!(scores[i] / sum);
                    s
                })
                .collect(),
        );
        trace["winner"] = explain(first);
        trace["runner_up"] = json!(second.map(|(i, _)| explain(i)));
        trace["margin"] = json!(gap);
        trace["genus_mass"] = json!(genus_mass);
        let joint = presence * top;
        trace["joint"] = json!(joint);
        let (taxon, confidence, clear) = if presence < d.min_presence {
            trace["decision"] = json!(if bird < 0.5 {
                "non_bird"
            } else {
                "weak_detection"
            });
            return Ok((None, trace));
        } else if top >= d.min_species && gap >= d.min_margin && gap > 0. {
            let mut t = self.labels[first].clone();
            t["rank"] = json!("species");
            (t, top, joint >= d.clear_joint)
        } else if d.genus
            && second.is_some_and(|(i, _)| genus(i) == name)
            && genus_mass >= d.min_genus
        {
            (
                json!({"id":format!("genus:{name}"),"scientific":format!("{name} sp."),"common":name,"rank":"genus"}),
                genus_mass,
                false,
            )
        } else {
            trace["decision"] = json!("ambiguous");
            return Ok((None, trace));
        };
        let priority = presence * confidence * center;
        trace["priority"] = json!(priority);
        trace["decision"] = json!(if clear {
            "clear"
        } else if taxon["rank"] == "genus" {
            "genus"
        } else {
            "tentative"
        });
        Ok((
            Some(Candidate {
                taxon,
                region: r["id"].clone(),
                priority,
                clear,
            }),
            trace,
        ))
    }

    pub fn decide(&self, row: &mut Value, p: &Profile) -> Result<()> {
        let prior = row["prior_key"]
            .as_str()
            .map(|k| self.priors.get(k).context("Unknown occurrence prior"))
            .transpose()?;
        let mut candidates = vec![];
        let mut traces = vec![];
        let mut unresolved = vec![];
        for r in row["regions"].as_array_mut().context("Missing regions")? {
            let (candidate, mut trace) = self.region(r, prior.map(Vec::as_slice), p)?;
            r["fused"] = trace["ranking"].take();
            r["suggestion_source"] = json!("region_fusion");
            r["review_reasons"] = json!([]);
            if trace["decision"] != "clear" {
                r["review_reasons"] = json!([trace["decision"]]);
            }
            if let Some(c) = candidate {
                r["suggestion"] = c.taxon.clone();
                candidates.push(c);
            } else {
                unresolved.push(r["id"].clone());
            }
            traces.push(trace);
        }
        // A clear species takes precedence over a tentative ID or a genus.
        candidates.sort_by(|a, b| {
            b.clear
                .cmp(&a.clear)
                .then_with(|| b.priority.total_cmp(&a.priority))
        });
        let primary = candidates.first();
        let clear = primary.is_some_and(|c| c.clear);
        let mut taxa = vec![];
        let mut ids = vec![];
        for c in &candidates {
            if !taxa.contains(&c.taxon) {
                taxa.push(c.taxon.clone());
            }
            ids.push(&c.region);
        }
        let method = if primary.is_some() {
            "region_fusion"
        } else if !traces.is_empty() && traces.iter().all(|t| t["decision"] == "non_bird") {
            "non_bird"
        } else {
            "unresolved"
        };
        row["verdict"] = json!({"primary":primary.map(|c|&c.taxon),"primary_region":primary.map(|c|&c.region),
            "taxa":taxa,"regions":ids,"unresolved_regions":unresolved,"method":method});
        row["needs_review"] = json!(!clear);
        row["clear_region"] = json!(primary.filter(|c| c.clear).map(|c| &c.region));
        row["review_reasons"] = if clear {
            json!([])
        } else {
            json!(["no_clear_species"])
        };
        row["diagnostics"] = row["review_reasons"].clone();
        row["trace"] = json!(traces);
        Ok(())
    }
}
