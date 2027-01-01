use super::*;
use std::io::Read;
use tiny_http::{Header, Method, Request, Response, Server};

struct Session {
    root: PathBuf,
    report: Value,
    feedback: Feedback,
    html: String,
    _lock: File,
    stopped: bool,
}
fn script_data(v: &impl Serialize) -> Result<String> {
    Ok(serde_json::to_string(v)?.replace('<', r"\u003c"))
}
fn labels(bundle: Option<PathBuf>, report: &Value) -> Result<(Value, Option<PathBuf>)> {
    let explicit = bundle.is_some();
    let mut dirs = if let Some(b) = bundle {
        vec![b]
    } else {
        let mut d = Vec::new();
        if let Ok(layout) = crate::batch::Layout::load(None, true) {
            d.push(layout.bundle);
        }
        d.push(PathBuf::from("assets/birds"));
        d
    };
    for dir in dirs.drain(..) {
        let path = dir.join("bundle.json");
        if !explicit && !path.is_file() {
            continue;
        }
        let b: Value =
            serde_json::from_slice(&fs::read(&path).with_context(|| path.display().to_string())?)?;
        if b["taxonomy_revision"] == report["taxonomy_revision"] && b["labels"].is_array() {
            return Ok((b["labels"].clone(), Some(dir)));
        }
        ensure!(!explicit, "Bundle taxonomy does not match the report");
    }
    Ok((json!([]), None))
}

impl Session {
    fn open(options: &Options) -> Result<Self> {
        let root = directory(&options.report)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join(".review.lock"))?;
        lock.try_lock()
            .context("Another review server is using this report")?;
        let data = fs::read(root.join("results.json"))?;
        let hash = format!("{:x}", Sha256::digest(&data));
        let mut report: Value = serde_json::from_slice(&data)?;
        // Embedded previews may have been removed after inference. Retain the
        // original path for each matching host ID without rewriting results.json.
        if root.file_name().is_some_and(|s| s == "report") {
            let job_path = root.with_file_name("job.json");
            if job_path.is_file() {
                let job: Value = serde_json::from_slice(&fs::read(job_path)?)?;
                let originals: BTreeMap<_, _> = job["photos"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| Some((p["id"].as_str()?, p["original"].as_str()?)))
                    .filter(|(_, name)| !name.is_empty())
                    .collect();
                for photo in report["results"].as_array_mut().into_iter().flatten() {
                    if let Some(name) = photo["photo_id"].as_str().and_then(|id| originals.get(id))
                    {
                        photo["file"] = json!(name);
                    }
                }
            }
        }
        let photos = report["results"].as_array().context("Missing results")?;
        ensure!(
            report["version"] == 1 && !photos.is_empty(),
            "Expected a nonempty Birdpipe v1 report"
        );
        let mut ids = HashSet::new();
        for p in photos {
            let id = p["photo_id"].as_str().context("Photo without ID")?;
            ensure!(ids.insert(id), "Duplicate photo ID");
        }
        let path = root.join("feedback.json");
        let feedback = if path.try_exists()? {
            let mut f: Feedback = serde_json::from_slice(&fs::read(path)?)?;
            ensure!(
                f.version == 1 && f.report_sha256 == hash,
                "Feedback belongs to a different report or version"
            );
            for (id, r) in &mut f.photos {
                validate(
                    r,
                    photos
                        .iter()
                        .find(|p| p["photo_id"] == *id)
                        .context("Unknown saved photo")?,
                )?;
            }
            f
        } else {
            ensure!(
                !root.join("observations.json").exists() && !root.join("observations.csv").exists(),
                "Existing observations without feedback. Move them aside before reviewing."
            );
            Feedback {
                version: 1,
                report_sha256: hash,
                revision: 0,
                photos: BTreeMap::new(),
            }
        };
        let references = root
            .parent()
            .context("Missing report parent")?
            .join("references.json");
        let refs: Value = if references.is_file() {
            serde_json::from_slice(&fs::read(references)?)?
        } else {
            json!({})
        };
        let (taxa, bundle) = labels(options.bundle.clone(), &report)?;
        let profiles = crate::replay::review_profiles(&root, &report, &options.profiles).or_else(
            |e| -> Result<Value> {
                if !options.profiles.is_empty() {
                    return Err(e);
                }
                eprintln!("Profile switching unavailable: {e:#}");
                Ok(json!([]))
            },
        )?;
        let html = crate::review::template(bundle.as_deref())
            .replace("<title>", r#"<link rel="icon" href="data:,"><title>"#)
            .replace("connect-src 'none'", "connect-src 'self'")
            .replace("img-src 'self' file:", "img-src 'self' data:")
            .replace(
                "<!--EDITOR_STYLE-->",
                &format!("<style>{}</style>", include_str!("editor.css")),
            )
            .replace("/*EDITOR_SCRIPT*/", include_str!("editor.js"))
            .replace("__REPORT_DATA__", &script_data(&report)?);
        // Keep data insertions separate from the template to avoid recursive substitution.
        let (before, after) = html
            .split_once(r#"id="references">{}</script>"#)
            .context("Review template")?;
        let html = format!(
            r#"{before}id="references">{}</script><script type="application/json" id="taxa">{}</script><script type="application/json" id="profiles">{}</script>{after}"#,
            script_data(&refs)?,
            script_data(&taxa)?,
            script_data(&profiles)?
        );
        let s = Self {
            root,
            report,
            feedback,
            html,
            _lock: lock,
            stopped: false,
        };
        if s.feedback.revision > 0 {
            s.export()?;
        }
        Ok(s)
    }
    fn export(&self) -> Result<()> {
        let (json, csv) = self.feedback.exports(&self.report)?;
        atomic(&self.root.join("observations.json"), &json)?;
        atomic(&self.root.join("observations.csv"), &csv)
    }
    fn commit(&mut self, update: Update) -> Result<()> {
        let next = self.feedback.apply(&self.report, update)?;
        atomic(
            &self.root.join("feedback.json"),
            &serde_json::to_vec_pretty(&next)?,
        )?;
        self.feedback = next;
        self.export()
            .context("Feedback saved. Export failed. Restart review to regenerate observations")?;
        Ok(())
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name, value).unwrap()
}
fn reply<R: Read>(req: Request, response: Response<R>, mime: &str) {
    let _ = req.respond(
        response
            .with_header(header("Content-Type", mime))
            .with_header(header("X-Content-Type-Options", "nosniff"))
            .with_header(header("Cache-Control", "no-store"))
            .with_header(header("Referrer-Policy", "no-referrer"))
            .with_header(header("X-Frame-Options", "DENY")),
    );
}
fn error(req: Request, status: u16, msg: &str) {
    reply(
        req,
        Response::from_data(msg.as_bytes()).with_status_code(status),
        "text/plain; charset=utf-8",
    );
}
fn field<'a>(req: &'a Request, name: &'static str) -> Option<&'a str> {
    req.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}
pub(super) fn asset(route: &str) -> Option<&'static str> {
    let (dir, file) = route.split_once('/')?;
    if !file
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return None;
    }
    match (dir, file.rsplit_once('.')?.1) {
        ("photos", "jpg") => Some("image/jpeg"),
        ("photos" | "views", "png") => Some("image/png"),
        _ => None,
    }
}
fn handle(mut req: Request, s: &mut Session, host: &str, prefix: &str) {
    if field(&req, "Host") != Some(host) {
        return error(req, 403, "Invalid host");
    }
    let Some(route) = req.url().strip_prefix(prefix).map(str::to_owned) else {
        return error(req, 404, "Not found");
    };
    if req.method() == &Method::Post && matches!(route.as_str(), "feedback" | "stop") {
        if field(&req, "Origin") != Some(format!("http://{host}").as_str())
            || field(&req, "Content-Type") != Some("application/json")
        {
            return error(req, 403, "Invalid origin or content type");
        }
        if route == "stop" {
            s.stopped = true;
            return reply(req, Response::from_string("true"), "application/json");
        }
        const LIMIT: usize = 8 * 1024 * 1024;
        if req.body_length().is_none_or(|n| n > LIMIT) {
            return error(req, 413, "Too many edits in one save");
        }
        let Ok(update) = serde_json::from_reader::<_, Update>(req.as_reader().take(LIMIT as u64))
        else {
            return error(req, 400, "Invalid feedback format");
        };
        if s.feedback.revision != update.revision {
            return error(
                req,
                409,
                "Another tab saved changes. Reload before editing.",
            );
        }
        return match s.commit(update) {
            Ok(()) => reply(
                req,
                Response::from_string(s.feedback.revision.to_string()),
                "application/json",
            ),
            Err(e) => error(req, 422, &format!("{e:#}")),
        };
    }
    if req.method() != &Method::Get {
        return error(req, 405, "Method not allowed");
    }
    let mime = match route.as_str() {
        "" | "index.html" => {
            let html = s.html.replacen(
                "<!--EDITOR_STATE-->",
                &format!(
                    r#"<script type="application/json" id="historyData">{}</script>"#,
                    script_data(&s.feedback).unwrap()
                ),
                1,
            );
            return reply(
                req,
                Response::from_data(html.into_bytes()),
                "text/html; charset=utf-8",
            );
        }
        "feedback.json" | "observations.json" | "results.json" => "application/json",
        "observations.csv" => "text/csv; charset=utf-8",
        _ => match asset(&route) {
            Some(m) => m,
            None => return error(req, 404, "Not found"),
        },
    };
    let path = s.root.join(&route);
    if path.is_symlink() || path.parent().is_some_and(Path::is_symlink) {
        return error(req, 404, "Not found");
    }
    match File::open(path) {
        Ok(file) => {
            let mut response = Response::from_file(file);
            if route.ends_with(".json") || route.ends_with(".csv") {
                response = response.with_header(header(
                    "Content-Disposition",
                    &format!("attachment; filename=\"{route}\""),
                ));
            }
            reply(req, response, mime)
        }
        Err(_) => error(req, 404, "File not found. Save a decision first."),
    }
}

pub fn run(options: Options) -> Result<()> {
    let mut session = Session::open(&options)?;
    let server = Server::http("127.0.0.1:0").map_err(|e| anyhow::anyhow!("{e}"))?;
    let host = server.server_addr().to_string();
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|e| anyhow::anyhow!("{e}"))?;
    let prefix = format!("/{:032x}/", u128::from_be_bytes(nonce));
    let url = format!("http://{host}{prefix}");
    eprintln!(
        "Reviewing {} photos in {}. Press Ctrl+C to stop.",
        session.report["results"].as_array().unwrap().len(),
        session.root.display()
    );
    println!("{url}");
    if !options.no_open {
        let opener = if cfg!(windows) {
            "explorer.exe"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        if let Err(e) = std::process::Command::new(opener).arg(&url).spawn() {
            eprintln!("Open the URL above in a browser. {e}")
        }
    }
    for req in server.incoming_requests() {
        handle(req, &mut session, &host, &prefix);
        if session.stopped {
            break;
        }
    }
    Ok(())
}
