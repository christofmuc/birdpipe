use anyhow::{Context, Result, ensure};
use chrono::{Datelike, NaiveDateTime};
use exif::{Exif, In, Tag};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, BufReader},
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    photos: Vec<Entry>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub file: PathBuf,
    pub id: Option<String>,
    pub stream: Option<String>,
    #[serde(default)]
    pub metadata: Metadata,
}

#[derive(Default, Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Metadata {
    pub capture_time: Option<String>,
    pub subsecond: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub month: Option<u32>,
}

pub struct Photo {
    pub path: PathBuf,
    pub id: String,
    pub digest: String,
    pub meta: Metadata,
    pub time: Option<NaiveDateTime>,
    pub stream: String,
    pub overrides: Vec<&'static str>,
    pub occurrence: Occurrence,
}

#[derive(Serialize)]
pub struct Occurrence {
    pub status: &'static str,
    key: Option<String>,
    sha256: Option<String>,
    pub source: Option<String>,
    pub place: Option<String>,
    revision: Option<String>,
    pub checklists: Option<u32>,
    site: Option<[f64; 2]>,
    radius_km: Option<f64>,
    distance_km: Option<f64>,
    #[serde(skip)]
    pub names: HashMap<String, Prior>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coverage: Option<Coverage>,
}

fn ascii(data: &Exif, tag: Tag) -> Option<String> {
    let exif::Value::Ascii(parts) = &data.get_field(tag, In::PRIMARY)?.value else {
        return None;
    };
    let text = std::str::from_utf8(parts.first()?).ok()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn coordinate(data: &Exif, tag: Tag, reference: Tag) -> Option<f64> {
    let exif::Value::Rational(parts) = &data.get_field(tag, In::PRIMARY)?.value else {
        return None;
    };
    let [d, m, s] = parts.as_slice() else {
        return None;
    };
    let (d, m, s) = (d.to_f64(), m.to_f64(), s.to_f64());
    let sign = match (tag, ascii(data, reference)?.as_str()) {
        (Tag::GPSLatitude, "N") | (Tag::GPSLongitude, "E") => 1.,
        (Tag::GPSLatitude, "S") | (Tag::GPSLongitude, "W") => -1.,
        _ => return None,
    };
    let v = d + m / 60. + s / 3600.;
    let limit = if tag == Tag::GPSLatitude { 90. } else { 180. };
    (m < 60. && s < 60. && v <= limit).then_some(v * sign)
}

fn parse_time(value: &str, fraction: Option<&str>) -> Result<NaiveDateTime> {
    let date = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(value, "%Y:%m:%d %H:%M:%S"))?;
    let f = fraction.unwrap_or("0");
    ensure!(
        (1..=9).contains(&f.len()) && f.bytes().all(|b| b.is_ascii_digit()),
        "subsecond must contain 1 to 9 digits"
    );
    Ok(date + chrono::Duration::nanoseconds(format!("{f:0<9}").parse()?))
}

fn read_exif(path: &Path) -> Result<Metadata> {
    let mut file = BufReader::new(File::open(path)?);
    let Ok(data) = exif::Reader::new().read_from_container(&mut file) else {
        return Ok(Metadata::default());
    };
    Ok(from_exif(&data))
}

pub fn from_exif(data: &Exif) -> Metadata {
    let mut meta = Metadata::default();
    for (date, sub) in [
        (Tag::DateTimeOriginal, Tag::SubSecTimeOriginal),
        (Tag::DateTimeDigitized, Tag::SubSecTimeDigitized),
        (Tag::DateTime, Tag::SubSecTime),
    ] {
        if let Some(value) = ascii(data, date)
            && parse_time(&value, None).is_ok()
        {
            meta.subsecond = ascii(data, sub).filter(|s| parse_time(&value, Some(s)).is_ok());
            meta.capture_time = Some(value);
            break;
        }
    }
    if let (Some(lat), Some(lon)) = (
        coordinate(data, Tag::GPSLatitude, Tag::GPSLatitudeRef),
        coordinate(data, Tag::GPSLongitude, Tag::GPSLongitudeRef),
    ) {
        meta.latitude = Some(lat);
        meta.longitude = Some(lon);
    }
    meta
}

impl Metadata {
    pub fn apply(&mut self, other: Self) -> Result<(Option<NaiveDateTime>, Vec<&'static str>)> {
        let mut fields = Vec::new();
        if other.capture_time.is_some() {
            fields.push("capture_time");
            self.capture_time = other.capture_time;
            self.subsecond = None;
        }
        if other.subsecond.is_some() {
            fields.push("subsecond");
            self.subsecond = other.subsecond;
        }
        ensure!(
            self.capture_time.is_some() || self.subsecond.is_none(),
            "subsecond needs capture_time"
        );
        let time = self
            .capture_time
            .as_ref()
            .map(|t| parse_time(t, self.subsecond.as_deref()))
            .transpose()?;
        self.capture_time = time.map(|t| t.format("%Y-%m-%dT%H:%M:%S").to_string());
        ensure!(
            other.latitude.is_some() == other.longitude.is_some(),
            "Specify both latitude and longitude"
        );
        if let (Some(lat), Some(lon)) = (other.latitude, other.longitude) {
            ensure!(
                lat.abs() <= 90. && lon.abs() <= 180.,
                "Invalid GPS coordinates"
            );
            fields.extend(["latitude", "longitude"]);
            self.latitude = Some(lat);
            self.longitude = Some(lon);
        }
        if let Some(month) = other.month {
            ensure!((1..=12).contains(&month), "Invalid month");
            fields.push("month");
        }
        self.month = other.month.or_else(|| time.map(|t| t.month()));
        Ok((time, fields))
    }
}

#[derive(Clone, Copy, Serialize)]
pub struct Prior {
    pub factor: f32,
    pub reports: Option<u32>,
    pub frequency: Option<f32>,
}

#[derive(Deserialize)]
struct NamedArea {
    version: u32,
    place: String,
    source: String,
    revision: String,
    months: HashMap<u32, HashMap<String, u32>>,
}

// GBIF records have no checklist denominator. Compare shares of all bird
// reports, pooling years within each calendar month. Avoid negative evidence
// when any month is missing or poorly sampled.
#[derive(Serialize)]
pub struct Coverage {
    pub month_total: u64,
    pub annual_total: u64,
    pub missing_factor: f32,
    #[serde(skip)]
    pub(crate) annual: HashMap<String, u64>,
}

impl Coverage {
    fn new(area: &NamedArea, month: u32) -> Option<Self> {
        if area.months.len() != 12 {
            return None;
        }
        let mut annual = HashMap::new();
        let mut month_total = 0;
        let mut annual_total = 0;
        for (&m, counts) in &area.months {
            let total = counts.values().map(|&n| u64::from(n)).sum::<u64>();
            if total < 10_000 || counts.len() < 100 {
                return None;
            }
            if m == month {
                month_total = total
            }
            annual_total += total;
            for (name, &n) in counts {
                *annual.entry(name.clone()).or_default() += u64::from(n);
            }
        }
        Some(Self {
            month_total,
            annual_total,
            annual,
            missing_factor: 0.125,
        })
    }
    fn factor(&self, n: u32) -> f32 {
        let ppm = 1_000_000. * n as f32 / self.month_total as f32;
        self.missing_factor + (6. - self.missing_factor) * ppm / (ppm + 200.)
    }

    pub fn surprise(&self, name: &str, count: u32) -> Option<(&'static str, u64)> {
        let &annual = self.annual.get(name)?;
        let other = annual.saturating_sub(count as u64);
        if annual as f64 * 1_000_000. <= 2. * self.annual_total as f64 {
            Some(("geographic", annual))
        } else if other >= 20
            && 10. * count as f64 / (self.month_total as f64)
                <= other as f64 / ((self.annual_total - self.month_total) as f64)
        {
            Some(("seasonal", annual))
        } else {
            None
        }
    }
}

impl Occurrence {
    pub fn missing_factor(&self) -> f32 {
        self.coverage.as_ref().map_or(1., |c| c.missing_factor)
    }
    fn load(dir: Option<&Path>, m: &Metadata) -> Self {
        let mut result = Self {
            status: "disabled",
            key: None,
            sha256: None,
            names: HashMap::new(),
            coverage: None,
            source: None,
            place: None,
            revision: None,
            checklists: None,
            site: None,
            radius_km: None,
            distance_km: None,
        };
        let Some(dir) = dir else { return result };
        let path = if dir.is_file() {
            dir.to_path_buf()
        } else {
            let (Some(lat), Some(lon), Some(month)) = (m.latitude, m.longitude, m.month) else {
                result.status = "missing_metadata";
                return result;
            };
            let bin = |x: f64| (x * 2.).round_ties_even() / 2.;
            dir.join(format!("{:.1}_{:.1}_{month}.json", bin(lat), bin(lon)))
        };
        result.key = path.file_name().map(|s| s.to_string_lossy().into_owned());
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) => {
                result.status = if e.kind() == io::ErrorKind::NotFound {
                    "cache_miss"
                } else {
                    "cache_error"
                };
                return result;
            }
        };
        result.sha256 = Some(format!("{:x}", Sha256::digest(&bytes)));
        if dir.is_file()
            && let Ok(area) = serde_json::from_slice::<NamedArea>(&bytes)
        {
            if area.version != 1
                || area.place.trim().is_empty()
                || area.source.trim().is_empty()
                || area.revision.trim().is_empty()
                || area.months.is_empty()
                || !area.months.iter().all(|(m, counts)| {
                    (1..=12).contains(m)
                        && !counts.is_empty()
                        && counts
                            .iter()
                            .all(|(name, n)| !name.trim().is_empty() && *n > 0)
                })
            {
                result.status = "invalid_cache";
                return result;
            }
            result.place = Some(area.place.clone());
            result.source = Some(area.source.clone());
            result.revision = Some(area.revision.clone());
            let Some(month) = m.month else {
                result.status = "missing_metadata";
                return result;
            };
            let Some(counts) = area.months.get(&month) else {
                result.status = "missing_month";
                return result;
            };
            result.coverage = Coverage::new(&area, month);
            for (name, &records) in counts {
                // Sparse caches retain the original boost-only rule.
                let n = records as f32;
                result.names.insert(
                    name.clone(),
                    Prior {
                        factor: result
                            .coverage
                            .as_ref()
                            .map_or_else(|| 1. + 3. * n / (n + 20.), |c| c.factor(records)),
                        reports: Some(records),
                        frequency: None,
                    },
                );
            }
            result.status = "available";
            return result;
        }
        let (Some(lat), Some(lon), Some(month)) = (m.latitude, m.longitude, m.month) else {
            result.status = "missing_metadata";
            return result;
        };
        if dir.is_dir()
            && let Ok(names) = serde_json::from_slice::<HashSet<String>>(&bytes)
            && !names.is_empty()
            && names.iter().all(|s| !s.trim().is_empty())
        {
            result.source = Some("Monthly presence list".into());
            result.names = names
                .into_iter()
                .map(|s| {
                    (
                        s,
                        Prior {
                            factor: 2.,
                            reports: None,
                            frequency: None,
                        },
                    )
                })
                .collect();
            result.status = "available";
        } else if let Ok(site) = serde_json::from_slice::<birdpipe::Site>(&bytes)
            && site.valid()
        {
            let distance = site.distance(lat, lon);
            result.site = Some([site.latitude, site.longitude]);
            result.distance_km = Some(distance);
            result.radius_km = Some(site.radius_km);
            result.source = Some(site.source);
            result.revision = Some(site.revision);
            if distance > site.radius_km {
                result.status = "outside_site";
            } else if let Some(stats) = site.months.get(&month) {
                result.checklists = Some(stats.checklists);
                result.status = "available";
                for (name, &k) in &stats.counts {
                    let n = stats.checklists as f32;
                    // Bound the boost and reduce influence when sampling is sparse.
                    result.names.insert(
                        name.clone(),
                        Prior {
                            factor: 1. + 3. * k as f32 / (n + 20.),
                            reports: Some(k),
                            frequency: Some(k as f32 / n),
                        },
                    );
                }
            } else {
                result.status = "missing_month";
            }
        } else {
            result.status = "invalid_cache";
        }
        result
    }
}

pub fn entries(manifest: Option<&Path>, paths: &[PathBuf]) -> Result<Vec<Entry>> {
    let entries = if let Some(path) = manifest {
        let mut input: Manifest =
            serde_json::from_slice(&fs::read(path)?).context("Reading photo manifest")?;
        ensure!(
            input.version == 1 && !input.photos.is_empty(),
            "Expected manifest version 1 and at least one photo"
        );
        for entry in &mut input.photos {
            entry.file = path.parent().unwrap_or(Path::new(".")).join(&entry.file);
        }
        input.photos
    } else {
        paths
            .iter()
            .map(|p| Entry {
                file: p.clone(),
                ..Entry::default()
            })
            .collect()
    };
    Ok(entries)
}

pub fn load(
    manifest: Option<&Path>,
    paths: &[PathBuf],
    cache: Option<&Path>,
) -> Result<Vec<Photo>> {
    let entries = entries(manifest, paths)?;
    let mut ids = HashSet::new();
    let mut photos = Vec::new();
    for entry in entries {
        let path = entry.file;
        ensure!(
            entry.stream.as_ref().is_none_or(|s| !s.trim().is_empty()),
            "Empty stream"
        );
        let mut meta = read_exif(&path).with_context(|| path.display().to_string())?;
        let (time, overrides) = meta
            .apply(entry.metadata)
            .with_context(|| path.display().to_string())?;
        let mut hash = Sha256::new();
        io::copy(&mut File::open(&path)?, &mut hash)?;
        let digest = format!("{:x}", hash.finalize());
        let id = entry.id.unwrap_or_else(|| format!("sha256:{digest}"));
        ensure!(
            !id.trim().is_empty() && ids.insert(id.clone()),
            "Empty or duplicate ID {id}. Supply distinct manifest IDs for identical exports."
        );
        let stream = entry.stream.unwrap_or_else(|| {
            path.parent()
                .unwrap_or(Path::new("."))
                .to_string_lossy()
                .into_owned()
        });
        let occurrence = Occurrence::load(cache, &meta);
        photos.push(Photo {
            path,
            id,
            digest,
            meta,
            time,
            stream,
            overrides,
            occurrence,
        });
    }
    Ok(photos)
}

#[test]
fn metadata_overrides_and_fraction() {
    let mut m = Metadata {
        capture_time: Some("2012:02:26 18:06:19".into()),
        subsecond: Some("59".into()),
        ..Metadata::default()
    };
    let (time, _) = m.apply(Metadata::default()).unwrap();
    assert_eq!(time.unwrap().and_utc().timestamp_subsec_millis(), 590);
    assert_eq!(m.month, Some(2));
    m.apply(Metadata {
        capture_time: Some("2020-05-01T10:00:00".into()),
        ..Metadata::default()
    })
    .unwrap();
    assert_eq!(m.subsecond, None);
    assert_eq!(m.month, Some(5));
    assert!(
        m.apply(Metadata {
            latitude: Some(1.),
            ..Metadata::default()
        })
        .is_err()
    );
    assert!(parse_time("2026-02-29T00:00:00", None).is_err());
}

#[test]
fn monthly_site_requires_gps_and_matching_month() -> Result<()> {
    let path = std::env::temp_dir().join(format!("birdpipe-site-{}.json", std::process::id()));
    use std::io::Write;
    File::create_new(&path)?.write_all(br#"{"version":1,"source":"example","revision":"2025","latitude":48,"longitude":11,"radius_km":25,"months":{"2":{"checklists":40,"counts":{"Fulica atra":10}}}}"#)?;
    let mut m = Metadata {
        month: Some(2),
        ..Metadata::default()
    };
    assert_eq!(Occurrence::load(Some(&path), &m).status, "missing_metadata");
    m.latitude = Some(48.);
    m.longitude = Some(11.);
    let site = Occurrence::load(Some(&path), &m);
    assert_eq!(site.names["Fulica atra"].frequency, Some(0.25));
    assert_eq!(site.names["Fulica atra"].factor, 1.5);
    m.month = Some(1);
    assert_eq!(Occurrence::load(Some(&path), &m).status, "missing_month");
    m.latitude = Some(49.);
    assert_eq!(Occurrence::load(Some(&path), &m).status, "outside_site");
    fs::remove_file(path)?;
    Ok(())
}

#[test]
fn reads_signed_gps_from_exif_rationals() -> Result<()> {
    // Little-endian TIFF. GPS IFD at 26, with two rational triplets at 80 and 104.
    let mut tiff = b"II\x2a\0\x08\0\0\0\x01\0".to_vec();
    let entry = |buf: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32| {
        buf.extend(tag.to_le_bytes());
        buf.extend(kind.to_le_bytes());
        buf.extend(count.to_le_bytes());
        buf.extend(value.to_le_bytes());
    };
    entry(&mut tiff, 0x8825, 4, 1, 26);
    tiff.extend([0, 0, 0, 0, 4, 0]);
    entry(&mut tiff, 1, 2, 2, u32::from(b'S'));
    entry(&mut tiff, 2, 5, 3, 80);
    entry(&mut tiff, 3, 2, 2, u32::from(b'W'));
    entry(&mut tiff, 4, 5, 3, 104);
    tiff.extend([0; 4]);
    for v in [54u32, 1, 54, 1, 0, 1, 68, 1, 6, 1, 0, 1] {
        tiff.extend(v.to_le_bytes());
    }
    let data = exif::Reader::new().read_raw(tiff)?;
    assert_eq!(
        coordinate(&data, Tag::GPSLatitude, Tag::GPSLatitudeRef),
        Some(-54.9)
    );
    assert_eq!(
        coordinate(&data, Tag::GPSLongitude, Tag::GPSLongitudeRef),
        Some(-68.1)
    );
    Ok(())
}

#[test]
fn mixed_frames_time_gaps_and_streams_break_consensus() {
    use crate::burst::{self, Features};
    use serde_json::json;
    let mut photos: Vec<_> = (0..4)
        .map(|i| {
            let meta = Metadata::default();
            Photo {
                path: PathBuf::new(),
                id: i.to_string(),
                digest: i.to_string(),
                time: Some(parse_time("2024-01-01T10:00:00", Some(&i.to_string())).unwrap()),
                stream: "A".into(),
                overrides: vec![],
                occurrence: Occurrence::load(None, &meta),
                meta,
            }
        })
        .collect();
    let features: Vec<_> = (0..4)
        .map(|_| Features {
            scene: vec![1.],
            subject: Some(vec![1.]),
        })
        .collect();
    let frame = |id: &str| {
        json!({"width":100,"height":100,"review_reasons":[],"burst":null,
        "suggestion":{"id":id},"suggestions":[{"id":id,"score":0.97}],
        "regions":[{"flags":[],"box":[25,25,75,75],"original":[{"id":id}],"suggestion":{"id":id}}]})
    };
    let frames = vec![frame("a"), frame("b"), frame("a"), frame("a")];
    let mut rows = frames.clone();
    burst::annotate(&photos, &features, &mut rows);
    assert_eq!(rows[1]["burst"]["id"], "a");
    assert_eq!(rows[1]["review_reasons"][0], "burst_disagreement");
    assert_eq!(rows[1]["suggestions"][0]["id"], "b");
    for region in [true, false] {
        let mut rejected = frames.clone();
        let target = if region {
            &mut rejected[1]["regions"][0]
        } else {
            &mut rejected[1]
        };
        target["non_bird"] = json!({"rejected":true});
        target["suggestion"] = serde_json::Value::Null;
        burst::annotate(&photos, &features, &mut rejected);
        assert!(rejected.iter().all(|r| r["burst"].is_null()));
    }
    let mut mixed = frames.clone();
    mixed[1]["regions"] = json!([{}, {}]);
    burst::annotate(&photos, &features, &mut mixed);
    assert!(mixed.iter().all(|r| r["burst"].is_null()));
    photos[1].stream = "B".into();
    let mut streams = frames.clone();
    burst::annotate(&photos, &features, &mut streams);
    assert!(streams.iter().all(|r| r["burst"].is_null()));
    photos[1].stream = "A".into();
    for photo in &mut photos[2..] {
        photo.time = photo.time.map(|t| t + chrono::Duration::seconds(4));
    }
    let mut separated = frames;
    burst::annotate(&photos, &features, &mut separated);
    assert!(separated.iter().all(|r| r["burst"].is_null()));
}

#[test]
fn named_area_respects_month_without_faking_gps() -> Result<()> {
    use std::io::Write;
    let path = std::env::temp_dir().join(format!("birdpipe-place-{}.json", std::process::id()));
    File::create_new(&path)?.write_all(br#"{"version":1,"place":"Austria","source":"test","revision":"1","months":{"5":{"Glareola pratincola":20}}}"#)?;
    let mut m = Metadata::default();
    assert_eq!(Occurrence::load(Some(&path), &m).status, "missing_metadata");
    m.month = Some(3);
    assert_eq!(Occurrence::load(Some(&path), &m).status, "missing_month");
    m.month = Some(5);
    let occ = Occurrence::load(Some(&path), &m);
    assert_eq!(occ.place.as_deref(), Some("Austria"));
    let prior = occ.names["Glareola pratincola"];
    assert_eq!(prior.factor, 2.5);
    assert_eq!(prior.frequency, None);
    assert_eq!(prior.reports, Some(20));
    assert!(m.latitude.is_none());
    fs::remove_file(path)?;
    Ok(())
}

#[test]
fn monthly_prior_preserves_rarities_and_separates_surprises() {
    let mut area = NamedArea {
        version: 1,
        place: "test".into(),
        source: "test".into(),
        revision: "1".into(),
        months: (1..=12)
            .map(|m| {
                (
                    m,
                    (0..100).map(|i| (format!("species {i}"), 1000)).collect(),
                )
            })
            .collect(),
    };
    area.months
        .get_mut(&1)
        .unwrap()
        .insert("winter".into(), 500);
    area.months.get_mut(&1).unwrap().insert("rare".into(), 1);
    let c = Coverage::new(&area, 5).unwrap();
    assert_eq!(c.surprise("winter", 0), Some(("seasonal", 500)));
    assert_eq!(c.surprise("visitor", 0), None);
    assert_eq!(c.surprise("rare", 0), Some(("geographic", 1)));
    assert_eq!(c.surprise("species 1", 1000), None);
    assert!(c.factor(0) > 0. && c.factor(0) < c.factor(1) && c.factor(1) < 1.);
    assert!(c.factor(100) > 1. && c.factor(u32::MAX) <= 6.);
    area.months.remove(&2);
    assert!(Coverage::new(&area, 5).is_none());
}
