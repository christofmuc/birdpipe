use super::*;
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = env::temp_dir().join(format!(
            "Birdpipe trial {} {}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn table(path: &Path) -> Vec<HashMap<String, String>> {
    csv::Reader::from_path(path)
        .unwrap()
        .deserialize()
        .collect::<csv::Result<_>>()
        .unwrap()
}

#[test]
fn pairing_and_labels_are_independent_of_order_and_manifest() {
    let temp = Temp::new();
    let root = &temp.0;
    let original = root.join("original.NEF");
    fs::write(original.with_extension("xmp"),r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:dc="http://purl.org/dc/elements/1.1/">
 <dc:subject><rdf:Bag><rdf:li>Birds</rdf:li><rdf:li>Passer domesticus</rdf:li></rdf:Bag></dc:subject></rdf:RDF>"#).unwrap();
    for mode in ["embedded", "lightroom"] {
        let dir = root.join(mode).join("000001");
        fs::create_dir_all(dir.join("report")).unwrap();
        fs::write(
            dir.join("report/index.html"),
            r#"<script type="application/json" id="references">{}</script>"#,
        )
        .unwrap();
        let mut job:Job=serde_json::from_value(json!({"mode":mode,"trial":true,"compare":true,"backend":"cpu","photos":[
 {"id":"a","file":"a.jpg","reference":{"synonyms":"Anas platyrhynchos","source":"a, </script>.nef"}},
 {"id":"b","file":"b.jpg","original":original},
 {"id":"c","file":"c.jpg","original":original,"reference":{"copy":"Copy 1"}},
 {"id":"d","error":"Offline"},
 {"id":"e","file":"e.jpg","reference":{"scientific":"Larus canus"}}
 ]})).unwrap();
        if mode == "lightroom" {
            job.photos.reverse()
        }
        let manifest = json!(inputs(&job, "file")).to_string();
        assert!(
            !manifest.contains("Anas")
                && !manifest.contains("original")
                && !manifest.contains("reference")
        );
        let mut results = vec![];
        for id in ["a", "b", "c", "e"] {
            let s = if id == "e" {
                json!({"rank":"genus","scientific":"Larus sp."})
            } else {
                json!({"scientific":"Anas platyrhynchos","score":0.25})
            };
            let mut r = json!({"photo_id":id,"suggestion":s,"suggestions":[{"scientific":"Other"},s],"verdict":{"primary":s,"taxa":[s]}});
            if id == "b" {
                r["verdict"]["taxa"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"scientific":"Passer domesticus"}));
                r["surprises"] = json!([{"kind":"seasonal","strong_crop":true}]);
            }
            results.push(r);
        }
        summary::finish(&dir, &job, &json!({"results":results,"worker_pid":123}), 1.).unwrap();
        let html = fs::read_to_string(dir.join("report/index.html")).unwrap();
        assert!(html.contains("Passer domesticus") && !html.contains("</script>.nef"));
        let refs = read(&dir.join("references.json")).unwrap();
        assert_eq!(refs["b"]["source"], "XMP");
        assert!(refs["c"].is_null());
        assert_eq!(
            table(&root.join(mode).join("surprises.csv"))[0]["kind"],
            "seasonal"
        );
    }
    let rows = table(&root.join("embedded/evaluation.csv"));
    assert_eq!(rows[0]["whole_top5_rank"], "2");
    assert_eq!(rows[1]["verdict_agrees"], "False");
    assert_eq!(rows[1]["verdict_any_agrees"], "True");
    assert_eq!(rows[4]["verdict_agrees"], "");
    let pairs = table(&root.join("comparison.csv"));
    assert_eq!(
        pairs
            .iter()
            .map(|r| r["outcome"].as_str())
            .collect::<Vec<_>>(),
        ["both", "neither", "unlabeled", "incomplete", "unresolved"]
    );
}

#[test]
fn failed_inputs_do_not_start_models_or_drop_rows() {
    let temp = Temp::new();
    for (i, mode) in ["embedded", "lightroom"].iter().enumerate() {
        let dir = temp.0.join(format!("{i:06}"));
        fs::create_dir(&dir).unwrap();
        save(&dir.join("job.json"),&json!({"trial":true,"mode":mode,"backend":"cpu","photos":[{"id":"a","original":temp.0.join("missing.nef"),"error":"Missing input"}]})).unwrap();
        run(&dir).unwrap();
        assert_eq!(fs::read_to_string(dir.join("processed.txt")).unwrap(), "0");
        assert!(run(&dir).is_err());
    }
    let rows = table(&temp.0.join("evaluation.csv"));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["status"], "preview-error");
    assert_eq!(rows[1]["status"], "render-error");
    assert!(
        fs::read_to_string(temp.0.join("index.html"))
            .unwrap()
            .contains("Birdpipe did not run")
    );
}

#[test]
fn missing_render_is_an_error_and_canceled_jobs_have_no_outputs() {
    let temp = Temp::new();
    let dir = temp.0.join("000001");
    fs::create_dir(&dir).unwrap();
    let mut job = json!({"trial":true,"mode":"lightroom","canceled":true,"backend":"cpu","photos":[{"id":"a","file":dir.join("missing.jpg")}]});
    save(&dir.join("job.json"), &job).unwrap();
    assert!(run(&dir).is_err());
    assert!(!dir.join("batch.started").exists());
    job["canceled"] = json!(false);
    save(&dir.join("job.json"), &job).unwrap();
    run(&dir).unwrap();
    let rows = table(&temp.0.join("evaluation.csv"));
    assert_eq!(rows[0]["render_error"], "Lightroom render missing");
}

#[test]
fn jobs_preserve_detector_selection_and_default_to_mask() {
    use crate::detect::Kind;
    let mut job = json!({"mode":"standalone","backend":"coreml","photos":[]});
    assert_eq!(
        serde_json::from_value::<Job>(job.clone()).unwrap().detector,
        Kind::Mask
    );
    for kind in [Kind::Mask, Kind::Rfdetr, Kind::Faster] {
        job["detector"] = json!(kind);
        assert_eq!(
            serde_json::from_value::<Job>(job.clone()).unwrap().detector,
            kind
        );
    }
    job["detector"] = json!("unknown");
    assert!(serde_json::from_value::<Job>(job).is_err());
}
