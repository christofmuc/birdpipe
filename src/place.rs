//! Opt-in name resolution and monthly bird counts. No photo data enters this module.
use anyhow::{Context, Result, ensure};
use isocountry::CountryCode as Country;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

const GADM: &str = "https://api.gbif.org/v1/geocode/gadm/search";
const PHOTON: &str = "https://photon.komoot.io/api/";
const OCC: &str = "https://api.gbif.org/v1/occurrence/search";
fn norm(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
fn country(s: &str) -> Option<Country> {
    Country::for_alpha2_caseless(s)
        .or_else(|_| Country::for_alpha3_caseless(s))
        .ok()
        .or_else(|| Country::iter().find(|c| norm(c.name()) == s).copied())
}
fn get(agent: &ureq::Agent, url: &str, params: &[(&str, &str)]) -> Result<Value> {
    let mut req = agent.get(url);
    for (k, v) in params {
        req = req.query(k, v);
    }
    Ok(req
        .call()
        .with_context(|| format!("Lookup failed at {url}"))?
        .body_mut()
        .read_json()?)
}
fn save(path: &Path, v: &Value) -> Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_vec(v)?)?;
    fs::rename(tmp, path)?;
    Ok(())
}
fn read(path: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
fn index(agent: &ureq::Agent, path: &Path) -> Result<Vec<Value>> {
    if path.exists() {
        return Ok(serde_json::from_slice(&fs::read(path)?)?);
    }
    let mut all = vec![];
    loop {
        let page = get(
            agent,
            GADM,
            &[
                ("gadmLevel", "1"),
                ("limit", "1000"),
                ("offset", &all.len().to_string()),
            ],
        )?;
        let rows = page["results"]
            .as_array()
            .context("Missing GBIF region list")?;
        ensure!(
            !rows.is_empty() && rows.iter().all(|r| r["gadmLevel"] == 1),
            "Invalid GBIF region page"
        );
        all.extend_from_slice(rows);
        if page["endOfRecords"] == true {
            ensure!(page["count"] == all.len(), "Incomplete region index");
            break;
        }
        ensure!(all.len() < 20000, "Unexpected GBIF pagination");
    }
    save(path, &json!(all))?;
    Ok(all)
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Area {
    place: String,
    scope: String,
    key: String,
}
fn national(c: Country) -> Area {
    Area {
        place: c.name().into(),
        scope: format!("country={}", c.alpha2()),
        key: format!("country-{}", c.alpha2()),
    }
}
fn same(v: &Value, s: &str) -> bool {
    v.as_str().is_some_and(|x| norm(x) == s)
}
fn administrative(parts: &[&str], rows: &[Value]) -> Result<Option<Area>> {
    let name = parts[0];
    let mut found = vec![];
    if parts.len() == 1
        && let Some(c) = country(name)
    {
        found.push(national(c));
    }
    if parts.len() > 2 {
        return Ok(None);
    }
    for row in rows {
        let parent = &row["higherRegions"][0];
        let Some(c) = parent["id"]
            .as_str()
            .and_then(|code| Country::for_alpha3(code).ok())
        else {
            continue;
        };
        if parts.len() == 2 && country(parts[1]) != Some(c) && !same(&parent["name"], parts[1]) {
            continue;
        }
        let alias = ["variantName", "nonLatinName"].iter().any(|k| {
            row[k]
                .as_array()
                .is_some_and(|xs| xs.iter().any(|x| same(x, name)))
        });
        if !same(&row["name"], name) && !alias {
            continue;
        }
        let id = row["id"].as_str().context("Missing boundary ID")?;
        ensure!(
            id.starts_with(&format!("{}.", c.alpha3()))
                && id
                    .bytes()
                    .all(|x| x.is_ascii_alphanumeric() || b"._".contains(&x)),
            "Invalid boundary ID"
        );
        found.push(Area {
            place: format!(
                "{}, {}",
                row["name"].as_str().context("Missing region name")?,
                c.alpha3()
            ),
            scope: format!("country={}&gadm_gid={id}", c.alpha2()),
            key: format!("gadm-{id}"),
        });
    }
    unique(found)
}
fn unique(mut found: Vec<Area>) -> Result<Option<Area>> {
    ensure!(
        found.len() <= 1,
        "Ambiguous place ({}). Add the region or country, or use an ISO country code.",
        found
            .iter()
            .take(4)
            .map(|a| a.place.as_str())
            .collect::<Vec<_>>()
            .join(" / ")
    );
    Ok(found.pop())
}
fn geocoded(parts: &[&str], response: &Value) -> Result<Area> {
    let mut nations = vec![];
    let mut found = vec![];
    for feature in response["features"]
        .as_array()
        .context("Missing Photon results")?
    {
        let p = &feature["properties"];
        let Some(name) = p["name"].as_str() else {
            continue;
        };
        if !name.split('/').any(|s| norm(s) == parts[0])
            || matches!(p["type"].as_str(), Some("house" | "street"))
        {
            continue;
        }
        let code = p["countrycode"].as_str().unwrap_or_default();
        if !parts[1..].iter().all(|s| {
            country(s).is_some_and(|c| c.alpha2() == code)
                || ["state", "county", "country"]
                    .iter()
                    .any(|k| same(&p[k], s))
        }) {
            continue;
        }
        if p["type"] == "country" {
            nations.push(national(Country::for_alpha2(code)?));
            continue;
        }
        let coords = &feature["geometry"]["coordinates"];
        let (Some(lon), Some(lat)) = (coords[0].as_f64(), coords[1].as_f64()) else {
            continue;
        };
        let dx = 0.225 / lat.to_radians().cos();
        let (mut west, mut south, mut east, mut north) =
            (lon - dx, lat - 0.225, lon + dx, lat + 0.225);
        if let Some(ext) = p["extent"].as_array()
            && let [Some(w), Some(n), Some(e), Some(s)] =
                [0, 1, 2, 3].map(|i| ext.get(i).and_then(Value::as_f64))
        {
            west = west.min(w);
            north = north.max(n);
            east = east.max(e);
            south = south.min(s);
        }
        ensure!(
            west >= -180.
                && east <= 180.
                && south >= -90.
                && north <= 90.
                && west < east
                && east - west < 180.,
            "Unsupported map boundary"
        );
        let scope =
            format!("decimalLatitude={south:.4},{north:.4}&decimalLongitude={west:.4},{east:.4}");
        let key = format!("box-{:X}", Sha256::digest(scope.as_bytes()));
        let place = format!(
            "{name}, {} {code} (bounding box, Photon / OpenStreetMap)",
            p["state"].as_str().unwrap_or_default()
        );
        found.push(Area { place, scope, key });
    }
    if !nations.is_empty() {
        found = nations;
    }
    unique(found)?.context("No exact place match. Try a local name and country code.")
}

fn download(agent: &ureq::Agent, area: &Area) -> Result<Value> {
    let url = format!(
        "{OCC}?taxonKey=212&{}&basisOfRecord=HUMAN_OBSERVATION&hasCoordinate=true&hasGeospatialIssue=false&occurrenceStatus=PRESENT&limit=0&facet=scientificName&facetLimit=1000",
        area.scope
    );
    let mut months = BTreeMap::new();
    for month in 1..=12 {
        let mut counts = BTreeMap::<String, u64>::new();
        for offset in (0..10000).step_by(1000) {
            let page = get(
                agent,
                &url,
                &[
                    ("month", &month.to_string()),
                    ("facetOffset", &offset.to_string()),
                ],
            )?;
            let facet = &page["facets"][0];
            ensure!(
                facet["field"] == "SCIENTIFIC_NAME",
                "Unexpected GBIF response for month {month}"
            );
            let items = facet["counts"].as_array().context("No species counts")?;
            for item in items {
                let mut words = item["name"].as_str().unwrap_or_default().split_whitespace();
                if let (Some(g), Some(s)) = (words.next(), words.next())
                    && g.starts_with(|c: char| c.is_ascii_uppercase())
                    && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
                {
                    *counts.entry(format!("{g} {s}")).or_default() +=
                        item["count"].as_u64().context("Missing GBIF count")?;
                }
            }
            if items.len() < 1000 {
                break;
            }
            ensure!(offset < 9000, "GBIF result too large");
        }
        if !counts.is_empty() {
            months.insert(month, counts);
        }
    }
    ensure!(!months.is_empty(), "No GBIF bird observations");
    let now: chrono::DateTime<chrono::Utc> = std::time::SystemTime::now().into();
    Ok(
        json!({"version":1,"place":area.place,"query":url,"source":"GBIF human observations","months":months,"revision":now.format("%Y-%m-%d").to_string()}),
    )
}
fn cached(roots: &[PathBuf], name: &str) -> Option<PathBuf> {
    roots.iter().map(|p| p.join(name)).find(|p| p.is_file())
}
pub fn run(term: &str, roots: &[PathBuf], online: bool, preview: bool) -> Result<()> {
    if preview {
        println!("{}", serde_json::to_string(&resolve(term, roots, online)?)?);
    } else {
        println!("{}", counts(term, roots, online)?.display());
    }
    Ok(())
}
fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent("Birdpipe/0.1 (local bird identification)")
        .timeout_global(Some(Duration::from_secs(35)))
        .build()
        .into()
}
fn resolve(term: &str, roots: &[PathBuf], online: bool) -> Result<Area> {
    let term = norm(term);
    let parts: Vec<_> = term.split(',').map(str::trim).collect();
    ensure!(
        term.chars().count() <= 120 && parts.iter().all(|s| !s.is_empty()),
        "Enter a place and optional region or country"
    );
    let root = roots.first().context("Specify --place-cache")?;
    let mapping = format!("resolved-{:X}.json", Sha256::digest(term.as_bytes()));
    let area: Area = if let Some(path) = cached(roots, &mapping) {
        serde_json::from_value(read(&path)?)?
    } else {
        let path =
            cached(roots, "gadm-level1.json").unwrap_or_else(|| root.join("gadm-level1.json"));
        let area = if parts.len() == 1
            && term.len() <= 3
            && let Some(c) = country(&term)
        {
            national(c)
        } else if !online && !path.exists() {
            ensure!(
                parts.len() == 1,
                "No cached region index. Enable online lookup once."
            );
            national(country(&term).context("No cached region index. Enable online lookup once.")?)
        } else if let Some(area) = administrative(&parts, &index(&agent(), &path)?)? {
            area
        } else {
            ensure!(
                online,
                "Unknown offline place. Enable online lookup or qualify the name."
            );
            geocoded(
                &parts,
                &get(&agent(), PHOTON, &[("q", &term), ("limit", "20")])?,
            )?
        };
        if online {
            save(&root.join(mapping), &json!(area))?
        }
        area
    };
    Ok(area)
}
pub fn counts(term: &str, roots: &[PathBuf], online: bool) -> Result<PathBuf> {
    let area = resolve(term, roots, online)?;
    let root = &roots[0];
    ensure!(
        area.key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
        "Invalid cache key"
    );
    let file = format!("{}.json", area.key);
    let path = if let Some(path) = cached(roots, &file) {
        path
    } else {
        ensure!(
            online,
            "No cached counts for {}. Enable online lookup once.",
            area.place
        );
        let path = root.join(file);
        save(&path, &download(&agent(), &area)?)?;
        path
    };
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_aliases_and_qualified_names() {
        let records = json!([
          {"name":"North Coast","id":"CAN.5_1","variantName":["Nordküste"],"higherRegions":[{"id":"CAN","name":"Canada"}]},
          {"name":"North Coast","id":"AUS.7_1","higherRegions":[{"id":"AUS","name":"Australia"}]}
        ]);
        let rows = records.as_array().unwrap();
        assert!(administrative(&["north coast"], rows).is_err());
        for qualifier in ["au", "aus", "australia"] {
            let area = administrative(&["north coast", qualifier], rows)
                .unwrap()
                .unwrap();
            assert_eq!(area.scope, "country=AU&gadm_gid=AUS.7_1");
        }
        assert!(
            administrative(&["north coast", "se"], rows)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            administrative(&["nordküste"], rows).unwrap().unwrap().key,
            "gadm-CAN.5_1"
        );
    }

    #[test]
    fn geocoder_respects_qualifiers_and_expands_to_feature_bounds() {
        let a = json!({"properties":{"name":"Lake A / Lac A","countrycode":"FR","extent":[1.,51.,3.,49.]},"geometry":{"coordinates":[2.,50.]}});
        let b = json!({"properties":{"name":"Lake A","countrycode":"GB"},"geometry":{"coordinates":[0.,51.]}});
        let v = json!({"features":[a,b]});
        assert!(geocoded(&["lake a"], &v).is_err());
        let area = geocoded(&["lake a", "fr"], &v).unwrap();
        assert_eq!(
            area.scope,
            "decimalLatitude=49.0000,51.0000&decimalLongitude=1.0000,3.0000"
        );
        assert!(geocoded(&["lake"], &v).is_err());
    }
    #[test]
    fn offline_uses_additional_cache_directories() {
        let root = std::env::temp_dir().join(format!("birdpipe-test-place-{}", std::process::id()));
        let roots = [root.join("primary"), root.join("secondary")];
        save(&roots[1].join("country-JP.json"), &json!({"version":1})).unwrap();
        run(" JP ", &roots, false, false).unwrap();
        assert!(run("uncached town", &roots, false, false).is_err());
        assert!(!roots[0].exists());
        fs::remove_file(roots[1].join("country-JP.json")).unwrap();
        fs::remove_dir(&roots[1]).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
