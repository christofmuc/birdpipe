//! Declarative policies for offline evaluation. Only the versioned Rust stages run.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub version: u32,
    #[serde(default)]
    pub fusion: Fusion,
    #[serde(default)]
    pub decision: Decision,
}

// A zero weight switches an optional source off.
#[derive(Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Fusion {
    pub crop: f64,
    pub mask: f64,
    pub shadow: f64,
    pub geography: f64,
    pub temperature: f64,
    pub non_bird: bool,
    pub center: f64,
}
impl Default for Fusion {
    fn default() -> Self {
        Self {
            crop: 1.,
            mask: 0.4,
            shadow: 0.2,
            geography: 1.,
            temperature: 1.,
            non_bird: true,
            center: 0.35,
        }
    }
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Decision {
    pub min_presence: f64,
    pub min_species: f64,
    pub min_margin: f64,
    pub genus: bool,
    pub min_genus: f64,
    pub clear_joint: f64,
}
impl Default for Decision {
    fn default() -> Self {
        Self {
            min_presence: 0.3,
            min_species: 0.55,
            min_margin: 0.15,
            genus: true,
            min_genus: 0.8,
            clear_joint: 0.8,
        }
    }
}
impl Profile {
    pub fn load(path: &Path) -> Result<Option<Self>> {
        if path == Path::new("legacy-v1") {
            return Ok(None);
        }
        let profile = if path == Path::new("regions-v1") {
            Self::parse("version = 1")?
        } else {
            Self::parse(&std::fs::read_to_string(path).context("Reading verdict profile")?)?
        };
        Ok(Some(profile))
    }
    fn parse(text: &str) -> Result<Self> {
        let p: Self = toml::from_str(text).context("Invalid verdict profile")?;
        ensure!(p.version == 1, "Unsupported verdict profile version");
        let f = &p.fusion;
        let d = &p.decision;
        for (name, value, min, max) in [
            ("crop", f.crop, 0., 4.),
            ("mask", f.mask, 0., 4.),
            ("shadow", f.shadow, 0., 4.),
            ("geography", f.geography, 0., 3.),
            ("temperature", f.temperature, 0.25, 4.),
            ("center", f.center, 0., 1.),
            ("min_presence", d.min_presence, 0., 1.),
            ("min_species", d.min_species, 0., 1.),
            ("min_margin", d.min_margin, 0., 1.),
            ("min_genus", d.min_genus, 0., 1.),
            ("clear_joint", d.clear_joint, 0., 1.),
        ] {
            ensure!(
                (min..=max).contains(&value),
                "{name} must be in [{min}, {max}]"
            );
        }
        ensure!(
            f.crop + f.mask + f.shadow > 0.,
            "Enable at least one visual view"
        );
        ensure!(
            d.clear_joint >= d.min_species.max(d.min_presence),
            "clear_joint must be at least min_species and min_presence"
        );
        Ok(p)
    }
}

#[test]
fn validate_before_replay() {
    for s in [
        "",
        "version=2",
        "version=1\nunknown=true",
        "version=1\n[fusion]\nmask=nan",
        "version=1\n[fusion]\nframe=1",
        "version=1\n[fusion]\ncrop=0\nmask=0\nshadow=0",
        "version=1\n[decision]\nclear_joint=0.4",
    ] {
        assert!(Profile::parse(s).is_err(), "{s}");
    }
    assert_eq!(
        serde_json::to_value(Profile::parse(include_str!("../profiles/regions.toml")).unwrap())
            .unwrap(),
        serde_json::to_value(Profile::parse("version=1").unwrap()).unwrap()
    );
}
