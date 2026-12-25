use anyhow::{Context, Result, ensure};
use birdpipe::Site;
use chrono::{Datelike, NaiveDate};
use clap::Parser;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};

#[derive(Parser)]
#[command(about = "Build monthly local reporting frequencies from paired eBird Basic Dataset TSVs")]
struct Args {
    #[arg(long)]
    sampling: PathBuf,
    #[arg(long)]
    observations: PathBuf,
    #[arg(long, allow_hyphen_values = true)]
    latitude: f64,
    #[arg(long, allow_hyphen_values = true)]
    longitude: f64,
    #[arg(long, default_value_t = 25.)]
    radius_km: f64,
    #[arg(long)]
    revision: String,
    #[arg(long)]
    output: PathBuf,
}

// Read only required columns and retain no observer names or comments.
fn scan<const N: usize>(
    file: &Path,
    columns: [&str; N],
    mut visit: impl FnMut([&str; N]) -> Result<()>,
) -> Result<()> {
    let mut lines = BufReader::new(File::open(file)?).lines();
    let header = lines.next().context("Empty TSV")??;
    let headers: Vec<_> = header.trim_start_matches('\u{feff}').split('\t').collect();
    let mut indices = [0; N];
    for (i, col) in columns.iter().enumerate() {
        indices[i] = headers
            .iter()
            .position(|v| v == col)
            .with_context(|| format!("Missing {col}"))?;
    }

    for (i, line) in lines.enumerate() {
        let line = line?;
        if line.is_empty() {
            continue;
        }
        let parts: Vec<_> = line.split('\t').collect();
        ensure!(
            parts.len() > *indices.iter().max().unwrap(),
            "Short row at line {}",
            i + 2
        );
        visit(indices.map(|idx| parts[idx]))
            .with_context(|| format!("{} line {}", file.display(), i + 2))?;
    }
    Ok(())
}

fn build(args: &Args) -> Result<Site> {
    let mut site = Site {
        version: 1,
        source: "eBird Basic Dataset".into(),
        revision: args.revision.clone(),
        latitude: args.latitude,
        longitude: args.longitude,
        radius_km: args.radius_km,
        months: BTreeMap::new(),
    };
    ensure!(site.valid(), "Invalid site or revision");
    let mut events = HashMap::new();
    let mut visits: HashMap<(u32, String), HashSet<String>> = HashMap::new();
    scan(
        &args.sampling,
        [
            "SAMPLING EVENT IDENTIFIER",
            "GROUP IDENTIFIER",
            "ALL SPECIES REPORTED",
            "OBSERVATION DATE",
            "LATITUDE",
            "LONGITUDE",
        ],
        |[event, group, complete, date, latitude, longitude]| {
            if complete != "1" {
                return Ok(());
            }
            let (lat, lon) = (latitude.parse::<f64>()?, longitude.parse::<f64>()?);
            ensure!(
                lat.abs() <= 90. && lon.abs() <= 180. && !event.is_empty(),
                "Invalid checklist"
            );
            if site.distance(lat, lon) > site.radius_km {
                return Ok(());
            }
            let month = NaiveDate::parse_from_str(date, "%Y-%m-%d")?.month();
            let key = (
                month,
                if group.is_empty() {
                    event.to_string()
                } else {
                    group.to_string()
                },
            );
            visits.entry(key.clone()).or_default();
            events.insert(event.to_string(), key);
            Ok(())
        },
    )?;
    ensure!(
        !visits.is_empty(),
        "No complete checklists in the requested radius"
    );
    scan(
        &args.observations,
        [
            "SAMPLING EVENT IDENTIFIER",
            "APPROVED",
            "CATEGORY",
            "SCIENTIFIC NAME",
        ],
        |[event, approved, category, scientific]| {
            if approved == "1"
                && matches!(category, "species" | "issf" | "form")
                && let Some(key) = events.get(event)
            {
                let mut words = scientific.split_whitespace();
                if let (Some(genus), Some(species)) = (words.next(), words.next()) {
                    visits
                        .get_mut(key)
                        .unwrap()
                        .insert(format!("{genus} {species}"));
                }
            }
            Ok(())
        },
    )?;
    ensure!(
        visits.values().any(|v| !v.is_empty()),
        "No matching approved species. Check the paired EBD files."
    );
    for ((month, _), names) in visits {
        let stats = site.months.entry(month).or_default();
        stats.checklists += 1;
        for name in names {
            *stats.counts.entry(name).or_default() += 1;
        }
    }
    Ok(site)
}

fn main() -> Result<()> {
    let args = Args::parse();
    let site = build(&args)?;
    serde_json::to_writer_pretty(File::create_new(args.output)?, &site)?;
    for (month, stats) in site.months {
        println!(
            "Month {month:02}   {} complete checklists   {} taxa",
            stats.checklists,
            stats.counts.len()
        );
    }
    Ok(())
}

#[test]
fn uses_complete_visits_including_non_detections() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("birdpipe-checklists-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let args = Args {
        sampling: dir.join("events.tsv"),
        observations: dir.join("species.tsv"),
        latitude: 48.,
        longitude: 11.,
        radius_km: 10.,
        revision: "test".into(),
        output: dir.join("unused"),
    };
    std::fs::write(
        &args.sampling,
        concat!(
            "SAMPLING EVENT IDENTIFIER\tGROUP IDENTIFIER\tALL SPECIES REPORTED\tOBSERVATION DATE\tLATITUDE\tLONGITUDE\n",
            "A\tG1\t1\t2024-01-03\t48\t11\nB\tG1\t1\t2024-01-03\t48\t11\n",
            "C\t\t1\t2024-01-04\t48\t11\nD\t\t0\t2024-01-03\t48\t11\n",
            "E\t\t1\t2024-01-03\t49\t11\nF\t\t1\t2024-02-02\t48\t11\n"
        ),
    )?;
    std::fs::write(
        &args.observations,
        concat!(
            "SAMPLING EVENT IDENTIFIER\tAPPROVED\tCATEGORY\tSCIENTIFIC NAME\n",
            "A\t1\tspecies\tAnas platyrhynchos\nB\t1\tissf\tAnas platyrhynchos platyrhynchos\n",
            "C\t0\tspecies\tAnas platyrhynchos\nD\t1\tspecies\tAnas platyrhynchos\n",
            "E\t1\tspecies\tAnas platyrhynchos\nF\t1\tspecies\tFulica atra\n"
        ),
    )?;
    let result = build(&args);
    std::fs::remove_file(args.sampling)?;
    std::fs::remove_file(args.observations)?;
    std::fs::remove_dir(dir)?;
    let site = result?;
    assert_eq!(site.months[&1].checklists, 2);
    assert_eq!(site.months[&1].counts["Anas platyrhynchos"], 1);
    assert_eq!(site.months[&2].counts["Fulica atra"], 1);
    Ok(())
}
