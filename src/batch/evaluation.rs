use super::*;
use std::collections::BTreeSet;

fn sidecar(entry: &Value, root: Option<&str>) -> Option<Vec<String>> {
    if !text(&entry["reference"]["copy"]).is_empty() {
        return None;
    }
    let path = Path::new(entry["original"].as_str()?).with_extension("xmp");
    let path = if path.exists() {
        path
    } else {
        path.with_extension("XMP")
    };
    if fs::metadata(&path).ok()?.len() > 8 * 1024 * 1024 {
        return None;
    }
    let xml = fs::read_to_string(path).ok()?;
    let doc = roxmltree::Document::parse(&xml).ok()?;
    let rdf = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    let dc = "http://purl.org/dc/elements/1.1/";
    let tags: BTreeSet<_> = doc
        .descendants()
        .filter(|n| {
            n.has_tag_name((rdf, "li"))
                && n.parent().is_some_and(|p| {
                    p.has_tag_name((rdf, "Bag"))
                        && p.parent().is_some_and(|p| p.has_tag_name((dc, "subject")))
                })
        })
        .filter_map(|n| n.text())
        .map(str::trim)
        .collect();
    if !tags
        .iter()
        .any(|t| t.eq_ignore_ascii_case("Birds") || root.is_some_and(|r| t.eq_ignore_ascii_case(r)))
    {
        return None;
    }
    Some(
        tags.into_iter()
            .filter(|t| {
                let mut parts = t.split(' ');
                let g = parts.next().unwrap();
                let rest: Vec<_> = parts.collect();
                g.len() > 1
                    && g.as_bytes()[0].is_ascii_uppercase()
                    && g.bytes().skip(1).all(|c| c.is_ascii_lowercase())
                    && (1..=2).contains(&rest.len())
                    && rest.iter().all(|s| {
                        s.len() > 1
                            && s.as_bytes()[0].is_ascii_lowercase()
                            && s.bytes().all(|c| c.is_ascii_lowercase() || c == b'-')
                    })
            })
            .map(str::to_owned)
            .collect(),
    )
}
fn joined(v: &Value) -> String {
    list(v)
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}
fn distinct(rows: &[Value], k: &str) -> String {
    rows.iter()
        .filter_map(|x| x[k].as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join(", ")
}
pub(super) fn changed(r: &Value) -> Option<bool> {
    (r["weighted"].is_array()
        && r["non_bird"]["rejected"] != true
        && r["suggestion"]["rank"] != "genus")
        .then(|| r["suggestions"][0]["id"] != r["weighted"][0]["id"])
}
pub(super) fn taxa(v: &Value) -> String {
    list(&v["taxa"])
        .iter()
        .filter_map(|t| t["scientific"].as_str())
        .collect::<Vec<_>>()
        .join(", ")
}
fn measure(name: &str, job: &Job, p: &Value, r: &Value) -> Value {
    let reference = &p["reference"];
    let common = reference["common"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(text(&reference["keywords"]));
    let split = |field: &str| {
        text(&reference[field])
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let mut labels = split("scientific");
    let mut source = "Birding";
    if labels.is_empty() {
        labels = split("synonyms");
        if !labels.is_empty() || text(&reference["common"]).is_empty() {
            source = "keyword"
        }
        if labels.is_empty() && common.is_empty() {
            labels = sidecar(p, job.keyword_root.as_deref()).unwrap_or_default();
            source = if labels.is_empty() { "" } else { "XMP" };
        }
    }
    let has = |s: &Value| {
        labels
            .iter()
            .any(|l| l.eq_ignore_ascii_case(text(&s["scientific"])))
    };
    let labeled = !labels.is_empty() && !r.is_null();
    let frame = &r["suggestion"];
    let v = &r["verdict"];
    let rejected = &r["non_bird"]["rejected"];
    let unresolved = v["method"] == "unresolved" || v["primary"]["rank"] == "genus";
    let species: Vec<_> = list(&v["taxa"])
        .iter()
        .filter(|s| s["rank"] != "genus" && s["scientific"].is_string())
        .collect();
    let alerts = list(&r["surprises"]);
    let status = if r.is_null() {
        if job.mode == "embedded" {
            "preview-error"
        } else {
            "render-error"
        }
    } else if rejected == true {
        if labeled { "miss" } else { "non-bird" }
    } else if frame["rank"] == "genus" {
        "species-unresolved"
    } else if !labeled {
        "unlabeled"
    } else if has(frame) {
        "match"
    } else {
        "miss"
    };
    let rank = list(&r["suggestions"])
        .iter()
        .take(5)
        .position(has)
        .map(|i| i + 1);
    let regions = list(&r["regions"]);
    let mut row = json!({
    "batch":name,"photo_id":p["id"],"source_file":reference["source"],"copy":reference["copy"],
    "labels":labels.join(", "),"label_common":common,"label_source":source,
    "status":status,"suggestion":frame["scientific"],"score":frame["score"],
    "rejected":v["method"]=="non_bird","frame_rejected":rejected,"frame_review":joined(&r["frame_review_reasons"]),
    "non_bird_candidate":r["non_bird"]["scientific"],"non_bird_margin":r["non_bird"]["margin"],
    "method":r["suggestion_source"],"identification_rank":frame["rank"],"whole_top5_rank":rank,
    "any_region_match":labeled.then(||regions.iter().any(|x|has(&x["suggestion"]))),
    "regions":(!r.is_null()).then_some(regions.len()),"review":joined(&r["review_reasons"]),
    "detection_ms":r["timing_ms"]["detection"],"classification_render_ms":r["timing_ms"]["classification_and_rendering"],
    "render_error":p["error"],"mode":job.mode,"extraction_ms":p["extraction_ms"],
    "place":r["occurrence"]["place"],"location_status":r["occurrence"]["status"],
    "visual_leader":r["suggestions"][0]["scientific"],"changed_by_place":changed(r),
    "width":r["width"],"height":r["height"]
    });
    row.as_object_mut().unwrap().extend(json!({
 "needs_review":r["needs_review"],"clear_region":r["clear_region"],"diagnostics":joined(&r["diagnostics"]),
 "verdict_species_count":species.len(),"verdict_any_agrees":(labeled&&!species.is_empty()).then(||species.iter().any(|s|has(s))),
 "surprise_types":distinct(alerts,"kind"),"surprise_species":distinct(alerts,"scientific"),
 "strong_surprise":alerts.iter().any(|a|a["strong_crop"]==true),
 "verdict":v["primary"]["scientific"],"verdict_method":v["method"],"primary_region":v["primary_region"],
 "center_candidate":v["center_candidate"],"verdict_taxa":taxa(v),"verdict_unresolved":unresolved,
 "verdict_agrees":(labeled&&!unresolved&&!v.is_null()).then(||has(&v["primary"]))
 }).as_object().unwrap().clone());
    row
}

pub(super) fn write(
    dir: &Path,
    name: &str,
    job: &Job,
    results: &HashMap<&str, &Value>,
) -> Result<Vec<Value>> {
    let mut refs = json!({});
    let mut alerts = vec![];
    let mut rows = vec![];
    for p in &job.photos {
        let id = text(&p["id"]);
        let r = results.get(id).copied().unwrap_or(&Value::Null);
        let row = measure(name, job, p, r);
        if !r.is_null() && !text(&row["label_source"]).is_empty() {
            refs[id] = json!({"labels":row["labels"],"common":row["label_common"],"filename":row["source_file"],"source":row["label_source"],"status":row["status"],"region":row["any_region_match"],"verdict_agrees":row["verdict_agrees"],"verdict_any_agrees":row["verdict_any_agrees"]});
        }
        for a in list(&r["surprises"]) {
            let mut alert = json!({"batch":name,"photo_id":id,"image":r["report_image"],"place":r["occurrence"]["place"],"month":r["metadata"]["month"],
 "all_months_reports":a["annual_reports"],"month_total":r["occurrence"]["coverage"]["month_total"],"all_months_total":r["occurrence"]["coverage"]["annual_total"]});
            for k in [
                "region",
                "kind",
                "scientific",
                "common",
                "strong_crop",
                "visual_score",
                "visual_leader",
                "weighted_leader",
                "month_reports",
            ] {
                alert[k] = a[k].clone()
            }
            alerts.push(alert);
        }
        rows.push(row);
    }
    if !refs.as_object().unwrap().is_empty() {
        save(&dir.join("references.json"), &refs)?;
        let page = dir.join("report/index.html");
        let html = fs::read_to_string(&page)?;
        let marker = r#"<script type="application/json" id="references">"#;
        let data = refs.to_string().replace('<', r"\u003c");
        fs::write(
            page,
            html.replace(
                &format!("{marker}{{}}</script>"),
                &format!("{marker}{data}</script>"),
            ),
        )?;
    }
    let root = dir.parent().unwrap();
    summary::append(&root.join("surprises.csv"), &alerts)?;
    summary::append(&root.join("evaluation.csv"), &rows)?;
    if job.compare {
        summary::append(&dir.join("rows.csv"), &rows)?
    }
    Ok(rows)
}
