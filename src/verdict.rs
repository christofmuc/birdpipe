//! Photo-level review policy. Keep all original model outputs separately.
use serde_json::{Value, json};
use std::collections::HashMap;

fn flagged(r: &Value, name: &str) -> bool {
    r["flags"]
        .as_array()
        .is_some_and(|flags| flags.iter().any(|f| f == name))
}

// An overlap is geometric evidence only. A complete bird may have a
// smaller overlapping fragment. Require corroboration without the prior.
fn supported_split(r: &Value) -> bool {
    let raw = &r["original"][0];
    let mask = &r["masked"][0];
    let context = &r["context"]["suggestions"][0];
    let strong = |x: &Value| x["id"] == raw["id"] && x["score"].as_f64().unwrap_or_default() >= 0.8;
    r["detection_score"].as_f64().unwrap_or_default() >= 0.9
        && raw["score"].as_f64().unwrap_or_default() >= 0.5
        && strong(mask)
        && strong(context)
}

// Only rescue an isolated center proposal with strong visual support.
// Shadow lift reuses the same pixels, so require near-unanimous scores there.
pub fn supported_recovery(r: &Value) -> bool {
    if !flagged(r, "tentative")
        || !flagged(r, "center_candidate")
        || ["suspected_fragment", "possible_split", "overlap", "clipped"]
            .iter()
            .any(|f| flagged(r, f))
        || r["non_bird"]["rejected"] != false
        || r["non_bird"]["margin"].as_f64().unwrap_or_default() > -5.0
    {
        return false;
    }
    let raw = &r["original"][0];
    let agrees = |v: &Value, min: f64| {
        v["id"] == raw["id"] && v["score"].as_f64().unwrap_or_default() >= min
    };
    raw["id"].is_string()
        && agrees(raw, 0.9)
        && agrees(&r["suggestion"], 0.9)
        && (agrees(&r["masked"][0], 0.9)
            || agrees(&r["context"]["suggestions"][0], 0.9)
            || (agrees(raw, 0.98) && agrees(&r["shadow"][0], 0.98)))
}

pub fn localized(r: &Value) -> bool {
    r["non_bird"]["rejected"] != true
        && (!flagged(r, "tentative") || r["recovered"] == true)
        && !flagged(r, "suspected_fragment")
        && (!flagged(r, "possible_split") || supported_split(r))
}
fn usable(r: &Value) -> bool {
    localized(r)
        && !r["suggestion"].is_null()
        && (r["suggestion"]["rank"] == "genus"
            || r["suggestion"]["score"].as_f64().unwrap_or_default() >= 0.5)
}

fn priority(r: &Value) -> f64 {
    let distance = r["center_distance"].as_f64().unwrap();
    let reliability = r["detection_score"].as_f64().unwrap();
    let edge = if flagged(r, "clipped") { 0.8 } else { 1. };
    reliability * edge / (1. + (distance / 0.30).powi(2))
}

fn taxon(s: &Value) -> Value {
    if s.is_null() {
        return Value::Null;
    }
    json!({"id":s["id"],"common":s["common"],"scientific":s["scientific"],
        "rank":s["rank"].as_str().unwrap_or("species")})
}

pub fn decide(row: &Value) -> Value {
    let regions = row["regions"].as_array().unwrap();
    let mut reliable: Vec<_> = regions.iter().filter(|r| usable(r)).collect();
    // Give agreement across distinct subjects a bounded influence. No
    // extra votes for different views, overlapping boxes or larger flocks.
    let mut support = HashMap::new();
    for r in &reliable {
        if !flagged(r, "overlap") {
            *support
                .entry(r["suggestion"]["id"].as_str().unwrap())
                .or_insert(0usize) += 1;
        }
    }
    let preference = |r: &Value| {
        let repeated = support
            .get(r["suggestion"]["id"].as_str().unwrap())
            .copied()
            .unwrap_or(0)
            >= 2;
        priority(r) * if repeated { 1.25 } else { 1. }
    };
    reliable.sort_by(|a, b| preference(b).total_cmp(&preference(a)));
    let frame = &row["suggestion"];
    let mut taxa = Vec::new();
    for r in &reliable {
        let t = taxon(&r["suggestion"]);
        if !taxa.contains(&t) {
            taxa.push(t);
        }
    }
    let unresolved: Vec<_> = regions
        .iter()
        .filter(|r| localized(r) && !usable(r))
        .map(|r| &r["id"])
        .collect();
    let method = match (reliable.len(), taxa.len()) {
        (0, _) if !unresolved.is_empty() => "unresolved",
        (0, _) if frame.is_null() => "non_bird",
        (0, _) => {
            taxa.push(taxon(frame));
            if regions
                .iter()
                .any(|r| flagged(r, "suspected_fragment") && r["masked"][0]["id"] == frame["id"])
            {
                "frame_mask_agreement"
            } else {
                "frame_fallback"
            }
        }
        (1, _) => "single_region",
        (_, 1) => "region_consensus",
        _ => "multiple_taxa",
    };
    let unlisted: Vec<_> = if row["occurrence"]["status"] == "available" {
        taxa.iter()
            .filter(|t| t["rank"] == "species")
            .filter(|t| {
                reliable
                    .iter()
                    .map(|r| &r["suggestion"])
                    .chain([frame])
                    .any(|s| s["id"] == t["id"] && s["occurrence"].is_null())
            })
            .map(|t| &t["id"])
            .collect()
    } else {
        Vec::new()
    };
    let primary = taxa.first().cloned().unwrap_or(Value::Null);
    let primary_region = reliable.first().map(|r| &r["id"]);
    let supporting: Vec<_> = reliable.iter().map(|r| &r["id"]).collect();
    let tentative = regions.iter().find(|r| {
        flagged(r, "center_candidate") && r["recovered"] != true && !r["suggestion"].is_null()
    });
    json!({"unresolved_regions":unresolved,"unlisted":unlisted,"primary":primary,"method":method,"taxa":taxa,"primary_region":primary_region,
        "regions":supporting,"center_candidate":tentative.map(|r|&r["id"]),
        "frame_disagreement":primary["id"]!=frame["id"]})
}

#[cfg(test)]
mod tests {
    use super::*;
    fn region(id: u32, name: &str, d: f64) -> Value {
        json!({"id":id,"center_distance":d,"suggestion":{"id":name,"scientific":name,"score":0.95},"detection_score":0.98,"flags":[]})
    }
    fn photo(regions: Vec<Value>) -> Value {
        json!({"regions":regions,"suggestion":{"id":"frame","scientific":"frame"}})
    }
    #[test]
    fn center_orders_subjects_without_erasing_other_species() {
        let a = region(1, "gull", 0.4);
        let b = region(2, "eider", 0.02);
        let v = decide(&photo(vec![a, b]));
        assert_eq!(v["primary_region"], 2);
        assert_eq!(v["method"], "multiple_taxa");
        assert_eq!(v["taxa"][1]["id"], "gull");
        let v = decide(&photo(vec![
            region(1, "swallow", 0.1),
            region(2, "swallow", 0.3),
        ]));
        assert_eq!(v["method"], "region_consensus");
        assert_eq!(v["primary"]["id"], "swallow");
        assert!(v["primary"]["score"].is_null());
    }
    #[test]
    fn corroboration_can_break_a_close_call_but_preserves_unlisted_alternatives() {
        let mut p = photo(vec![
            region(1, "a", 0.15),
            region(2, "b", 0.18),
            region(3, "b", 0.28),
        ]);
        p["occurrence"] = json!({"status":"available"});
        let v = decide(&p);
        assert_eq!(v["primary_region"], 2);
        assert_eq!(v["unlisted"], json!(["b", "a"]));
        p["regions"][2]["flags"] = json!(["overlap"]);
        assert_eq!(decide(&p)["primary_region"], 1);
    }
    #[test]
    fn weak_and_rejected_regions_cannot_vote() {
        let mut a = region(1, "central", 0.);
        a["flags"] = json!(["tentative", "center_candidate"]);
        let mut b = region(2, "rejected", 0.1);
        b["non_bird"] = json!({"rejected":true});
        let v = decide(&photo(vec![a.clone(), b]));
        assert_eq!(v["primary"]["id"], "frame");
        assert_eq!(v["center_candidate"], 1);
        let v = decide(&photo(vec![a, region(3, "real", 0.3)]));
        assert_eq!(v["primary_region"], 3);
        assert_eq!(v["method"], "single_region");
        let mut p = photo(vec![]);
        p["suggestion"] = Value::Null;
        assert_eq!(decide(&p)["method"], "non_bird");
    }
}

#[test]
fn corroborated_split_keeps_the_bird() {
    let mut r = json!({"flags":["possible_split"],"detection_score":0.99,"original":[{"id":"a","score":0.71}],
        "masked":[{"id":"a","score":0.91}],"context":{"suggestions":[{"id":"a","score":0.99}]}});
    assert!(localized(&r));
    r["context"]["suggestions"][0]["id"] = json!("b");
    assert!(!localized(&r));
}
