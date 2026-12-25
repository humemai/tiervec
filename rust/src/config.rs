//! `TieredIndex.Config` of the Java build, its text form (`Config.toMap`, `Config.fromMap`, `Config.fromStoredMap`) and the rule of
//! `TieredIndex.reconfigure`. The names are the Java ones in snake case; the keys of the text form are the Java ones unchanged, so that a
//! configuration that the Java build wrote can be read.

use std::collections::BTreeMap;

use crate::error::Error;
use crate::segment::Metric;

/// The code kind of a flat tail (`Quant`). A tail takes `None` or `Sq8`; `Binary` exists for the flat index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quant {
    /// no codes: every search is an exact fp32 scan
    None,
    /// symmetric int8 codes, scanned and then reranked in fp32
    Sq8,
    /// one sign bit per dimension (flat index only)
    Binary,
}

/// How a merge builds its result (`TieredIndex.MergeMode`). `Insert` copies the graph of the base, the largest segment that the merge takes,
/// and inserts the rows of the other segments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeMode {
    Rebuild,
    Insert,
    /// A seal links its rows into the large graph, which is not built again (`grow.rs`, issues #781 and #752), for a tier under
    /// `graph.sq8Only`; a segment that reaches `deadFraction` hidden rows is compacted: its graph is copied without them and repaired. Where
    /// a graph cannot be grown, `Insert` applies.
    Grow,
}

/// Where a segment keeps its fp32 vectors (`TieredIndex.VectorStorage`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VectorStorage {
    Heap,
    Mapped,
    Auto,
}

/// The precision of the vectors that graph construction reads when it picks neighbours (`BuildPrecision` of Java, issue #642). It changes
/// only the distances of the insert (the descent, the beam, the neighbour selection, the reverse links, the outside slot): the stored
/// vectors, the codes, the segment format and the search are the same for every value, so it is not part of a configuration file or of the
/// fingerprint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BuildPrecision {
    /// the fp32 vectors, as before (what an in-memory tier reads when `GraphParams::build_precision` is `None`)
    #[default]
    Fp32,
    /// a copy rounded to fp16, widened per distance (F16C where the CPU has it)
    Fp16,
    /// the SQ8 codes of the rows against the decoded row that is being inserted, the kernel of the SQ8 walk; needs `sq8`
    Sq8,
    /// the SQ8 codes of both sides, an int8 dot product (AVX-VNNI, AVX2, or NEON `sdot`); needs `sq8`
    Sq8Sym,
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
    /// no upper layers: every row is on layer 0 only, and a search starts at the live row nearest to the mean of the rows, which the build picks
    /// (`graph.flat`). The footer of a segment records it
    pub flat: bool,
    /// the link rule of DiskANN on layer 0 (`graph.prunedDegree`), 0 for the rule of HNSW. A new row takes up to this many links from all the
    /// rows that its walk expanded and found; a list may then grow to `2 * m` (the slack) and is pruned back to this many, with no fill
    pub pruned_degree: u32,
    /// keep the full-precision vectors as an fp16 copy (`GraphIndex.Params.fp16`, section `VEC16`, docs/SEGMENT-FORMAT.md, "The fp16 copy")
    pub fp16: bool,
    /// keep no full-precision vector at all, only the SQ8 codes, and score every sealed row on them (`GraphIndex.Params.sq8Only`, docs/SEGMENT-FORMAT.md,
    /// "Codes only"). It needs `sq8` and excludes `fp16`; set when the index is created, because the fp32 copy cannot be brought back later
    pub sq8_only: bool,
    /// the sealed segments also carry RaBitQ codes of this many bits per dimension (1, 2 or 4; 0 is off, the default) and their walk runs on the
    /// RaBitQ estimates instead of the SQ8 codes, with the rerank from the full vectors as for SQ8 (`graph.codes` = `rabitq1`, `rabitq2`,
    /// `rabitq4`; docs/SEGMENT-FORMAT.md, "RaBitQ codes"). The vectors stay in the segment: it excludes `sq8Only`
    pub rabitq_bits: u8,
    /// the SQ8 codes of a sealed segment are taken after one mean vector of the segment is subtracted from each row (`graph.sq8Centered`,
    /// issue #779, docs/SEGMENT-FORMAT.md, "Centered SQ8 codes"). `None` (`AUTO`), the default, lets the library choose: an index that
    /// exists keeps what it was made with, and a new one is centered when the metric is cosine and it keeps the codes alone (`sq8_only`).
    /// A named value is used as named. `true` needs `sq8`. The configuration of an open tier holds the decided value
    pub sq8_centered: Option<bool>,
    /// the vectors that construction reads (not stored, not in the fingerprint). `None` lets the library choose: the in-memory tiers read fp32,
    /// except an index with an fp16 copy and codes (issue #642) or with `sq8_only` (issue #784), which reads the SQ8 codes of both sides
    /// (`Sq8Sym`) and holds no fp32 rows while it builds; the SQLite adapter reads them when the index has codes (issue #747). `Some(Fp32)` is fp32 everywhere
    pub build_precision: Option<BuildPrecision>,
}

impl GraphParams {
    /// the most rows that `outside_draws` may draw
    pub const MAX_OUTSIDE_DRAWS: u32 = 64;

    pub fn defaults() -> GraphParams {
        GraphParams {
            m: 16,
            ef_construction: 200,
            ef_search: 200,
            alpha: if cfg!(feature = "vamana-on") {
                1.2
            } else {
                1.0
            },
            sq8: false,
            seed: 42,
            outside_draws: 0,
            flat: cfg!(feature = "vamana-on"),
            pruned_degree: 0,
            fp16: false,
            sq8_only: false,
            rabitq_bits: 0,
            sq8_centered: None,
            build_precision: None,
        }
    }

    /// `graph.prunedDegree` as the links are made with it. With the test feature `vamana-on` a flat graph that names none takes 3/2 of its `m`.
    pub(crate) fn pruned(&self) -> u32 {
        if cfg!(feature = "vamana-on") && self.flat && self.pruned_degree == 0 {
            self.m * 3 / 2
        } else {
            self.pruned_degree
        }
    }

    /// the combination that the mode allows: codes-only needs the SQ8 codes and has no fp16 copy (`GraphIndex.Params` refuses the rest)
    pub fn check_sq8_only(&self) -> Result<(), String> {
        if self.sq8_only && !self.sq8 {
            return Err("graph.sq8Only keeps only the SQ8 codes: set graph.sq8 as well".into());
        }
        if self.sq8_only && self.fp16 {
            return Err("graph.sq8Only keeps no vector copy, so it excludes graph.fp16".into());
        }
        Ok(())
    }

    /// centering is a way to make the SQ8 codes, so it needs them
    pub fn check_sq8_centered(&self) -> Result<(), String> {
        if self.centered() && !self.sq8 {
            return Err("graph.sq8Centered changes the SQ8 codes: set graph.sq8 as well".into());
        }
        Ok(())
    }

    /// Whether the SQ8 codes are centered, for a build: false while the choice is open, which [`GraphParams::decide_centered`] closes
    /// before a tier or a SQLite index builds anything.
    pub(crate) fn centered(&self) -> bool {
        self.sq8_centered == Some(true)
    }

    /// The one place that decides `sq8_centered` (issue #779). `held` is what an index that exists was made with, `None` when nothing
    /// of it says (a new index, or one that has no codes yet). A named value wins over it.
    pub(crate) fn decide_centered(&self, metric: Metric, held: Option<bool>) -> bool {
        self.sq8_centered.unwrap_or_else(|| {
            self.sq8 && held.unwrap_or(self.sq8_only && metric == Metric::Cosine)
        })
    }

    /// RaBitQ codes are 1, 2 or 4 bits, and they walk beside the vectors of the segment: no codes-only mode
    pub fn check_rabitq(&self) -> Result<(), String> {
        if !matches!(self.rabitq_bits, 0 | 1 | 2 | 4) {
            return Err(format!(
                "graph.codes: RaBitQ codes have 1, 2 or 4 bits, not {}",
                self.rabitq_bits
            ));
        }
        if self.rabitq_bits != 0 && self.sq8_only {
            return Err(
                "graph.codes rabitq keeps the vectors of the segment, so it excludes graph.sq8Only"
                    .into(),
            );
        }
        Ok(())
    }

    /// the precisions that read the SQ8 codes need them
    pub fn check_build_precision(&self) -> Result<(), String> {
        if matches!(
            self.build_precision,
            Some(BuildPrecision::Sq8 | BuildPrecision::Sq8Sym)
        ) && !self.sq8
        {
            return Err("construction from SQ8 codes needs graph.sq8".into());
        }
        Ok(())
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
    /// `None` (`AUTO`), the default, lets the exact list of new rows choose: SQ8 from a size on when the index has `graph.sq8`, fp32
    /// otherwise (`tail.rs`, issue #722). A named quantization is used as named.
    pub tail_quant: Option<Quant>,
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
    /// Whether a segment that holds SQ8 codes alone (`graph.sq8Only`) is walked on 1-bit records derived from them (`oneBitWalk`, issue
    /// #803): `true` is `AUTO`, the default, which does it for a large enough segment when the memory budget has room for the records;
    /// `false` never does. It changes no file format and is not part of the fingerprint; the effort that a segment file keeps is measured on the
    /// walk that the segment has, so that number can differ
    pub one_bit_walk: bool,
    /// Under `mergeMode` `GROW`: the rows of one chunk of the layer 0 lists of the graph that grows (`growLinkChunkRows`), a power of two from 8
    /// to 256; 0 is 256. A seal copies every chunk that it writes a list in, so smaller chunks hold less beside the graph that searches read.
    /// Like the two settings below it changes neither the graph nor a file, and is not part of the fingerprint.
    pub grow_link_chunk_rows: u32,
    /// The same for the codes and the 1-bit records of the in-memory tier (`growCodeChunkRows`). The SQLite adapter keeps chunks of 256 rows.
    pub grow_code_chunk_rows: u32,
    /// The most rows that a growth keeps decoded as fp32 from one new row to the next (`growDecodedRows`); 0 is 8192. Fewer rows hold less
    /// memory and decode more often.
    pub grow_decoded_rows: u32,
}

/// the beam of a segment that walks on SQ8 codes when a search names none
pub const DEFAULT_COMPACT_EF_SEARCH: u32 = 80;

const EF_SEARCH: &str = "graph.efSearch";
const SQ8_CENTERED: &str = "graph.sq8Centered";
const SPLIT_BEAM: &str = "splitBeam";
const COMPACT_EF: &str = "compactEfSearch";
const ONE_BIT_WALK: &str = "oneBitWalk";
const GROW_SIZES: [&str; 3] = ["growLinkChunkRows", "growCodeChunkRows", "growDecodedRows"];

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
            tail_quant: None,
            graph: GraphParams::defaults(),
            build_threads: cpus.saturating_sub(1).clamp(1, 4) as u32,
            split_beam: true,
            merge_trigger_ratio: 0.10,
            merge_mode: MergeMode::Rebuild,
            vector_storage: VectorStorage::Auto,
            max_segment_rows: 0,
            compact_ef_search: DEFAULT_COMPACT_EF_SEARCH,
            one_bit_walk: true,
            grow_link_chunk_rows: 0,
            grow_code_chunk_rows: 0,
            grow_decoded_rows: 0,
        }
    }

    /// The rules of the compact constructor of the Java record: a setting out of range is refused.
    pub fn validate(&self) -> Result<(), Error> {
        // `GraphIndex.Params` refuses an outside slot out of range when it is made, before the `Config` that holds it
        let draws = self.graph.outside_draws;
        if draws > GraphParams::MAX_OUTSIDE_DRAWS {
            return Err(Error::Argument(format!(
                "outsideDraws is {draws}, it must be from 0 to {}",
                GraphParams::MAX_OUTSIDE_DRAWS
            )));
        }
        for (key, rows) in [
            ("growLinkChunkRows", self.grow_link_chunk_rows),
            ("growCodeChunkRows", self.grow_code_chunk_rows),
        ] {
            if rows != 0 && !(rows.is_power_of_two() && (8..=256).contains(&rows)) {
                return Err(Error::Argument(format!(
                    "{key} is {rows}, it must be 0 or a power of two from 8 to 256"
                )));
            }
        }
        if self.grow_decoded_rows != 0 && self.grow_decoded_rows < 64 {
            return Err(Error::Argument(format!(
                "growDecodedRows is {}, it must be 0 or at least 64",
                self.grow_decoded_rows
            )));
        }
        let (pruned, m) = (self.graph.pruned_degree, self.graph.m);
        if pruned > m.saturating_mul(2) {
            return Err(Error::Argument(format!(
                "prunedDegree is {pruned}, it must be at most 2 * M ({})",
                m.saturating_mul(2)
            )));
        }
        self.graph.check_sq8_only().map_err(Error::Argument)?;
        self.graph.check_sq8_centered().map_err(Error::Argument)?;
        self.graph.check_rabitq().map_err(Error::Argument)?;
        self.graph
            .check_build_precision()
            .map_err(Error::Argument)?;
        // every count is an `int` in Java: a value above `i32::MAX` has no Java form
        let int = i32::MAX as u32;
        let ok = self.tail_limit >= 1
            && self.max_segments >= 1
            && self.merge_fan >= 2
            && self.hard_tail_factor >= 2
            && self.build_threads >= 1
            && [
                self.tail_limit,
                self.small_limit,
                self.max_segments,
                self.merge_fan,
                self.hard_tail_factor,
                self.build_threads,
                self.max_segment_rows,
                self.compact_ef_search,
                self.graph.m,
                self.graph.ef_construction,
                self.graph.ef_search,
            ]
            .iter()
            .all(|&n| n <= int)
            && self.merge_trigger_ratio >= 0.0
            && self.merge_trigger_ratio.is_finite();
        if !ok {
            return Err(Error::Argument("bad config".into()));
        }
        if self.tail_quant == Some(Quant::Binary) {
            return Err(Error::Argument(
                "tail quant must be AUTO (unset), NONE or SQ8".into(),
            ));
        }
        Ok(())
    }

    /// whether this configuration keeps one graph and grows it (`MergeMode::Grow`); under `Grow` with other settings `Insert` applies
    pub(crate) fn grows(&self) -> bool {
        let g = &self.graph;
        self.merge_mode == MergeMode::Grow
            && g.sq8
            && g.sq8_only
            && g.rabitq_bits == 0
            && g.outside_draws == 0
    }

    /// The text form (`Config.toMap`): the Java keys and values. `from_map` of the result equals this configuration.
    pub fn to_map(&self) -> Vec<(&'static str, String)> {
        let g = &self.graph;
        let mut m = Vec::with_capacity(23);
        let mut put = |k: &'static str, v: String| m.push((k, v));
        put("tailLimit", self.tail_limit.to_string());
        put("tailAgeMs", self.tail_age_ms.to_string());
        put("smallLimit", self.small_limit.to_string());
        put("maxSegments", self.max_segments.to_string());
        put("mergeFan", self.merge_fan.to_string());
        put("deadFraction", java_double(self.dead_fraction));
        put("mergeRatePerSec", self.merge_rate_per_sec.to_string());
        put("hardTailFactor", self.hard_tail_factor.to_string());
        put(
            "tailQuant",
            match self.tail_quant {
                None => "AUTO",
                Some(Quant::None) => "NONE",
                Some(Quant::Sq8) => "SQ8",
                Some(Quant::Binary) => "BINARY",
            }
            .into(),
        );
        put("graph.M", g.m.to_string());
        put("graph.efConstruction", g.ef_construction.to_string());
        put(EF_SEARCH, g.ef_search.to_string());
        put("graph.alpha", java_float(g.alpha));
        put("graph.sq8", g.sq8.to_string());
        put("graph.seed", g.seed.to_string());
        put("graph.outsideDraws", g.outside_draws.to_string());
        put("graph.flat", g.flat.to_string());
        put("graph.prunedDegree", g.pruned_degree.to_string());
        put("graph.fp16", g.fp16.to_string());
        put("graph.sq8Only", g.sq8_only.to_string());
        put(
            SQ8_CENTERED,
            g.sq8_centered
                .map_or_else(|| "AUTO".into(), |c| c.to_string()),
        );
        put(
            "graph.codes",
            match g.rabitq_bits {
                0 => "none".to_string(),
                b => format!("rabitq{b}"),
            },
        );
        put("buildThreads", self.build_threads.to_string());
        put(SPLIT_BEAM, self.split_beam.to_string());
        put("mergeTriggerRatio", java_double(self.merge_trigger_ratio));
        put(
            "mergeMode",
            match self.merge_mode {
                MergeMode::Rebuild => "REBUILD",
                MergeMode::Insert => "INSERT",
                MergeMode::Grow => "GROW",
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
        put(
            ONE_BIT_WALK,
            if self.one_bit_walk { "AUTO" } else { "false" }.into(),
        );
        // only when set, so that the keys of a configuration without them are those of before
        for (key, value) in [
            ("growLinkChunkRows", self.grow_link_chunk_rows),
            ("growCodeChunkRows", self.grow_code_chunk_rows),
            ("growDecodedRows", self.grow_decoded_rows),
        ] {
            if value != 0 {
                m.push((key, value.to_string()));
            }
        }
        m
    }

    /// The fingerprint of an index with this configuration (`Config.fingerprint`): what decides the data of the graphs and their files. The
    /// search-time knobs, the settings of the tail, the maintenance policy, `vectorStorage` and `graph.seed` are not in it; `graph.outsideDraws`
    /// is, only when it is not 0, and `graph.flat` only when it is set.
    pub fn fingerprint(&self, dim: usize, metric: Metric) -> Result<Fingerprint, Error> {
        if dim < 1 {
            return Err(Error::Argument("dim".into()));
        }
        let g = &self.graph;
        let text = format!(
            "tiervec-fingerprint=1;dim={dim};metric={};idBytes={ID_WIDTH};graph.M={};graph.efConstruction={};graph.alpha={};graph.sq8={}{}{}{}{}{}{}{};layer0=csr",
            metric_name(metric),
            g.m,
            g.ef_construction,
            java_float(g.alpha),
            g.sq8,
            if g.outside_draws == 0 {
                String::new()
            } else {
                format!(";graph.outsideDraws={}", g.outside_draws)
            },
            if g.flat { ";graph.flat=true" } else { "" },
            if g.pruned_degree == 0 {
                String::new()
            } else {
                format!(";graph.prunedDegree={}", g.pruned_degree)
            },
            if g.fp16 { ";graph.fp16=true" } else { "" },
            if g.sq8_only {
                ";graph.sq8Only=true"
            } else {
                ""
            },
            if g.rabitq_bits == 0 {
                String::new()
            } else {
                format!(";graph.codes=rabitq{}", g.rabitq_bits)
            },
            if g.centered() {
                ";graph.sq8Centered=true"
            } else {
                ""
            },
        );
        let sha256 = {
            use sha2::{Digest, Sha256};
            Sha256::digest(text.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        Ok(Fingerprint { text, sha256 })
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
        let now: BTreeMap<&str, String> = self.to_map().into_iter().collect();
        let sorted: BTreeMap<String, String> = changes
            .into_iter()
            .map(|(k, v)| (k.as_ref().to_string(), v.as_ref().to_string()))
            .collect();
        let mut next = self.clone();
        for (k, v) in &sorted {
            let Some(current) = now.get(k.as_str()) else {
                return Err(Error::Argument(format!("unknown configuration key '{k}'")));
            };
            // `AUTO` asks for what the open tier has: a host passes the map that it created the tier with
            if current != v && !(k == SQ8_CENTERED && v == "AUTO") {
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
    let mut m: BTreeMap<String, String> = Config::defaults()
        .to_map()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    // sorted: the first refusal and the warnings do not depend on the order of the map
    let given: BTreeMap<String, String> = map
        .into_iter()
        .map(|(k, v)| (k.as_ref().to_string(), v.as_ref().to_string()))
        .collect();
    for (k, v) in given {
        // the sizes of a growth are written only when they are set, so the defaults do not list them
        if !m.contains_key(&k) && !GROW_SIZES.contains(&k.as_str()) {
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
        flat: flag(&m, "graph.flat")?,
        pruned_degree: whole(&m, "graph.prunedDegree", 0, (i32::MAX / 2) as i64)? as u32,
        fp16: flag(&m, "graph.fp16")?,
        sq8_only: flag(&m, "graph.sq8Only")?,
        rabitq_bits: match m["graph.codes"].as_str() {
            "none" => 0,
            "rabitq1" => 1,
            "rabitq2" => 2,
            "rabitq4" => 4,
            _ => {
                return Err(bad(
                    &m,
                    "graph.codes",
                    "one of [none, rabitq1, rabitq2, rabitq4]",
                ));
            }
        },
        sq8_centered: match m[SQ8_CENTERED].as_str() {
            "AUTO" => None,
            "true" => Some(true),
            "false" => Some(false),
            _ => return Err(bad(&m, SQ8_CENTERED, "AUTO, true or false")),
        },
        build_precision: None,
    };
    let tail_quant = match m["tailQuant"].as_str() {
        "AUTO" => None,
        "NONE" => Some(Quant::None),
        "SQ8" => Some(Quant::Sq8),
        "BINARY" => return Err(bad(&m, "tailQuant", "AUTO, NONE or SQ8")),
        _ => return Err(bad(&m, "tailQuant", "one of [AUTO, NONE, SQ8, BINARY]")),
    };
    let int = i32::MAX as i64;
    let one_bit_walk = match m[ONE_BIT_WALK].as_str() {
        "AUTO" => true,
        "false" => false,
        _ => return Err(bad(&m, ONE_BIT_WALK, "AUTO or false")),
    };
    let optional = |key: &str| -> Result<u32, Error> {
        if m.contains_key(key) {
            Ok(whole(&m, key, 0, int)? as u32)
        } else {
            Ok(0)
        }
    };
    let config = Config {
        grow_link_chunk_rows: optional("growLinkChunkRows")?,
        grow_code_chunk_rows: optional("growCodeChunkRows")?,
        grow_decoded_rows: optional("growDecodedRows")?,
        one_bit_walk,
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
            "GROW" => MergeMode::Grow,
            _ => return Err(bad(&m, "mergeMode", "one of [REBUILD, INSERT, GROW]")),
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
    match java_text(&m[key]).and_then(|t| t.parse::<f64>().ok()) {
        Some(v) if !v.is_nan() => Ok(v),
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
    match java_text(&m["graph.alpha"]).and_then(|t| t.parse::<f32>().ok()) {
        Some(v) if v > 0.0 && v.is_finite() => Ok(v),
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

/// the width of an id in a segment file (`SegmentFormat.ID_WIDTH`), a part of the fingerprint text
const ID_WIDTH: u32 = 8;

/// The fingerprint of an index definition (`TieredIndex.Fingerprint`), see [`Config::fingerprint`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fingerprint {
    /// the canonical text, `key=value` parts joined by `;`
    pub text: String,
    /// the SHA-256 of the text in UTF-8, 64 hex digits
    pub sha256: String,
}

/// `Metric.name()` of the Java build
fn metric_name(metric: Metric) -> &'static str {
    match metric {
        Metric::Cosine => "COSINE",
        Metric::Dot => "DOT",
        Metric::L2 => "L2",
    }
}

/// `Double.toString`: the shortest digits that read back to the same number (when one digit is enough, the closest of two digits, which only
/// differs for numbers next to the smallest: `4.9E-324`), in decimal for 10^-3 up to 10^7 and as `d.dddE<exp>` outside (`1.0E-4`, `1.0E10`),
/// always with a digit after the point.
fn java_double(v: f64) -> String {
    let shortest = format!("{:e}", v.abs());
    let two = format!("{:.1e}", v.abs());
    let text = {
        let back = two_ok(&two, v.abs());
        two_digits(shortest, two, back)
    };
    java_number(
        v.is_nan(),
        v.is_infinite(),
        v.is_sign_negative(),
        v == 0.0,
        &text,
    )
}

/// the two-digit form, when the shortest has one digit and the two-digit one reads back to the same number
fn two_digits(shortest: String, two: String, reads_back: bool) -> String {
    let one_digit = shortest
        .split_once('e')
        .is_some_and(|(m, _)| !m.contains('.'));
    if one_digit && reads_back {
        two
    } else {
        shortest
    }
}

/// whether the text reads back to `v`
fn two_ok<T: std::str::FromStr + PartialEq>(text: &str, v: T) -> bool {
    text.parse::<T>().is_ok_and(|r| r == v)
}

/// `Float.toString`, as `java_double` is `Double.toString`
fn java_float(v: f32) -> String {
    let shortest = format!("{:e}", v.abs());
    let two = format!("{:.1e}", v.abs());
    let text = {
        let back = two_ok(&two, v.abs());
        two_digits(shortest, two, back)
    };
    java_number(
        v.is_nan(),
        v.is_infinite(),
        v.is_sign_negative(),
        v == 0.0,
        &text,
    )
}

/// `shortest` is the `{:e}` form of the absolute value, such as `1.2345e-4`
fn java_number(nan: bool, inf: bool, neg: bool, zero: bool, shortest: &str) -> String {
    if nan {
        return "NaN".into();
    }
    let sign = if neg { "-" } else { "" };
    if inf {
        return format!("{sign}Infinity");
    }
    if zero {
        return format!("{sign}0.0");
    }
    let (mantissa, exp) = shortest.split_once('e').expect("a {:e} form");
    let exp: i32 = exp.parse().expect("an exponent");
    let all: String = mantissa.chars().filter(|c| *c != '.').collect();
    let digits = match all.trim_end_matches('0') {
        "" => "0",
        d => d,
    }
    .to_string();
    if (-3..7).contains(&exp) {
        let point = exp + 1; // digits before the point
        let body = if point <= 0 {
            format!("0.{}{digits}", "0".repeat((-point) as usize))
        } else if digits.len() as i32 <= point {
            format!(
                "{digits}{}.0",
                "0".repeat((point - digits.len() as i32) as usize)
            )
        } else {
            format!(
                "{}.{}",
                &digits[..point as usize],
                &digits[point as usize..]
            )
        };
        format!("{sign}{body}")
    } else {
        let rest = if digits.len() > 1 { &digits[1..] } else { "0" };
        format!("{sign}{}.{rest}E{exp}", &digits[..1])
    }
}

/// The text of a number as `Double.parseDouble` and `Float.parseFloat` read it, in a form that Rust reads: spaces and control characters
/// are trimmed at both ends, a trailing `f`, `F`, `d` or `D` is dropped, `NaN` and `Infinity` are the names of Java (not `inf`), and nothing
/// that is not a decimal number is taken. A hexadecimal floating-point number is not read.
fn java_text(s: &str) -> Option<String> {
    let t = s.trim_matches(|c: char| c <= ' ');
    let (sign, body) = match t.as_bytes().first()? {
        b'+' => ("", &t[1..]),
        b'-' => ("-", &t[1..]),
        _ => ("", t),
    };
    if body.starts_with(['+', '-']) {
        return None; // a second sign
    }
    match body {
        "NaN" => return Some("NaN".into()),
        "Infinity" => return Some(format!("{sign}inf")),
        _ => {}
    }
    let body = body.strip_suffix(['f', 'F', 'd', 'D']).unwrap_or(body);
    let numeric = body
        .bytes()
        .all(|b| b.is_ascii_digit() || b".eE+-".contains(&b))
        && body.bytes().any(|b| b.is_ascii_digit());
    numeric.then(|| format!("{sign}{body}"))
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
            (MergeMode::Rebuild, VectorStorage::Auto, 80)
        );
        c.validate().expect("the defaults are valid");
    }

    #[test]
    fn the_sizes_of_a_growth_are_read_from_a_map_and_written_only_when_set() {
        let set: Vec<(&str, &str)> = GROW_SIZES.iter().copied().zip(["8", "32", "512"]).collect();
        let c = Config::from_map(set).unwrap();
        assert_eq!(
            (
                c.grow_link_chunk_rows,
                c.grow_code_chunk_rows,
                c.grow_decoded_rows
            ),
            (8, 32, 512)
        );
        assert_eq!(Config::from_map(c.to_map()).unwrap(), c);
        assert!(
            !Config::defaults()
                .to_map()
                .iter()
                .any(|(k, _)| GROW_SIZES.contains(k))
        );
        assert!(Config::from_map([("growLinkChunkRows", "12")]).is_err());
    }

    #[test]
    fn the_text_form_round_trips_and_has_the_java_keys() {
        let c = Config::defaults();
        let ordered = c.to_map();
        assert_eq!(
            ordered.iter().map(|(k, _)| *k).take(4).collect::<Vec<_>>(),
            ["tailLimit", "tailAgeMs", "smallLimit", "maxSegments"],
            "the order of Java, not a sorted one"
        );
        let m: BTreeMap<&str, String> = ordered.into_iter().collect();
        assert_eq!(m.len(), 30, "the 18 components, the graph as 13 keys");
        assert_eq!(m["graph.M"], "16");
        assert_eq!(m["deadFraction"], "0.3");
        assert_eq!(m["graph.alpha"], "1.0");
        assert_eq!(m["tailQuant"], "AUTO");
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

    #[test]
    fn numbers_are_written_as_java_writes_them() {
        for (v, text) in [
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (1.0, "1.0"),
            (0.3, "0.3"),
            (0.001, "0.001"),
            (0.0001, "1.0E-4"),
            (1234567.0, "1234567.0"),
            (1.0e7, "1.0E7"),
            (12345678.5, "1.23456785E7"),
            (1.0e21, "1.0E21"),
            (123.456, "123.456"),
            (f64::INFINITY, "Infinity"),
            (f64::NEG_INFINITY, "-Infinity"),
            (f64::NAN, "NaN"),
        ] {
            assert_eq!(java_double(v), text);
        }
        assert_eq!(java_float(0.1), "0.1");
        assert_eq!(java_float(1.5e-5), "1.5E-5");
        assert_eq!(java_float(16777216.0), "1.6777216E7");
        assert_eq!(
            java_float(1e-45),
            "1.4E-45",
            "the closest of two digits, as Java"
        );
        assert_eq!(java_double(5e-324), "4.9E-324");
        assert_eq!(java_double(0.3), "0.3");
    }

    #[test]
    fn numbers_are_read_as_java_reads_them() {
        fn reads(s: &str) -> bool {
            java_text(s).and_then(|t| t.parse::<f64>().ok()).is_some()
        }
        for ok in [
            " 0.5 ", "1d", "1F", "+7", "-1e-4", "Infinity", ".5", "5.", "1E3", "1e+3",
        ] {
            assert!(reads(ok), "{ok:?}");
        }
        for no in [
            "inf", "infinity", "nan", "", "e5", "1_0", "0x10", "1 0", "-", "++1", "+-1", "--1",
            "-+1",
        ] {
            assert!(!reads(no), "{no:?}");
        }
        let e = Config::from_map([("deadFraction", "inf")]).unwrap_err();
        assert!(e.to_string().contains("'deadFraction' is 'inf'"), "{e}");
    }

    #[test]
    fn the_fingerprint_is_the_text_and_its_sha256() {
        let fp = Config::defaults().fingerprint(8, Metric::L2).unwrap();
        assert_eq!(
            fp.text,
            "tiervec-fingerprint=1;dim=8;metric=L2;idBytes=8;graph.M=16;graph.efConstruction=200;graph.alpha=1.0;graph.sq8=false;layer0=csr"
        );
        assert_eq!(fp.sha256.len(), 64);
        let mut c = Config::defaults();
        c.graph.outside_draws = 3;
        c.graph.seed = 7;
        c.tail_limit = 5;
        let with = c.fingerprint(8, Metric::L2).unwrap();
        assert!(
            with.text
                .ends_with("graph.sq8=false;graph.outsideDraws=3;layer0=csr")
        );
        c.graph.outside_draws = 0;
        assert_eq!(
            c.fingerprint(8, Metric::L2).unwrap(),
            fp,
            "seed and tail are not in it"
        );
        assert!(c.fingerprint(0, Metric::L2).is_err());
    }

    #[test]
    fn a_count_above_an_int_and_an_outside_slot_out_of_range_are_refused() {
        let mut c = Config::defaults();
        c.tail_limit = i32::MAX as u32 + 1;
        assert!(c.validate().is_err());
        let mut c = Config::defaults();
        c.graph.outside_draws = 65;
        let e = c.validate().unwrap_err().to_string();
        assert!(
            e.contains("outsideDraws is 65, it must be from 0 to 64"),
            "{e}"
        );
    }
}
