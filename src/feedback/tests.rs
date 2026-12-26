use super::*;

fn state() -> Feedback {
    Feedback {
        version: 1,
        report_sha256: "fixture".into(),
        revision: 0,
        photos: BTreeMap::new(),
    }
}
fn report() -> Value {
    json!({"version":1,"taxonomy_revision":"t","model_revision":"m","results":[{
        "photo_id":"host-id","width":400,"height":200,"file":"sample.jpg",
        "metadata":{"capture_time":"2024-01-01T10:00:00","latitude":-18.2},
        "occurrence":{"place":"Namibia"},
        "regions":[{"id":1,"box":[20,30,120,100],"suggestion":{"id":"a","common":"First","scientific":"A a"}}]
    }]})
}
fn decision() -> Value {
    json!({"status":"bird","confidence":"probable","rejected":[{"id":"a","common":"First","scientific":"A a"}],
        "accepted":{"id":"b","common":"Second","scientific":"B b"}})
}
fn update(status: &str, regions: Value) -> Update {
    serde_json::from_value(json!({"revision":0,"changes":{"host-id":{"status":status,"notes":"=formula","regions":regions}}})).unwrap()
}
#[test]
fn confirmation_groups_evidence_and_preserves_source() -> Result<()> {
    let mut hand = decision();
    hand["manual_box"] = json!([0.3, 0.2, 0.4, 0.8]);
    let mut other = decision();
    other["accepted"] = json!({"common":"Unlisted species","scientific":"","id":null});
    let regions = json!({"1":decision(),"m1":hand,"frame":other});
    let report = report();
    for status in ["draft", "skipped", "unresolved"] {
        let pending = state().apply(&report, update(status, regions.clone()))?;
        let (json, csv) = pending.exports(&report)?;
        let doc: Value = serde_json::from_slice(&json)?;
        assert_eq!(doc["observations"].as_array().unwrap().len(), 2);
        assert_eq!(
            csv::Reader::from_reader(csv.as_slice()).records().count(),
            2
        );
    }
    let confirmed = state().apply(&report, update("confirmed", regions.clone()))?;
    assert!(
        confirmed
            .apply(&report, update("confirmed", regions))
            .is_err()
    );
    let (json, csv) = confirmed.exports(&report)?;
    let doc: Value = serde_json::from_slice(&json)?;
    assert_eq!(doc["observations"].as_array().unwrap().len(), 2);
    let first = &doc["observations"][0];
    assert_eq!(first["photo_id"], "host-id");
    assert_eq!(first["source"]["place"], "Namibia");
    assert_eq!(first["source"]["metadata"]["latitude"], -18.2);
    assert_eq!(first["evidence"][0]["box"], json!([0.05, 0.15, 0.3, 0.5]));
    assert_eq!(first["evidence"][0]["predicted"]["id"], "a");
    assert_eq!(first["evidence"][1]["manual"], true);
    assert!(first["evidence"][1]["predicted"].is_null());
    let rows = csv::Reader::from_reader(csv.as_slice())
        .records()
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(rows.len(), 2);
    assert_eq!(&rows[0][11], "'=formula");
    Ok(())
}
#[test]
fn reject_conflicting_or_unknown_decisions() {
    let r = report();
    let bad = |regions| assert!(state().apply(&r, update("confirmed", regions)).is_err());
    bad(json!({}));
    bad(json!({"2":decision()}));
    bad(json!({"m1":decision()}));
    let mut d = decision();
    d["manual_box"] = json!([0.2, 0.2, 1.1, 0.9]);
    bad(json!({"m1":d}));
    for status in ["muted", "non_bird", "undecided"] {
        let mut d = decision();
        d["status"] = json!(status);
        bad(json!({"1":d}))
    }
    let mut d = decision();
    d["accepted"] = d["rejected"][0].clone();
    bad(json!({"1":d}));
    assert!(
        state()
            .apply(&r, update("no_bird", json!({"1":decision()})))
            .is_err()
    );
}
#[test]
fn discover_batch_and_replace_files() -> Result<()> {
    let base = std::env::temp_dir().join(format!("birdpipe-review-{}", std::process::id()));
    let dir = base.join("000001/report");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("results.json"), report().to_string())?;
    for path in [&base, &dir, &dir.join("results.json")] {
        assert_eq!(directory(path)?, dir)
    }
    let out = dir.join("feedback.json");
    atomic(&out, b"one")?;
    atomic(&out, b"two")?;
    assert_eq!(fs::read(out)?, b"two");
    fs::create_dir_all(base.join("000002/report"))?;
    fs::write(
        base.join("000002/report/results.json"),
        report().to_string(),
    )?;
    assert!(directory(&base).is_err());
    fs::remove_dir_all(base)?;
    Ok(())
}
