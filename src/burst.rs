use crate::input::Photo;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub struct Features {
    pub scene: Vec<f32>,
    pub subject: Option<Vec<f32>>,
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot = |x: &[f32], y: &[f32]| x.iter().zip(y).map(|(i, j)| i * j).sum::<f32>();
    (dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()).clamp(-1., 1.)
}

fn center(row: &Value) -> (f64, f64) {
    let b = &row["regions"][0]["box"];
    let mid = |k: usize, dim: &str| {
        (b[k].as_f64().unwrap() + b[k + 2].as_f64().unwrap()) / (2. * row[dim].as_f64().unwrap())
    };
    (mid(0, "width"), mid(1, "height"))
}

fn compatible(a: &Features, b: &Features) -> bool {
    matches!((&a.subject,&b.subject),(Some(x),Some(y)) if cosine(&a.scene,&b.scene)>=0.75 && cosine(x,y)>=0.65)
}

fn eligible(row: &Value) -> bool {
    let Some(regions) = row["regions"].as_array() else {
        return false;
    };
    if regions.len() != 1
        || row["suggestion"]["rank"] == "genus"
        || regions[0]["suggestion"]["rank"] == "genus"
        || regions[0]["suggestion_source"] == "unresolved"
        || row["non_bird"]["rejected"] == true
        || regions[0]["non_bird"]["rejected"] == true
    {
        return false;
    }
    let flags = regions[0]["flags"].as_array().unwrap();
    // A suspect crop is usable only with independent mask support for the frame.
    !flags.contains(&json!("clipped"))
        && (!flags.contains(&json!("suspected_fragment"))
            || (regions[0]["masked"].is_array()
                && regions[0]["masked"][0]["id"] == row["suggestions"][0]["id"]))
}

// Votes use the original full-frame ranking, independent of the occurrence prior.
fn consensus(indices: &[usize], rows: &[Value]) -> Option<Value> {
    if indices.len() < 3 {
        return None;
    }
    let mut votes = BTreeMap::<&str, (f64, usize, &Value)>::new();
    let mut total = 0.;
    let mut voters = Vec::new();
    for &i in indices {
        let winner = &rows[i]["suggestions"][0];
        let score = winner["score"].as_f64()?;
        if score >= 0.8 {
            let vote = votes
                .entry(winner["id"].as_str()?)
                .or_insert((0., 0, winner));
            vote.0 += score;
            vote.1 += 1;
            total += score;
            voters.push(json!({"photo_id":rows[i]["photo_id"],"id":winner["id"],"score":score}));
        }
    }
    let (_, (weight, support, label)) = votes.into_iter().max_by(|a, b| a.1.0.total_cmp(&b.1.0))?;
    let share = weight / total;
    if support < 2 || share < 0.65 {
        return None;
    }
    Some(
        json!({"id":label["id"],"common":label["common"],"scientific":label["scientific"],
        "support":support,"vote_share":share,"votes":voters,
        "photo_ids":indices.iter().map(|&i|&rows[i]["photo_id"]).collect::<Vec<_>>()}),
    )
}

fn distant(a: &Photo, b: &Photo) -> bool {
    match (
        a.meta.latitude,
        a.meta.longitude,
        b.meta.latitude,
        b.meta.longitude,
    ) {
        (Some(lat), Some(lon), Some(y), Some(x)) => birdpipe::distance_km(lat, lon, y, x) > 1.,
        _ => false,
    }
}

pub fn annotate(photos: &[Photo], features: &[Features], rows: &mut [Value]) {
    let mut order: Vec<usize> = (0..photos.len()).collect();
    // A missing timestamp is a barrier. Sort each known run without changing output order.
    for run in order.split_mut(|&i| photos[i].time.is_none()) {
        run.sort_by_key(|&i| photos[i].time);
    }
    let mut start = 0;
    while start < order.len() {
        let first = order[start];
        let Some(t0) = photos[first].time.filter(|_| eligible(&rows[first])) else {
            start += 1;
            continue;
        };
        let mut end = start + 1;
        let mut scene_min = 1f32;
        let mut subject_min = 1f32;
        while end < order.len() {
            let i = order[end];
            let j = order[end - 1];
            let Some(t) = photos[i].time else { break };
            if !eligible(&rows[i])
                || photos[i].stream != photos[first].stream
                || distant(&photos[i], &photos[first])
                || distant(&photos[i], &photos[j])
                || (t - photos[j].time.unwrap()) > chrono::Duration::seconds(3)
                || (t - t0) > chrono::Duration::seconds(10)
                || order[start..end]
                    .iter()
                    .any(|&k| photos[i].digest == photos[k].digest)
                || !compatible(&features[i], &features[first])
                || !compatible(&features[i], &features[j])
            {
                break;
            }
            let (x, y) = center(&rows[i]);
            let (u, v) = center(&rows[j]);
            if (x - u).hypot(y - v) > 0.35 {
                break;
            }
            for k in [j, first] {
                scene_min = scene_min.min(cosine(&features[i].scene, &features[k].scene));
                subject_min = subject_min.min(cosine(
                    features[i].subject.as_ref().unwrap(),
                    features[k].subject.as_ref().unwrap(),
                ));
            }
            end += 1;
        }
        let group = &order[start..end];
        if let Some(mut vote) = consensus(group, rows) {
            vote["min_scene_cosine"] = json!(scene_min);
            vote["min_subject_cosine"] = json!(subject_min);
            vote["span_ms"] = json!((photos[order[end - 1]].time.unwrap() - t0).num_milliseconds());
            for &i in group {
                let row = &mut rows[i];
                let primary = if row["verdict"].is_object() {
                    &row["verdict"]["primary"]
                } else {
                    &row["suggestion"]
                };
                if primary["id"] != vote["id"] {
                    row["review_reasons"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!("burst_disagreement"));
                }
                row["burst"] = vote.clone();
            }
        }
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn majority_needs_multiple_strong_votes() {
        let row = |id: &str, score: f32| json!({"suggestions":[{"id":id,"score":score}]});
        let rows = [row("a", 0.95), row("b", 0.9), row("a", 0.9), row("b", 0.91)];
        assert_eq!(consensus(&[0, 1, 2], &rows).unwrap()["id"], "a");
        assert!(consensus(&[0, 1], &rows).is_none());
        assert!(consensus(&[0, 1, 2, 3], &rows).is_none());
        assert!(!eligible(&json!({"regions":[{},{}]})));
    }
    #[test]
    fn same_background_is_insufficient() {
        let frame = |subject| Features {
            scene: vec![0., 1.],
            subject: Some(subject),
        };
        assert!(!compatible(&frame(vec![1., 0.]), &frame(vec![0., 1.])));
    }
}
