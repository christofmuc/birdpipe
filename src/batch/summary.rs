use super::*;
use std::io::Write;
fn cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        _ => v.to_string(),
    }
}
pub(super) fn append(path: &Path, rows: &[Value]) -> Result<()> {
    let Some(first) = rows.first() else {
        return Ok(());
    };
    let keys = first.as_object().unwrap().keys().collect::<Vec<_>>();
    let mut file = File::options().create(true).append(true).open(path)?;
    let fresh = file.metadata()?.len() == 0;
    if fresh {
        file.write_all(b"\xef\xbb\xbf")?
    }
    let mut writer = csv::Writer::from_writer(file);
    if fresh {
        writer.write_record(&keys)?
    }
    for row in rows {
        writer.write_record(keys.iter().map(|k| cell(&row[*k])))?
    }
    writer.flush()?;
    Ok(())
}
fn records(path: &Path) -> Result<Vec<Value>> {
    let mut reader = csv::Reader::from_path(path)?;
    let fields = reader.headers()?.clone();
    reader
        .records()
        .map(|r| {
            Ok(Value::Object(
                fields
                    .iter()
                    .zip(r?.iter())
                    .map(|(k, v)| (k.to_owned(), json!(v)))
                    .collect(),
            ))
        })
        .collect()
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
const HEAD: &str = r#"<!doctype html><meta charset=utf-8><title>Birdpipe</title>
<style>body{font:17px system-ui;margin:4em auto;max-width:65em;padding:0 2em;color:#173b39}a{color:#006657}li{margin:6px}summary{cursor:pointer}p{line-height:1.55}</style>"#;

fn pair(e: &Value, d: &Value) -> Value {
    let outcome = if !text(&e["render_error"]).is_empty() || !text(&d["render_error"]).is_empty() {
        "incomplete"
    } else if e["status"] == "species-unresolved" || d["status"] == "species-unresolved" {
        "unresolved"
    } else if text(&e["labels"]).is_empty() {
        "unlabeled"
    } else {
        match (e["status"] == "match", d["status"] == "match") {
            (true, true) => "both",
            (true, false) => "embedded",
            (false, true) => "lightroom",
            _ => "neither",
        }
    };
    let mut row = json!({"batch":e["batch"],"photo_id":e["photo_id"],"file":e["source_file"],"copy":e["copy"],"labels":e["labels"],"outcome":outcome,"agreement":(!text(&e["suggestion"]).is_empty()&&!text(&d["suggestion"]).is_empty()).then(||e["suggestion"]==d["suggestion"])});
    for (prefix, side) in [("embedded", e), ("lightroom", d)] {
        row[prefix] = side["suggestion"].clone();
        for (suffix, field) in [
            ("verdict", "verdict"),
            ("verdict_agrees", "verdict_agrees"),
            ("rejected", "rejected"),
            ("score", "score"),
            ("regions", "regions"),
            ("rank", "whole_top5_rank"),
            ("error", "render_error"),
        ] {
            row[format!("{prefix}_{suffix}")] = side[field].clone();
        }
    }
    row
}
fn compare(run: &Path, name: &str, developed: bool) -> Result<()> {
    let path = run.join("comparison.csv");
    if developed {
        let read_side = |side: &str| records(&run.join(side).join(name).join("rows.csv"));
        let mut by_id = HashMap::new();
        for r in read_side("lightroom")? {
            ensure!(
                by_id.insert(text(&r["photo_id"]).to_string(), r).is_none(),
                "Duplicate Lightroom ID"
            )
        }
        let mut pairs = vec![];
        for e in read_side("embedded")? {
            let d = by_id
                .remove(text(&e["photo_id"]))
                .context("Missing Lightroom comparison row")?;
            pairs.push(pair(&e, &d));
        }
        ensure!(by_id.is_empty(), "Unpaired Lightroom rows");
        append(&path, &pairs)?;
    }
    let mut html = format!(
        "{HEAD}<h1>Birdpipe | Camera and Lightroom</h1><a href='embedded/index.html'>NEF embedded JPEG</a> &nbsp; "
    );
    if path.exists() {
        html.push_str("<a href='lightroom/index.html'>Lightroom edits</a><p><a href='comparison.csv'>Compare predictions by photo</a></p>");
        let pairs = records(&path)?;
        let n = |s: &str| pairs.iter().filter(|r| r["outcome"] == s).count();
        html += &format!(
            "<h2>{} complete pairs with scientific labels</h2><p>Both matched {} · NEF only {} · Lightroom only {} · Neither {}</p><p>Species unresolved {} · Unlabeled pairs {} · Incomplete pairs {}</p>",
            n("both") + n("embedded") + n("lightroom") + n("neither"),
            n("both"),
            n("embedded"),
            n("lightroom"),
            n("neither"),
            n("unresolved"),
            n("unlabeled"),
            n("incomplete")
        );
    }
    if !developed {
        html += "Lightroom results pending"
    }
    fs::write(run.join("index.html"), html)?;
    Ok(())
}
fn totals(root: &Path) -> Result<String> {
    let rows = records(&root.join("batches.csv"))?;
    let sum = |k: &str| {
        rows.iter()
            .filter_map(|r| text(&r[k]).parse::<f64>().ok())
            .sum::<f64>()
    };
    let mut html=format!("<p>{} selected · {} analyzed · {} need review · {} unresolved · {} with earlier labels</p>
 <p>Earlier labels are unverified. Verdict agreement {} / {} · Frame {} / {} · Any region {} · Visual top five {}</p>
 <p>NEF extraction {:.2} s · Lightroom export {:.1} s · Engine including startup {:.1} s</p>
 <p><a href='evaluation.csv'>Per photo</a> · <a href='batches.csv'>Per batch</a></p>",
 sum("selected"),sum("rendered"),sum("needs_review"),sum("unresolved"),sum("labeled"),sum("verdict_matched"),sum("verdict_labeled"),
 sum("matched"),sum("labeled"),sum("region_matched"),sum("whole_top5"),sum("extraction_ms")/1000.,sum("render_seconds"),sum("engine_seconds"));
    if root.join("surprises.csv").is_file() {
        html += &format!(
            "<p><a href='surprises.csv'>Review unusual suggestions</a> · {} photos · {} with strong crop support</p>",
            sum("unusual_photos"),
            sum("strong_surprises")
        )
    }
    Ok(html)
}

pub(super) fn finish(dir: &Path, job: &Job, report: &Value, elapsed: f64) -> Result<()> {
    let root = dir.parent().unwrap();
    let name = dir.file_name().unwrap().to_str().unwrap();
    let results = list(&report["results"]);
    let by_id: HashMap<_, _> = results.iter().map(|r| (text(&r["photo_id"]), r)).collect();
    let rendered = results.len();
    let selected = job.photos.len();
    let needs = results.iter().filter(|r| r["needs_review"] == true).count();
    let unresolved = results
        .iter()
        .filter(|r| {
            r["verdict"]["method"] == "unresolved" || r["verdict"]["primary"]["rank"] == "genus"
        })
        .count();
    let rejected = results
        .iter()
        .filter(|r| r["verdict"]["method"] == "non_bird")
        .count();
    let mut line = if rendered == 0 {
        format!("Batch {name} | No usable inputs of {selected}. Birdpipe did not run.")
    } else {
        format!(
            "<a href='{name}/report/index.html'>Batch {name} | {rendered} analyzed of {selected}</a>"
        )
    };
    if needs > 0 {
        line += &format!(" · <a href='{name}/report/index.html#review'>Needs review {needs}</a>")
    }
    line += &format!(" · Species unresolved {unresolved} · Likely non-birds {rejected}");
    if let Some(place) = &job.place
        && rendered > 0
    {
        let applied = results
            .iter()
            .filter(|r| {
                r["occurrence"]["status"] == "available" && r["non_bird"]["rejected"] != true
            })
            .count();
        let changed = results
            .iter()
            .filter(|r| evaluation::changed(r) == Some(true))
            .count();
        line += &format!(
            " · {} · Weighted {applied} of {rendered}, changed {changed} top choices",
            escape(results[0]["occurrence"]["place"].as_str().unwrap_or(place))
        );
        if let Ok(msg) = fs::read_to_string(dir.join("place-warning.txt")) {
            line += &format!(" · <strong>{}</strong>", escape(&msg))
        }
    }
    let mut summary = String::new();
    if job.trial {
        let rows = evaluation::write(dir, name, job, &by_id)?;
        let count = |key: &str| rows.iter().filter(|r| r[key] == true).count();
        let matches = count("verdict_agrees");
        let comparable = rows
            .iter()
            .filter(|r| r["verdict_agrees"].is_boolean())
            .count();
        let labeled = rows
            .iter()
            .filter(|r| !text(&r["labels"]).is_empty() && by_id.contains_key(text(&r["photo_id"])))
            .count();
        let extraction = rows
            .iter()
            .filter_map(|r| r["extraction_ms"].as_f64())
            .sum::<f64>();
        let stats = json!({
        "mode":job.mode,"batch":name,"started":job.started,"selected":selected,"rendered":rendered,
        "extraction_ms":extraction,"render_seconds":job.render_seconds,"engine_seconds":elapsed,
        "needs_review":needs,"unresolved":unresolved,"rejected":rejected,"non_bird_vectors":report["non_bird_vectors_sha256"],
        "worker_pid":report["worker_pid"],"worker_reused":report["worker_reused"],"startup_ms":report["startup_ms"],
        "onnxruntime_version":report["onnxruntime_version"],"backend":report["backend"],"model":report["model_revision"],"taxonomy":report["taxonomy_revision"],"detector":report["detector_sha256"],
        "labeled":labeled,"unusual_photos":rows.iter().filter(|r|!text(&r["surprise_types"]).is_empty()).count(),
        "strong_surprises":count("strong_surprise"),"verdict_matched":matches,"verdict_labeled":comparable,
        "region_matched":count("any_region_match"),"matched":rows.iter().filter(|r|r["status"]=="match").count(),
        "whole_top5":rows.iter().filter(|r|!r["whole_top5_rank"].is_null()).count()
        });
        append(&root.join("batches.csv"), std::slice::from_ref(&stats))?;
        if labeled > 0 {
            line += &format!(
                " · Verdict agreement {matches} / {comparable} · Frame {} / {labeled}",
                stats["matched"]
            )
        }
        summary = totals(root)?;
    }
    let mut details = String::new();
    for p in &job.photos {
        let id = text(&p["id"]);
        let filename = p["original"]
            .as_str()
            .or(p["file"].as_str())
            .and_then(|s| Path::new(s).file_name()?.to_str())
            .unwrap_or(id);
        let label = if let Some(r) = by_id.get(id) {
            format!(
                "{} | {} | {}",
                text(&r["report_image"]),
                evaluation::taxa(&r["verdict"]),
                text(&r["verdict"]["method"])
            )
        } else {
            text(&p["error"]).into()
        };
        details += &format!("<li>{} | {}</li>", escape(filename), escape(&label));
    }
    let links = root.join("reports.html");
    writeln!(
        File::options().create(true).append(true).open(&links)?,
        "<p>{line}</p><details><summary>Files and results</summary><ol>{details}</ol></details>"
    )?;
    fs::write(
        root.join("index.html"),
        format!(
            "{HEAD}<h1>Birdpipe | {} review</h1>{summary}<h2>Completed batches</h2>{}",
            job.mode,
            fs::read_to_string(links)?
        ),
    )?;
    if job.compare {
        compare(root.parent().unwrap(), name, job.mode == "lightroom")?
    }
    Ok(())
}
