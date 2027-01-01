//! Exercise the public commands with synthetic data and no ONNX runtime.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
struct Fixture(PathBuf);
impl Fixture {
    fn new(case: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "birdpipe replay {case} {} {}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn save(&self, file: &str, v: &Value) -> String {
        let b = serde_json::to_vec(v).unwrap();
        fs::write(self.0.join(file), &b).unwrap();
        format!("{:x}", Sha256::digest(b))
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_birdpipe"))
            .args(args)
            .env("ORT_DYLIB_PATH", "missing")
            .current_dir(&self.0)
            .output()
            .unwrap()
    }
    fn json(&self, args: &[&str]) -> Value {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn report() -> Value {
    let a = json!({"id":"a","common":"First","scientific":"Test alpha","score":0.97});
    let b = json!({"id":"b","common":"Second","scientific":"Test beta","score":0.98});
    let region = |id: u8, rank: &Value| {
        json!({"id":id,"original":[rank],"center_distance":id as f64/10.,
        "flags":[],"box":[10,20,30,40],"detection_score":0.9,"suggestion":b,"recovered":true})
    };
    json!({"version":1,"taxonomy_revision":"t","detector":"mask","results":[
        {"photo_id":"p","width":100,"height":100,"suggestions":[b],"regions":[region(1,&a),region(2,&b)],
        "needs_review":true,"verdict":{"primary":b},"surprises":[{"kind":"seasonal"}],"burst":{"id":"b"}},
        {"photo_id":"q","suggestions":[a],"regions":[]},
        {"photo_id":"r","suggestions":[a],"regions":[],"non_bird":{"rejected":true}}
    ]})
}
#[test]
fn legacy_replay_discards_stale_outputs_and_preserves_input() {
    let f = Fixture::new("legacy");
    let mut src = report();
    let before = f.save("results.json", &src);
    let out = f.json(&["replay", "."]);
    let first = &out["results"][0];
    assert_eq!(first["verdict"]["primary"]["id"], "a");
    assert_eq!(first["verdict"]["method"], "multiple_taxa");
    assert_eq!(first["needs_review"], false);
    assert_eq!(first["regions"][0]["recovered"], Value::Null);
    assert_eq!(
        first["diagnostics"],
        json!(["seasonal_surprise", "burst_disagreement"])
    );
    assert_eq!(out["results"][1]["verdict"]["method"], "frame_fallback");
    assert_eq!(out["results"][2]["verdict"]["method"], "non_bird");
    assert!(!f.run(&["verdict", ".", "--check"]).status.success());
    assert_eq!(
        format!(
            "{:x}",
            Sha256::digest(fs::read(f.0.join("results.json")).unwrap())
        ),
        before
    );
    src["results"][0]["regions"][0]["original"] = json!([]);
    f.save("results.json", &src);
    assert!(!f.run(&["verdict", "."]).status.success());
}
#[test]
fn independent_labels_score_photos_and_taxa_separately() {
    let f = Fixture::new("csv");
    f.save("results.json", &report());
    let file = f.0.join("truth.csv");
    let args = ["evaluate", ".", "--labels", "truth.csv"];
    fs::write(&file, "photo_id,taxon_id\np,b\nq,x\np,a\n").unwrap();
    let m = &f.json(&args)["evaluation"];
    assert_eq!(m["scored_photos"], 2);
    assert_eq!(m["unscored_photos"], 1);
    assert_eq!(m["observations"], 3);
    assert_eq!(m["observations_in_verdict_taxa"], 2);
    assert_eq!(m["primary"]["match"], 1);
    assert_eq!(m["primary"]["different"], 1);
    let with_dir = ["evaluate", ".", "--labels", "truth.csv", "-o", "out"];
    assert!(f.run(&with_dir).status.success());
    assert!(f.0.join("out/photos.csv").is_file());
    assert!(!f.run(&with_dir).status.success());
    for bad in ["missing,a\n", "p,a\np,a\n", "p,\n"] {
        fs::write(&file, format!("photo_id,taxon_id\n{bad}")).unwrap();
        assert!(!f.run(&args).status.success());
    }
}
#[test]
fn reviews_bind_to_source_and_match_geometry_without_region_numbers() {
    let f = Fixture::new("review");
    let hash = f.save("results.json", &report());
    let obs = json!({"version":1,"taxonomy_revision":"t","report_sha256":hash,"revision":3,"observations":[
    {"photo_id":"p","taxon":{"id":"a"},"evidence":[{"region_id":"77","box":[0.1,0.2,0.3,0.4]}]},
    {"photo_id":"q","taxon":{"id":null,"common":"custom"}}]});
    f.save("observations.json", &obs);
    let args = ["evaluate", "."];
    let m = &f.json(&args)["evaluation"];
    assert_eq!(m["custom_excluded"], 1);
    assert_eq!(m["regions"]["matched_boxes"], 1);
    assert_eq!(m["regions"]["crop_top1"], 1);
    f.save(
        "feedback.json",
        &json!({"version":1,"revision":2,"report_sha256":hash,"photos":{}}),
    );
    assert!(String::from_utf8_lossy(&f.run(&args).stderr).contains("Stale observations"));
    f.save("results.json",&json!({"version":1,"taxonomy_revision":"t","detector":"mask","results":[report()["results"][1]]}));
    assert!(String::from_utf8_lossy(&f.run(&args).stderr).contains("source report"));
}
#[test]
fn evidence_files_are_bound_and_override_cached_rankings() {
    let f = Fixture::new("scores");
    let mut src = report();
    let bytes = 1.5_f32.to_le_bytes();
    fs::write(f.0.join("scores.f32"), bytes).unwrap();
    let mut archive = src.clone();
    archive["scores"] = json!({"format":"logits-f32le","views":[{"view":"frame"}],
     "bundle":{"labels":[{"id":"a"}]},"sha256":format!("{:x}",Sha256::digest(bytes))});
    src["evidence_version"] = json!(1);
    src["evidence_sha256"] = json!(f.save("evidence.json", &archive));
    src["results"][0]["regions"][0]["original"][0]["id"] = json!("changed");
    f.save("results.json", &src);
    let args = ["verdict", "."];
    assert_eq!(f.json(&args)["results"][0]["verdict"]["primary"]["id"], "a");
    fs::write(f.0.join("scores.f32"), 2_f32.to_le_bytes()).unwrap();
    assert!(String::from_utf8_lossy(&f.run(&args).stderr).contains("score matrix"));
    f.save("evidence.json", &json!({}));
    assert!(String::from_utf8_lossy(&f.run(&args).stderr).contains("Evidence hash mismatch"));
}
