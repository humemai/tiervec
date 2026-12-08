//! `TieredIndex.Config` of the Java build, its text form (`Config.toMap`, `Config.fromMap`, `Config.fromStoredMap`) and the rule of
//! `TieredIndex.reconfigure`. The names are the Java ones in snake case; the keys of the text form are the Java ones unchanged, so that a
//! configuration that one build wrote is read by the other.
//!
//! In this phase the tier keeps everything in memory, so only the settings of the tail and the search-time knobs act:
//! `tail_quant` (`Quant::None` only), `split_beam`, `compact_ef_search`, `graph.ef_search` (the beam of a search that names none). The
//! rest is held, validated and written out, for the phases that seal, merge and checkpoint.

use std::collections::BTreeMap;

use crate::error::Error;

/// The code kind of a flat tail (`Quant`). A tail takes `None` or `Sq8`; `Binary` exists for the flat index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quant {
    /// no codes: every search is an exact fp32 scan
    None,
    /// symmetric int8 codes, scanned and then reranked in fp32 (not in the write path yet)
    Sq8,
    /// one sign bit per dimension (flat index only)
    Binary,
}

/// How a merge that takes the largest segment builds its result (`TieredIndex.MergeMode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeMode {
    Rebuild,
    Insert,
}

/// Where a segment keeps its fp32 vectors (`TieredIndex.VectorStorage`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VectorStorage {
    Heap,
    Mapped,
    Auto,
}

/// The parameters of a segment graph (`GraphIndex.Params`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphParams {
    pub m: u32,
    pub ef_construction: u32,
    /// the beam of a search that names none
    pub ef_search: u32,
    pub alpha: f32,
    pub sq8: bool,
    pub seed: i64,
    pub outside_draws: u32,
}

impl GraphParams {
    /// the most rows that `outside_draws` may draw
    pub const MAX_OUTSIDE_DRAWS: u32 = 64;

    pub fn defaults() -> GraphParams {
        GraphParams {
            m: 16,
            ef_construction: 200,
            ef_search: 200,
            alpha: 1.0,
            sq8: false,
            seed: 42,
            outside_draws: 0,
        }
    }
}

/// The settings of a tier (`TieredIndex.Config`, 17 components).
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// seal when the active tail has this many vectors
    pub tail_limit: u32,
    /// also seal when the oldest tail vector is older than this; 0 and below: never by age
    pub tail_age_ms: i64,
    /// below this many live vectors never build a graph
    pub small_limit: u32,
    /// merge when exceeded
    pub max_segments: u32,
    pub merge_fan: u32,
    /// compact a segment when this share of it is hidden
    pub dead_fraction: f64,
    /// merge builder insert rate cap; 0 and below: unlimited
    pub merge_rate_per_sec: i32,
    pub hard_tail_factor: u32,
    pub tail_quant: Quant,
    pub graph: GraphParams,
    pub build_threads: u32,
    /// the beam of a segment is `max(k, ceil(ef * rows / rows of all searched segments))`; off: the full beam in every segment
    pub split_beam: bool,
    /// 0: off
    pub merge_trigger_ratio: f64,
    pub merge_mode: MergeMode,
    pub vector_storage: VectorStorage,
    /// 0: automatic
    pub max_segment_rows: u32,
    /// the beam of a segment that walks on SQ8 codes when a search names none
    pub compact_ef_search: u32,
}

/// the beam of a segment that walks on SQ8 codes when a search names none
pub const DEFAULT_COMPACT_EF_SEARCH: u32 = 60;

const EF_SEARCH: &str = "graph.efSearch";
const SPLIT_BEAM: &str = "splitBeam";
const COMPACT_EF: &str = "compactEfSearch";

impl Default for Config {
    fn default() -> Config {
        Config::defaults()
    }
}

impl Config {
    /// The settings that a tier takes when a host names none (`Config.defaults()`).
    pub fn defaults() -> Config {
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
        Config {
            tail_limit: 2000,
            tail_age_ms: 60_000,
            small_limit: 1000,
            max_segments: 2,
            merge_fan: 2,
            dead_fraction: 0.3,
            merge_rate_per_sec: 50_000,
            hard_tail_factor: 4,
            tail_quant: Quant::None,
            graph: GraphParams::defaults(),
            build_threads: cpus.saturating_sub(1).clamp(1, 4) as u32,
            split_beam: true,
            merge_trigger_ratio: 0.10,
            merge_mode: MergeMode::Rebuild,
            vector_storage: VectorStorage::Auto,
            max_segment_rows: 0,
            compact_ef_search: DEFAULT_COMPACT_EF_SEARCH,
        }
    }

    /// The rules of the compact constructor of the Java record: a setting out of range is refused.
    pub fn validate(&self) -> Result<(), Error> {
        let ok = self.tail_limit >= 1
            && self.max_segments >= 1
            && self.merge_fan >= 2
            && self.hard_tail_factor >= 2
            && self.build_threads >= 1
            && self.merge_trigger_ratio >= 0.0
            && self.merge_trigger_ratio.is_finite()
            && self.graph.outside_draws <= GraphParams::MAX_OUTSIDE_DRAWS;
        if !ok {
            return Err(Error::Argument("bad config".into()));
        }
        if self.tail_quant == Quant::Binary {
            return Err(Error::Argument("tail quant must be NONE or SQ8".into()));
        }
        Ok(())
    }

    /// The text form (`Config.toMap`): the Java keys and values. `from_map` of the result equals this configuration.
    pub fn to_map(&self) -> BTreeMap<String, String> {
        let g = &self.graph;
        let mut m = BTreeMap::new();
        let mut put = |k: &str, v: String| {
            m.insert(k.to_string(), v);
        };
        put("tailLimit", self.tail_limit.to_string());
        put("tailAgeMs", self.tail_age_ms.to_string());
        put("smallLimit", self.small_limit.to_string());
        put("maxSegments", self.max_segments.to_string());
        put("mergeFan", self.merge_fan.to_string());
        put("deadFraction", format!("{:?}", self.dead_fraction));
        put("mergeRatePerSec", self.merge_rate_per_sec.to_string());
        put("hardTailFactor", self.hard_tail_factor.to_string());
        put(
            "tailQuant",
            match self.tail_quant {
                Quant::None => "NONE",
                Quant::Sq8 => "SQ8",
                Quant::Binary => "BINARY",
            }
            .into(),
        );
        put("graph.M", g.m.to_string());
        put("graph.efConstruction", g.ef_construction.to_string());
        put(EF_SEARCH, g.ef_search.to_string());
        put("graph.alpha", format!("{:?}", g.alpha));
        put("graph.sq8", g.sq8.to_string());
        put("graph.seed", g.seed.to_string());
        put("graph.outsideDraws", g.outside_draws.to_string());
        put("buildThreads", self.build_threads.to_string());
        put(SPLIT_BEAM, self.split_beam.to_string());
        put(
            "mergeTriggerRatio",
            format!("{:?}", self.merge_trigger_ratio),
        );
        put(
            "mergeMode",
            match self.merge_mode {
                MergeMode::Rebuild => "REBUILD",
                MergeMode::Insert => "INSERT",
            }
            .into(),
        );
        put(
            "vectorStorage",
            match self.vector_storage {
                VectorStorage::Heap => "HEAP",
                VectorStorage::Mapped => "MAPPED",
                VectorStorage::Auto => "AUTO",
            }
            .into(),
        );
        put("maxSegmentRows", self.max_segment_rows.to_string());
        put(COMPACT_EF, self.compact_ef_search.to_string());
        m
    }

    /// The configuration that the map describes: the defaults, with the keys of the map on top (`Config.fromMap`). A value that cannot be
    /// read or is out of range is refused, and so is an unknown key.
    pub fn from_map<K: AsRef<str>, V: AsRef<str>>(
        map: impl IntoIterator<Item = (K, V)>,
    ) -> Result<Config, Error> {
        read(map, None)
    }

    /// `from_map` for the moment a stored definition is loaded (`Config.fromStoredMap`): an unknown key, which a newer version of the
    /// library may have written, is reported to `warning` and ignored.
    pub fn from_stored_map<K: AsRef<str>, V: AsRef<str>>(
        map: impl IntoIterator<Item = (K, V)>,
        mut warning: impl FnMut(&str),
    ) -> Result<Config, Error> {
        read(map, Some(&mut warning))
    }

    /// This configuration with a new value for a search-time knob (`graph.efSearch`, `compactEfSearch`, `splitBeam`); every other key is
    /// refused (`ConfigMap.reconfigured`).
    pub(crate) fn reconfigured(&self, key: &str, value: &str) -> Result<Config, Error> {
        let one = BTreeMap::from([(key.to_string(), value.to_string())]);
        let mut next = self.clone();
        match key {
            SPLIT_BEAM => next.split_beam = flag(&one, key)?,
            COMPACT_EF => next.compact_ef_search = whole(&one, key, 0, i32::MAX as i64)? as u32,
            EF_SEARCH => next.graph.ef_search = whole(&one, key, 0, i32::MAX as i64)? as u32,
            _ => {
                return Err(Error::Argument(format!(
                    "configuration key '{key}' cannot change in an open index"
                )));
            }
        }
        Ok(next)
    }

    /// `TieredIndex.reconfigure`: all the changes are accepted or none. A key whose value does not change is accepted.
    pub(crate) fn with_changes<K: AsRef<str>, V: AsRef<str>>(
        &self,
        changes: impl IntoIterator<Item = (K, V)>,
    ) -> Result<Config, Error> {
        let now = self.to_map();
        let sorted: BTreeMap<String, String> = changes
            .into_iter()
            .map(|(k, v)| (k.as_ref().to_string(), v.as_ref().to_string()))
            .collect();
        let mut next = self.clone();
        for (k, v) in &sorted {
            let Some(current) = now.get(k) else {
                return Err(Error::Argument(format!("unknown configuration key '{k}'")));
            };
            if current != v {
                next = next.reconfigured(k, v)?;
            }
        }
        Ok(next)
    }
}

fn read<K: AsRef<str>, V: AsRef<str>>(
    map: impl IntoIterator<Item = (K, V)>,
    mut ignored: Option<&mut dyn FnMut(&str)>,
) -> Result<Config, Error> {
    let mut m = Config::defaults().to_map();
    // sorted: the first refusal and the warnings do not depend on the order of the map
    let given: BTreeMap<String, String> = map
        .into_iter()
        .map(|(k, v)| (k.as_ref().to_string(), v.as_ref().to_string()))
        .collect();
    for (k, v) in given {
        if !m.contains_key(&k) {
            match ignored.as_mut() {
                None => {
                    return Err(Error::Argument(format!("unknown configuration key '{k}'")));
                }
                Some(warn) => {
                    warn(&format!("unknown configuration key '{k}' ignored"));
                    continue;
                }
            }
        }
        m.insert(k, v);
    }
    let graph = GraphParams {
        m: whole(&m, "graph.M", 2, (i32::MAX / 2) as i64)? as u32,
        ef_construction: whole(&m, "graph.efConstruction", 1, i32::MAX as i64)? as u32,
        ef_search: whole(&m, EF_SEARCH, 0, i32::MAX as i64)? as u32,
        alpha: alpha(&m)?,
        sq8: flag(&m, "graph.sq8")?,
        seed: whole(&m, "graph.seed", i64::MIN, i64::MAX)?,
        outside_draws: whole(
            &m,
            "graph.outsideDraws",
            0,
            GraphParams::MAX_OUTSIDE_DRAWS as i64,
        )? as u32,
    };
    let tail_quant = match m["tailQuant"].as_str() {
        "NONE" => Quant::None,
        "SQ8" => Quant::Sq8,
        "BINARY" => return Err(bad(&m, "tailQuant", "NONE or SQ8")),
        _ => return Err(bad(&m, "tailQuant", "one of [NONE, SQ8, BINARY]")),
    };
    let int = i32::MAX as i64;
    let config = Config {
        tail_limit: whole(&m, "tailLimit", 1, int)? as u32,
        // tailAgeMs and mergeRatePerSec take any number: 0 and below mean "never by age" and "no cap"
        tail_age_ms: whole(&m, "tailAgeMs", i64::MIN, i64::MAX)?,
        small_limit: whole(&m, "smallLimit", 0, int)? as u32,
        max_segments: whole(&m, "maxSegments", 1, int)? as u32,
        merge_fan: whole(&m, "mergeFan", 2, int)? as u32,
        dead_fraction: number(&m, "deadFraction")?,
        merge_rate_per_sec: whole(&m, "mergeRatePerSec", i32::MIN as i64, int)? as i32,
        hard_tail_factor: whole(&m, "hardTailFactor", 2, int)? as u32,
        tail_quant,
        graph,
        build_threads: whole(&m, "buildThreads", 1, int)? as u32,
        split_beam: flag(&m, SPLIT_BEAM)?,
        merge_trigger_ratio: ratio(&m, "mergeTriggerRatio")?,
        merge_mode: match m["mergeMode"].as_str() {
            "REBUILD" => MergeMode::Rebuild,
            "INSERT" => MergeMode::Insert,
            _ => return Err(bad(&m, "mergeMode", "one of [REBUILD, INSERT]")),
        },
        vector_storage: match m["vectorStorage"].as_str() {
            "HEAP" => VectorStorage::Heap,
            "MAPPED" => VectorStorage::Mapped,
            "AUTO" => VectorStorage::Auto,
            _ => return Err(bad(&m, "vectorStorage", "one of [HEAP, MAPPED, AUTO]")),
        },
        max_segment_rows: whole(&m, "maxSegmentRows", 0, int)? as u32,
        compact_ef_search: whole(&m, COMPACT_EF, 0, int)? as u32,
    };
    config.validate()?;
    Ok(config)
}

fn bad(m: &BTreeMap<String, String>, key: &str, wanted: &str) -> Error {
    Error::Argument(format!(
        "configuration key '{key}' is '{}', it must be {wanted}",
        m[key]
    ))
}

fn whole(m: &BTreeMap<String, String>, key: &str, min: i64, max: i64) -> Result<i64, Error> {
    match m[key].parse::<i64>() {
        Ok(v) if v >= min && v <= max => Ok(v),
        _ => Err(bad(m, key, &format!("a whole number from {min} to {max}"))),
    }
}

/// any number but NaN
fn number(m: &BTreeMap<String, String>, key: &str) -> Result<f64, Error> {
    match m[key].parse::<f64>() {
        Ok(v) if !v.is_nan() => Ok(v),
        _ => Err(bad(m, key, "a number")),
    }
}

/// a finite number that is not negative
fn ratio(m: &BTreeMap<String, String>, key: &str) -> Result<f64, Error> {
    let v = number(m, key)?;
    if (0.0..f64::INFINITY).contains(&v) {
        Ok(v)
    } else {
        Err(bad(m, key, "a finite number of at least 0"))
    }
}

fn alpha(m: &BTreeMap<String, String>) -> Result<f32, Error> {
    match m["graph.alpha"].parse::<f32>() {
        Ok(v) if v > 0.0 && v.is_finite() => Ok(v),
        _ => Err(bad(m, "graph.alpha", "a finite number above 0")),
    }
}

fn flag(m: &BTreeMap<String, String>, key: &str) -> Result<bool, Error> {
    match m[key].as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(bad(m, key, "true or false")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_those_of_java() {
        let c = Config::defaults();
        assert_eq!(
            (c.tail_limit, c.tail_age_ms, c.small_limit),
            (2000, 60_000, 1000)
        );
        assert_eq!((c.max_segments, c.merge_fan, c.hard_tail_factor), (2, 2, 4));
        assert_eq!((c.dead_fraction, c.merge_rate_per_sec), (0.3, 50_000));
        assert_eq!(c.graph, GraphParams::defaults());
        assert_eq!(
            (c.graph.m, c.graph.ef_construction, c.graph.ef_search),
            (16, 200, 200)
        );
        assert!(c.split_beam && c.merge_trigger_ratio == 0.10);
        assert_eq!(
            (c.merge_mode, c.vector_storage, c.compact_ef_search),
            (MergeMode::Rebuild, VectorStorage::Auto, 60)
        );
        c.validate().expect("the defaults are valid");
    }

    #[test]
    fn the_text_form_round_trips_and_has_the_java_keys() {
        let c = Config::defaults();
        let m = c.to_map();
        assert_eq!(m.len(), 23, "the 17 components, the graph as 7 keys");
        assert_eq!(m["graph.M"], "16");
        assert_eq!(m["deadFraction"], "0.3");
        assert_eq!(m["graph.alpha"], "1.0");
        assert_eq!(m["tailQuant"], "NONE");
        assert_eq!(m["vectorStorage"], "AUTO");
        assert_eq!(Config::from_map(&m).unwrap(), c);
        let none: [(&str, &str); 0] = [];
        assert_eq!(
            Config::from_map(none).unwrap(),
            c,
            "an empty map gives the defaults"
        );
    }

    #[test]
    fn a_bad_value_names_the_key() {
        let e = Config::from_map([("tailLimit", "0")])
            .unwrap_err()
            .to_string();
        assert!(e.contains("'tailLimit' is '0'"), "{e}");
        let e = Config::from_map([("tailQuant", "BINARY")])
            .unwrap_err()
            .to_string();
        assert!(e.contains("NONE or SQ8"), "{e}");
        let e = Config::from_map([("nope", "1")]).unwrap_err().to_string();
        assert!(e.contains("unknown configuration key 'nope'"), "{e}");
        assert!(Config::from_map([("graph.alpha", "NaN")]).is_err());
        assert!(Config::from_map([("mergeTriggerRatio", "-1")]).is_err());
    }

    #[test]
    fn a_stored_map_ignores_an_unknown_key_and_reports_it() {
        let mut said = Vec::new();
        let c = Config::from_stored_map([("future", "x"), ("tailLimit", "7")], |w| {
            said.push(w.to_string())
        })
        .unwrap();
        assert_eq!(c.tail_limit, 7);
        assert_eq!(said, ["unknown configuration key 'future' ignored"]);
    }

    #[test]
    fn reconfigure_takes_the_three_knobs_all_or_none() {
        let c = Config::defaults();
        let next = c
            .with_changes([
                ("graph.efSearch", "50"),
                ("splitBeam", "false"),
                ("compactEfSearch", "9"),
            ])
            .unwrap();
        assert_eq!(
            (
                next.graph.ef_search,
                next.split_beam,
                next.compact_ef_search
            ),
            (50, false, 9)
        );
        assert!(
            c.with_changes([("tailLimit", "5")])
                .unwrap_err()
                .to_string()
                .contains("cannot change")
        );
        assert!(
            c.with_changes([("tailLimit", "2000")]).is_ok(),
            "an unchanged value is accepted"
        );
        let both = c.with_changes([("splitBeam", "false"), ("tailLimit", "5")]);
        assert!(both.is_err(), "one refusal refuses all");
        assert!(c.with_changes([("nope", "1")]).is_err());
        assert!(c.with_changes([("graph.efSearch", "-1")]).is_err());
    }
}
