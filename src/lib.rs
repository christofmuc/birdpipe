//! Interchange format shared by Birdpipe and the offline checklist importer.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Serialize, Deserialize)]
pub struct Site {
    pub version: u32,
    pub source: String,
    pub revision: String,
    pub latitude: f64,
    pub longitude: f64,
    pub radius_km: f64,
    pub months: BTreeMap<u32, Month>,
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Month {
    pub checklists: u32,
    pub counts: BTreeMap<String, u32>,
}

impl Site {
    pub fn valid(&self) -> bool {
        self.version == 1
            && !self.source.trim().is_empty()
            && !self.revision.trim().is_empty()
            && self.latitude.abs() <= 90.
            && self.longitude.abs() <= 180.
            && self.radius_km.is_finite()
            && self.radius_km > 0.
            && self.months.iter().all(|(m, stats)| {
                (1..=12).contains(m)
                    && stats.checklists > 0
                    && stats
                        .counts
                        .iter()
                        .all(|(name, &n)| !name.trim().is_empty() && n <= stats.checklists)
            })
    }
    pub fn distance(&self, lat: f64, lon: f64) -> f64 {
        distance_km(self.latitude, self.longitude, lat, lon)
    }
}

pub fn distance_km(start_lat: f64, start_lon: f64, lat: f64, lon: f64) -> f64 {
    let dlat = (lat - start_lat).to_radians() / 2.;
    let dlon = (lon - start_lon).to_radians() / 2.;
    let h = dlat.sin().powi(2)
        + lat.to_radians().cos() * start_lat.to_radians().cos() * dlon.sin().powi(2);
    12742. * h.sqrt().min(1.).asin()
}

#[test]
fn radius_wraps_at_dateline() {
    let site = Site {
        version: 1,
        source: "test".into(),
        revision: "1".into(),
        latitude: 0.,
        longitude: 179.99,
        radius_km: 10.,
        months: BTreeMap::new(),
    };
    assert!(site.distance(0., -179.99) < 3.);
    assert!(site.distance(1., 179.99) > 100.);
}
