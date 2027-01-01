use crate::{
    Args,
    burst::{self, Features},
    input::Photo,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

fn evidence(item: &mut Value, key: &str) {
    if item["non_bird"]["rejected"] == true {
        item["suggestion"] = Value::Null;
        item["suggestion_source"] = json!("non_bird");
        item["review_reasons"] = json!(["likely_non_bird"]);
        return;
    }
    let visual = item[key][0].clone();
    let mut reasons = Vec::new();
    let weighted = item["weighted"].is_array();
    let mut suggestion = visual.clone();
    if weighted {
        suggestion = item["weighted"][0].clone();
        if visual["id"] != suggestion["id"] {
            reasons.push("occurrence_disagreement");
        }
        if visual["occurrence"].is_null() {
            reasons.push("visual_leader_unlisted");
        }
    }
    if visual["score"].as_f64().unwrap() < 0.8 {
        reasons.push("weak_visual_lead");
    }
    item["suggestion"] = suggestion;
    item["suggestion_source"] = json!(if weighted {
        "occurrence_weighted"
    } else {
        "visual"
    });
    item["review_reasons"] = json!(reasons);
}

fn genus(candidate: &Value) -> Option<&str> {
    let (name, epithet) = candidate["scientific"].as_str()?.split_once(' ')?;
    (!name.is_empty() && !epithet.is_empty()).then_some(name)
}

// Only combine views of the same detection. Location weighting is not an
// independent observation, so it cannot establish genus support.
fn shared_genus(region: &Value) -> Option<String> {
    let raw = &region["original"][0];
    let mask = &region["masked"][0];
    let name = genus(raw)?;
    if region["suggestion"].is_null() || raw["id"] == mask["id"] || genus(mask)? != name {
        return None;
    }
    for key in ["original", "masked"] {
        let support: f64 = region[key]
            .as_array()?
            .iter()
            .filter(|s| genus(s) == Some(name))
            .filter_map(|s| s["score"].as_f64())
            .sum();
        if support < 0.8 {
            return None;
        }
    }
    for other in [
        &region["shadow"][0],
        &region["context"]["suggestions"][0],
        &region["weighted"][0],
        &region["masked_weighted"][0],
    ] {
        if !other.is_null() && genus(other)? != name {
            return None;
        }
    }
    Some(name.to_string())
}

fn withhold_species(item: &mut Value, name: &str) {
    let common = match name {
        "Larus" => "Gull",
        "Polioptila" => "Gnatcatcher",
        _ => name,
    };
    item["suggestion"] = json!({"rank":"genus","id":format!("genus:{name}"),
        "scientific":format!("{name} sp."),"common":common});
    item["suggestion_source"] = json!("shared_genus");
    let reasons = item["review_reasons"].as_array_mut().unwrap();
    if !reasons.contains(&json!("species_unresolved")) {
        reasons.push(json!("species_unresolved"));
    }
}

// Keep localization distinct from species certainty. A location prior is
// context for the same pixels, not an additional observation of the bird.
fn assess_region(r: &mut Value, monthly_coverage: bool) {
    if r["suggestion"].is_null() {
        return;
    }
    let raw = &r["original"];
    let ranked = if r["weighted"].is_array() {
        &r["weighted"]
    } else {
        raw
    };
    let lead = &ranked[0];
    let score = |s: &Value| s["score"].as_f64().unwrap_or_default();
    let weak_unlisted = monthly_coverage && lead["occurrence"].is_null() && score(lead) < 0.8;
    let close = score(lead) < 0.5 || score(lead) - score(&ranked[1]) < 0.15;
    let reversal = raw[0]["id"] != lead["id"] && score(&raw[0]) >= 0.8;
    let mask = &r["masked"][0];
    let conflict = mask["id"] != lead["id"] && score(mask) >= 0.6;
    if !weak_unlisted && !close && !reversal && !conflict {
        return;
    }
    let mut reasons = vec![];
    if weak_unlisted {
        reasons.push("weak_unlisted_species");
    }
    if close {
        reasons.push("weak_species_separation");
    }
    if reversal {
        reasons.push("strong_visual_reversal");
    }
    if conflict {
        reasons.push("conflicting_mask");
    }
    let alternative = if raw[0]["id"] != lead["id"] {
        &raw[0]
    } else if close || weak_unlisted {
        &ranked[1]
    } else {
        mask
    };
    let candidates: Vec<_> = [lead, alternative]
        .into_iter()
        .filter(|s| !s.is_null())
        .cloned()
        .collect();
    let supported = genus(lead)
        .filter(|g| {
            let mass = |list: &Value| {
                list.as_array()
                    .into_iter()
                    .flatten()
                    .filter(|s| genus(s) == Some(*g))
                    .map(score)
                    .sum::<f64>()
            };
            genus(alternative) == Some(*g)
                && mass(raw) >= 0.8
                && mass(ranked) >= 0.8
                && (!conflict || genus(mask) == Some(*g))
        })
        .map(str::to_owned);
    r["uncertainty"] = json!({"reasons":reasons,"candidates":candidates});
    if let Some(g) = supported {
        withhold_species(r, &g);
    } else {
        r["suggestion"] = Value::Null;
        r["suggestion_source"] = json!("unresolved");
        r["review_reasons"]
            .as_array_mut()
            .unwrap()
            .push(json!("species_unresolved"));
    }
    r["review_reasons"]
        .as_array_mut()
        .unwrap()
        .extend(reasons.into_iter().map(Value::from));
}

// A long run of foreground on the boundary of the detector mask can
// indicate a clipped wing. Do not let that view alone veto a well-supported
// crop when both views still agree under the very same local prior.
fn unreliable_mask(r: &Value) -> bool {
    let Some(mask) = r["mask_28x28"].as_array() else {
        return false;
    };
    let n = crate::detect::MASK;
    if mask.len() != n * n {
        return false;
    }
    let raw = &r["original"][0];
    let score = |s: &Value| s["score"].as_f64().unwrap_or_default();
    if r["detection_score"].as_f64().unwrap_or_default() < 0.8
        || score(raw) < 0.65
        || raw["id"] == r["masked"][0]["id"]
        || raw["id"] != r["weighted"][0]["id"]
        || score(&r["weighted"][0]) < 0.9
        || raw["id"] != r["masked_weighted"][0]["id"]
        || score(&r["masked_weighted"][0]) < 0.6
    {
        return false;
    }
    [(0, 1), (n * (n - 1), 1), (0, n), (n - 1, n)]
        .into_iter()
        .any(|(start, step)| {
            let mut run = 0;
            (0..n).any(|i| {
                if mask[start + i * step].as_u64().unwrap_or_default() >= 128 {
                    run += 1
                } else {
                    run = 0
                }
                run >= n / 4
            })
        })
}

fn resolve_rank(row: &mut Value) {
    let monthly_coverage =
        row["occurrence"]["status"] == "available" && row["occurrence"]["coverage"].is_object();
    let regions = row["regions"].as_array_mut().unwrap();
    for region in regions.iter_mut() {
        if crate::verdict::supported_recovery(region) {
            region["recovered"] = json!(true);
            region["review_reasons"]
                .as_array_mut()
                .unwrap()
                .push(json!("crop_supported_recovery"));
        } else if unreliable_mask(region) {
            region["review_reasons"]
                .as_array_mut()
                .unwrap()
                .push(json!("mask_edge_contact"));
        } else if let Some(name) = shared_genus(region) {
            withhold_species(region, &name);
        } else if crate::verdict::localized(region) {
            assess_region(region, monthly_coverage);
        }
    }
    // Never generalize from one crop to a multi-subject photograph.
    if let [region] = regions.as_slice()
        && region["suggestion"]["rank"] == "genus"
        && let Some(name) = genus(&region["suggestion"]).map(str::to_owned)
        && genus(&row["suggestions"][0]) == Some(&name)
        && genus(&row["suggestion"]) == Some(&name)
    {
        withhold_species(row, &name);
    }
}

// Require strong visual evidence for the actual identification.
const SURPRISE_MIN: f64 = 0.8;

fn alert_candidate(item: &Value) -> Option<&Value> {
    if item["non_bird"]["rejected"] == true || !item["weighted"].is_array() {
        return None;
    }
    let frame = item["id"].is_null();
    if !frame
        && (!crate::verdict::localized(item) || item["detection_score"].as_f64()? < SURPRISE_MIN)
    {
        return None;
    }
    let visual = &item[if frame { "suggestions" } else { "original" }][0];
    (visual["score"].as_f64()? >= SURPRISE_MIN
        && !visual["id"].is_null()
        && visual["id"] == item["suggestion"]["id"]
        && visual["id"] == item["weighted"][0]["id"])
        .then_some(visual)
}

fn surprises(row: &Value, occ: &crate::input::Occurrence) -> Vec<Value> {
    let mut out = vec![];
    let Some(c) = &occ.coverage else { return out };
    let use_frame = row["verdict"].is_null()
        || matches!(
            row["verdict"]["method"].as_str(),
            Some("frame_fallback" | "frame_mask_agreement")
        );
    for item in std::iter::once(row)
        .filter(|_| use_frame)
        .chain(row["regions"].as_array().unwrap())
    {
        let Some(s) = alert_candidate(item) else {
            continue;
        };
        let weighted = &item["weighted"][0];
        let Some(name) = s["scientific"].as_str() else {
            continue;
        };
        let n = occ
            .names
            .get(name)
            .and_then(|p| p.reports)
            .unwrap_or_default();
        let Some((kind, annual)) = c.surprise(name, n) else {
            continue;
        };
        let mask = item["masked"][0]["id"] == s["id"];
        let flags = item["flags"].as_array();
        let supported = mask && flags.is_some_and(|fs| !fs.iter().any(|f| f == "clipped"));
        out.push(json!({"kind":kind,"region":item["id"],"scientific":name,"common":s["common"],
                "visual_leader":true,"visual_score":s["score"],"weighted_leader":s["id"]==weighted["id"],
                "month_reports":n,"annual_reports":annual,"mask_agrees":mask,"strong_crop":supported}));
    }
    out
}

// Frame diagnostics stay available when explicitly viewing the frame.
// The review queue follows the evidence actually used by the verdict.
fn photo_reasons(row: &mut Value) {
    row["frame_review_reasons"] = row["review_reasons"].clone();
    let v = &row["verdict"];
    let regions = row["regions"].as_array().unwrap();
    let mut reasons = vec![];
    if v["primary_region"].is_null() && v["method"] != "unresolved" {
        reasons = row["frame_review_reasons"].as_array().unwrap().clone();
        if regions.is_empty() {
            reasons.push(json!("no_detection"));
        } else {
            reasons.push(json!("frame_fallback"));
        }
    }
    for r in regions {
        if !v["regions"].as_array().unwrap().contains(&r["id"])
            && !v["unresolved_regions"]
                .as_array()
                .unwrap()
                .contains(&r["id"])
        {
            continue;
        }
        for reason in r["review_reasons"].as_array().unwrap() {
            if !reasons.contains(reason) {
                reasons.push(reason.clone());
            }
        }
    }
    row["review_reasons"] = json!(reasons);
}

pub(crate) fn attach_metadata(row: &mut Value, photo: &Photo) {
    row["photo_id"] = json!(photo.id);
    row["photo_sha256"] = json!(photo.digest);
    row["metadata"] = json!(photo.meta);
    row["manifest_overrides"] = json!(photo.overrides);
    row["occurrence"] = json!(photo.occurrence);
    row["occurrence"]["cached_species"] = json!(photo.occurrence.names.len());
    if photo.occurrence.status == "available" {
        if row["weighted"].is_null() {
            row["occurrence"]["status"] = json!("no_taxonomy_match");
        } else if photo.occurrence.checklists.is_none() && photo.occurrence.place.is_none() {
            row["occurrence"]["factor"] = json!(2);
        }
    }
}

fn annotate(row: &mut Value, photo: &Photo, detected: bool) {
    attach_metadata(row, photo);
    row["burst"] = Value::Null;
    decide(row, detected);
    let alerts = surprises(row, &photo.occurrence);
    add_alerts(row, &alerts);
    row["surprises"] = json!(alerts);
}

fn decide(row: &mut Value, detected: bool) {
    evidence(row, "suggestions");
    for region in row["regions"].as_array_mut().unwrap() {
        if let Some(obj) = region.as_object_mut() {
            obj.remove("recovered");
            obj.remove("uncertainty");
        }
        evidence(region, "original");
        let flags = region["flags"].as_array().unwrap().clone();
        region["review_reasons"]
            .as_array_mut()
            .unwrap()
            .extend(flags);
    }
    resolve_rank(row);
    if detected {
        row["verdict"] = crate::verdict::decide(row);
        photo_reasons(row);
    }
}

fn add_alerts(row: &mut Value, alerts: &[Value]) {
    for kind in ["geographic", "seasonal"] {
        if alerts.iter().any(|a| a["kind"] == kind) {
            row["review_reasons"]
                .as_array_mut()
                .unwrap()
                .push(json!(format!("{kind}_surprise")));
        }
    }
}

// Burst membership and rarity annotations are advisory. They never vote.
pub(crate) fn replay(row: &mut Value, original: &Value) {
    decide(row, true);
    if let Some(alerts) = original["surprises"].as_array() {
        add_alerts(row, alerts);
    }
    if original["burst"]["id"].is_string()
        && original["burst"]["id"] != row["verdict"]["primary"]["id"]
    {
        row["review_reasons"]
            .as_array_mut()
            .unwrap()
            .push(json!("burst_disagreement"));
    }
    triage(row);
}

// Manual triage is per photo. Keep all diagnostics even for cleared photos.
fn triage(row: &mut Value) {
    let v = &row["verdict"];
    let clear = row["regions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            let s = &r["suggestion"];
            let raw = &r["original"][0];
            v["regions"]
                .as_array()
                .is_some_and(|ids| ids.contains(&r["id"]))
                && s["rank"] != "genus"
                && s["id"].is_string()
                && s["id"] == raw["id"]
                && raw["score"].as_f64().unwrap_or_default() >= 0.5
                && s["score"].as_f64().unwrap_or_default() >= 0.90
        })
        .map(|r| r["id"].clone());
    row["needs_review"] = json!(clear.is_none());
    row["clear_region"] = json!(clear);
    row["diagnostics"] = row["review_reasons"].clone();
    if row["needs_review"] == false {
        row["review_reasons"] = json!([]);
    } else if row["review_reasons"].as_array().is_some_and(Vec::is_empty) {
        row["review_reasons"] = json!(["no_clear_species"]);
    }
}

pub fn prepare(dir: &Path) -> Result<()> {
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(dir).with_context(|| format!("Creating {}", dir.display()))?;
    fs::create_dir(dir.join("photos"))?;
    fs::create_dir(dir.join("views"))?;
    Ok(())
}

/// Optional local translations never affect model rankings or exported taxon IDs.
pub(crate) fn template(bundle: Option<&Path>) -> String {
    let template = include_str!("review.html").replace(
        "__TRAINING_COUNTS__",
        include_str!("training_counts.json").trim(),
    );
    let Some(data) = bundle
        .and_then(|p| fs::read(p.join("german.json")).ok())
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| {
            serde_json::from_value::<std::collections::BTreeMap<String, String>>(v["names"].clone())
                .ok()
        })
    else {
        return template;
    };
    let names = serde_json::to_string(&data)
        .unwrap()
        .replace('<', r"\u003c");
    template.replace(
        r#"id="german">{}</script>"#,
        &format!(r#"id="german">{names}</script>"#),
    )
}

fn write_report(dir: &Path, report: &mut Value, photos: &[Photo], bundle: &Path) -> Result<()> {
    for (i, photo) in photos.iter().enumerate() {
        let mut header = [0u8; 12];
        fs::File::open(&photo.path)?.read_exact(&mut header)?;
        let ext = match image::guess_format(&header)? {
            image::ImageFormat::Jpeg => "jpg",
            image::ImageFormat::Png => "png",
            _ => anyhow::bail!("Review requires JPEG or PNG"),
        };
        let name = format!("photos/{i:04}.{ext}");
        fs::copy(&photo.path, dir.join(&name))?;
        report["results"][i]["report_image"] = json!(name);
    }
    render(dir, report, Some(bundle))
}

pub(crate) fn render(dir: &Path, report: &Value, bundle: Option<&Path>) -> Result<()> {
    fs::write(dir.join("results.json"), serde_json::to_vec_pretty(report)?)?;
    // Escape the HTML parser's script terminator, even for hostile filenames.
    let data = serde_json::to_string(report)?.replace('<', "\\u003c");
    fs::write(
        dir.join("index.html"),
        template(bundle).replace("__REPORT_DATA__", &data),
    )?;
    Ok(())
}

// Called after inference, while ort still holds the configured library.
// The Rust crate's API version and the native runtime release can differ.
fn runtime_version() -> Result<String> {
    let path = std::env::var_os("ORT_DYLIB_PATH").context("Missing ORT_DYLIB_PATH")?;
    library_version(std::path::Path::new(&path))
}

pub(crate) fn library_version(path: &std::path::Path) -> Result<String> {
    anyhow::ensure!(
        path.is_absolute() && path.is_file(),
        "Expected an absolute native library path"
    );
    // SAFETY: use only the trusted runtime from the installation configuration.
    // OrtGetApiBase uses the stable C ABI. Copy the version string while the
    // library handle is alive. Neither pointer is owned by the caller.
    unsafe {
        let lib = libloading::Library::new(path)?;
        let get_base = lib.get::<unsafe extern "system" fn() -> *const ort::sys::OrtApiBase>(
            b"OrtGetApiBase\0",
        )?;
        let base = get_base().as_ref().context("Missing ONNX Runtime API")?;
        let version = (base.GetVersionString)();
        ensure!(!version.is_null(), "Missing ONNX Runtime version");
        Ok(std::ffi::CStr::from_ptr(version).to_str()?.to_owned())
    }
}

#[test]
#[ignore = "requires ORT_DYLIB_PATH pointing to the pinned native release"]
fn verifies_native_runtime() -> Result<()> {
    let _builder = ort::session::Session::builder()?;
    assert_eq!(runtime_version()?, crate::RUNTIME_RELEASE);
    Ok(())
}

pub fn finish(
    args: &Args,
    photos: &[Photo],
    features: &[Features],
    mut report: Value,
) -> Result<()> {
    report["version"] = json!(1);
    report["onnxruntime_version"] = json!(runtime_version()?);
    let rows = report["results"].as_array_mut().unwrap();
    ensure!(
        rows.len() == photos.len() && features.len() == photos.len(),
        "Incomplete frame batch"
    );
    for (row, photo) in rows.iter_mut().zip(photos) {
        annotate(row, photo, args.detector.is_some());
    }
    if args.detector.is_some() {
        burst::annotate(photos, features, rows);
        rows.iter_mut().for_each(triage);
    }
    if let Some(dir) = &args.report {
        write_report(dir, &mut report, photos, &args.bundle)?;
    }
    serde_json::to_writer_pretty(io::stdout().lock(), &report)?;
    println!();
    Ok(())
}

#[test]
fn shared_genus_requires_same_subject_and_consistent_evidence() {
    let a = json!({"scientific":"Larus cachinnans","id":"a","score":0.98});
    let b = json!({"scientific":"Larus michahellis","id":"b","score":0.92});
    let crop = json!({"original":[a],"masked":[b],"suggestion":a,"review_reasons":[]});
    let frame = json!({"regions":[crop],"suggestion":b,"suggestions":[b],"review_reasons":[]});
    let mut row = frame.clone();
    resolve_rank(&mut row);
    assert_eq!(row["suggestion"]["common"], "Gull");
    assert_eq!(row["regions"][0]["suggestion"]["scientific"], "Larus sp.");
    assert_eq!(row["regions"][0]["masked"][0], b);
    assert!(row["suggestion"]["score"].is_null());
    let mut mixed = frame.clone();
    mixed["regions"] = json!([crop, crop]);
    resolve_rank(&mut mixed);
    assert_eq!(mixed["suggestion"], b);
    for changed in [
        a,
        json!({"id":"c","scientific":"Sterna hirundo","score":0.99}),
        json!({"id":"b","scientific":"Larus michahellis","score":0.2}),
        Value::Null,
    ] {
        let mut row = frame.clone();
        row["regions"][0]["masked"][0] = changed;
        resolve_rank(&mut row);
        assert_eq!(row["suggestion"], b);
    }
}

#[test]
fn uncertain_species_does_not_restore_frame_winner() {
    let a =
        json!({"id":"a","common":"Black-capped","scientific":"Polioptila nigriceps","score":0.93});
    let b =
        json!({"id":"b","common":"Black-tailed","scientific":"Polioptila melanura","score":0.66});
    let mut r = json!({"id":1,"detection_score":0.995,"center_distance":0.1,"flags":[],"review_reasons":[],
        "original":[a],"weighted":[b,a],"suggestion":b,"masked":[{"id":"c","scientific":"Dryoscopus cubla","score":0.44}]});
    r["weighted"][1]["score"] = json!(0.30);
    let mut reversal = r.clone();
    assess_region(&mut reversal, false);
    assert_eq!(reversal["suggestion"]["rank"], "genus");
    r["weighted"][0]["score"] = json!(0.452);
    r["weighted"][1]["score"] = json!(0.385);
    r["original"][0]["score"] = json!(0.693);
    r["original"]
        .as_array_mut()
        .unwrap()
        .push(json!({"scientific":"Polioptila albiloris","score":0.15}));
    let mut row = json!({"regions":[r],"suggestions":[a],"suggestion":b,"review_reasons":[]});
    resolve_rank(&mut row);
    let v = crate::verdict::decide(&row);
    assert_eq!(v["primary"]["scientific"], "Polioptila sp.");
    assert_eq!(v["primary_region"], 1);
    assert_eq!(row["regions"][0]["weighted"], r["weighted"]);
    assert_eq!(row["regions"][0]["uncertainty"]["candidates"][1]["id"], "a");
    r["weighted"][1]["scientific"] = json!("Other species");
    r["original"][0]["scientific"] = json!("Other species");
    assess_region(&mut r, false);
    let v = crate::verdict::decide(&json!({"regions":[r],"suggestion":b}));
    assert_eq!(v["method"], "unresolved");
    assert!(v["primary"].is_null());
}

#[test]
fn surprise_requires_strong_visual_evidence_before_weighting() {
    let mut frame = json!({"suggestions":[{"id":"a","score":0.62969}],"weighted":[{"id":"a","score":0.9353}],"suggestion":{"id":"a"}});
    assert!(alert_candidate(&frame).is_none());
    frame["suggestions"][0]["score"] = json!(0.80);
    frame["weighted"][0]["score"] = json!(0.85);
    assert!(alert_candidate(&frame).is_some());
    frame["weighted"][0]["id"] = json!("b");
    assert!(alert_candidate(&frame).is_none());
    let mut crop = json!({"id":1,"detection_score":0.79,"flags":[],"original":[{"id":"a","score":0.99}],"weighted":[{"id":"a"}],"suggestion":{"id":"a"}});
    assert!(alert_candidate(&crop).is_none());
    crop["detection_score"] = json!(0.80);
    assert!(alert_candidate(&crop).is_some());
    crop["flags"] = json!(["suspected_fragment"]);
    assert!(alert_candidate(&crop).is_none());
    crop["flags"] = json!([]);
    crop["non_bird"] = json!({"rejected":true});
    assert!(alert_candidate(&crop).is_none());
}

#[test]
fn decisive_region_owns_review_status() {
    let mut row = json!({"review_reasons":["likely_non_bird","weak_visual_lead"],"regions":[{"id":1,"review_reasons":[]},{"id":2,"review_reasons":["tentative"]}],
        "verdict":{"primary_region":1,"regions":[1],"unresolved_regions":[]}});
    photo_reasons(&mut row);
    assert_eq!(row["review_reasons"], json!([]));
    assert_eq!(row["frame_review_reasons"][0], "likely_non_bird");
}

#[test]
fn truncated_mask_cannot_veto_agreeing_local_views() {
    let mut mask = vec![0; 28 * 28];
    for y in 8..18 {
        mask[y * 28 + 27] = 255;
    }
    let mut r = json!({"id":1,"detection_score":0.95,"mask_28x28":mask,
        "original":[{"id":"a","score":0.71}],"masked":[{"id":"b","score":0.91}],
        "weighted":[{"id":"a","score":0.99}],"masked_weighted":[{"id":"a","score":0.73}]});
    assert!(unreliable_mask(&r));
    r["masked_weighted"][0]["id"] = json!("b");
    assert!(!unreliable_mask(&r));
}

#[test]
fn corroborated_center_can_outweigh_a_conflicting_mask_and_rejected_box() {
    let bird = json!({"id":"a","scientific":"Example bird","score":0.999});
    let mut row = json!({"suggestion":{"id":"frame"},"regions":[
        {"id":1,"non_bird":{"rejected":true}},
        {"id":2,"flags":["tentative","center_candidate","mask_disagreement"],
         "non_bird":{"rejected":false,"margin":-12.0},"center_distance":0.1,"detection_score":0.13,
         "review_reasons":["mask_disagreement"],"suggestion":bird,"original":[bird],"shadow":[bird],
         "masked":[{"id":"b","scientific":"Example other","score":0.99}]}
    ]});
    for (key, value) in [
        ("shadow", json!([])),
        ("non_bird", json!({"rejected":true,"margin":3})),
        ("suggestion", json!({"id":"b","score":1})),
    ] {
        let mut r = row["regions"][1].clone();
        r[key] = value;
        assert!(!crate::verdict::supported_recovery(&r));
    }
    resolve_rank(&mut row);
    let v = crate::verdict::decide(&row);
    assert_eq!(v["primary_region"], 2);
    assert_eq!(v["primary"]["id"], "a");
    assert!(v["center_candidate"].is_null());
    assert_eq!(row["regions"][1]["review_reasons"][0], "mask_disagreement");
}

#[test]
fn unlisted_requires_more_support_with_monthly_coverage() {
    for (score, coverage, accepted) in [(0.6, true, false), (0.9, true, true), (0.6, false, true)] {
        let bird = json!({"id":"a","score":score});
        let mut r =
            json!({"original":[bird],"weighted":[bird],"suggestion":bird,"review_reasons":[]});
        assess_region(&mut r, coverage);
        assert_eq!(!r["suggestion"].is_null(), accepted);
    }
}

#[test]
fn any_clear_subject_clears_the_photo_but_keeps_diagnostics() {
    let bird = json!({"id":"a","score":0.95});
    let row = json!({"review_reasons":["mask_disagreement"],"verdict":{"regions":[2]},
        "regions":[{"id":1},{"id":2,"original":[bird],"suggestion":bird}]});
    let mut resolved = row.clone();
    triage(&mut resolved);
    assert_eq!(resolved["clear_region"], 2);
    assert_eq!(resolved["needs_review"], false);
    assert_eq!(resolved["review_reasons"], json!([]));
    assert_eq!(resolved["diagnostics"], row["review_reasons"]);
    for (field, value) in [
        ("rank", json!("genus")),
        ("score", json!(0.7)),
        ("id", json!("other")),
    ] {
        let mut uncertain = row.clone();
        uncertain["regions"][1]["suggestion"][field] = value;
        triage(&mut uncertain);
        assert_eq!(uncertain["needs_review"], true);
    }
}
