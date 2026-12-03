//! The record of what the title's programs did not draw, for 6StarWarrant's
//! shader lab: every part drawn by its WGSL family instead (or, offscreen,
//! not drawn) is counted under one record per material shader, program
//! pair (or missing program) and reason, with the programs' names, keys
//! and stages, what triggered it, a few placements to find it by and the
//! box about them all. Bounded: at most [`MAX_RECORDS`] records a session
//! (the rest counted on a summary line) and [`MAX_SAMPLES`] placements a
//! record. Written as JSON lines to
//! `<cache>/title-fallbacks/<snapshot>-<date>-<time>.jsonl`, the whole file
//! again each time the counts are written (never per frame); the format is
//! described in `docs/vicegripz.md` (*The title's own programs*).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Records kept a session; past this, parts are counted on the summary
/// line only.
pub const MAX_RECORDS: usize = 500;
/// Placements kept a record, to find it by.
pub const MAX_SAMPLES: usize = 5;

/// Why a part is not drawn by the title's programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    /// The material names a shader no description gives.
    NoShader,
    /// The shader lists no G-buffer pair.
    NoPair,
    /// A program of the pair is not in the pack.
    Untranslated,
    /// The lab flags a program as wrong at 32-lane subgroups.
    Flagged,
    /// A loop whose exit reads a size query, with rebuilt descriptor
    /// fields: it may never end.
    LoopRisk,
    /// No translated mesh program's outputs meet the pixel program's
    /// inputs.
    PairingFailed,
    /// A binding the emulation does not feed.
    BindingUnresolved,
    /// The pipeline (or a module) was not made: wgpu's or naga's message.
    PipelineError,
    /// The material's draw bucket blends (decals), and the title's blend
    /// state for it is not read yet.
    BlendUntraced,
    /// The pair's draws did not finish on the GPU within the time limit.
    GpuTimeLimit,
    /// The pair's draws finish, but slowly (over 2 ms a draw).
    Slow,
    /// The pair runs but its output differs from the WGSL view of the
    /// same parts (compare mode).
    Mismatch,
    /// Left out by the command line (`--skip`).
    Skipped,
    /// A note, not a fallback: drawn by the title's programs, its pixel
    /// program carrying a stale `FLAGGED` label (the keys in
    /// `approximations`).
    StaleFlag,
    /// A note from a loop-cap diagnostic snapshot: the pair's loops hit
    /// the lab's cap (`loop_report`: the header offset + 1, the hits).
    LoopCapped,
    /// A note, not a fallback: drawn, its programs reading descriptor
    /// words (the lab's contract 9) with bits this path writes as 0 for
    /// want of a source (the reads in `approximations`).
    DescriptorWords,
}

impl Reason {
    /// Whether the part is drawn by the title's programs all the same.
    pub fn drawn(self) -> bool {
        matches!(self, Reason::Slow | Reason::StaleFlag | Reason::LoopCapped | Reason::DescriptorWords)
    }
}

/// One program of a record: its name, its key (the FNV-1a 64 of its
/// shader container, as the pack and `meta.jsonl` name it), its native
/// program number and stage, and for one not in the pack the lab's own
/// words for why.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct ProgramId {
    pub name: String,
    pub key: String,
    pub program: u32,
    pub stage: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl ProgramId {
    /// A program by its key, named and staged as known.
    pub fn new(name: &str, key: u64, program: u32, stage: &str) -> ProgramId {
        ProgramId { name: name.to_owned(), key: format!("{key:016x}"), program, stage: stage.to_owned(), reason: None }
    }
}

/// A binding the emulation does not feed: its entry in `meta.jsonl` and
/// what was at its place.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct BindingMiss {
    pub class: String,
    pub register: Option<u32>,
    pub space: Option<u32>,
    pub kind: String,
    pub stride: u32,
    pub key: String,
    /// What it was given: nothing, the wrong kind, the wrong size.
    pub had: String,
}

/// The GPU's time for a pair's draws.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Timing {
    pub median_us: f64,
    pub draws: u64,
}

/// How a pair's output differs from the WGSL view's, for one target.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize)]
pub struct Difference {
    pub mean: f32,
    pub max: f32,
    /// The share of covered pixels over the threshold.
    pub over: f32,
}

/// A mismatch: albedo, normal and depth apart, and small crops of both
/// pictures.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct Mismatch {
    pub albedo: Difference,
    pub normal: Difference,
    pub depth: Difference,
    pub crops: Vec<String>,
}

/// What a pair or a material came to, apart from where it is used.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct Detail {
    /// wgpu's or naga's message, whole.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The `approximations` keys that triggered it (flagged, loop risk).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub approximations: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding: Option<BindingMiss>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timing: Option<Timing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mismatch: Option<Mismatch>,
    /// The lab's `LAB_LOOP_CAP` report: the loop header's offset + 1, and
    /// the capped hits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loop_report: Option<[u32; 2]>,
}

/// A material's outcome: the shader, the reason, the programs, the detail.
#[derive(Debug, Clone, PartialEq)]
pub struct Fallback {
    pub shader: String,
    pub reason: Reason,
    pub programs: Vec<ProgramId>,
    pub detail: Box<Detail>,
}

/// A placement to find a record by.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Sample {
    pub archetype: String,
    /// Its number in the world's placements, where known (the World view
    /// knows its instances only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement: Option<u32>,
    pub position: [f32; 3],
}

/// One use of a part: its triangles, its placements (draws), some of them
/// to show, and the box about them in the world.
#[derive(Debug, Clone, PartialEq)]
pub struct Use {
    pub triangles: u64,
    pub draws: u64,
    pub samples: Vec<Sample>,
    pub bounds: Option<[[f32; 3]; 2]>,
}

/// One line of the file.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Record {
    pub snapshot: String,
    pub shader: String,
    pub reason: Reason,
    pub programs: Vec<ProgramId>,
    #[serde(flatten)]
    pub detail: Box<Detail>,
    pub parts: u64,
    pub draws: u64,
    pub triangles: u64,
    pub samples: Vec<Sample>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<[[f32; 3]; 2]>,
}

type RecordKey = (String, Vec<String>, Reason);

/// The session's records.
pub struct Log {
    snapshot: String,
    records: BTreeMap<RecordKey, Record>,
    /// Parts, draws and triangles past [`MAX_RECORDS`], and their records.
    more: (u64, u64, u64, usize),
    started: std::time::SystemTime,
    /// Parts and triangles drawn by the title's programs, for the summary.
    pub drawn: (u64, u64),
}

impl Log {
    /// A session's log for the pack snapshot `snapshot` (its folder's name).
    pub fn new(snapshot: &str) -> Log {
        Log { snapshot: snapshot.to_owned(), records: BTreeMap::new(), more: (0, 0, 0, 0), started: std::time::SystemTime::now(), drawn: (0, 0) }
    }

    /// Counts a part drawn by the title's programs.
    pub fn drawn(&mut self, use_: &Use) {
        self.drawn.0 += 1;
        self.drawn.1 += use_.triangles * use_.draws;
    }

    /// Counts a part `fallback` keeps from the title's programs.
    pub fn add(&mut self, fallback: &Fallback, use_: Use) {
        let key = (fallback.shader.clone(), fallback.programs.iter().map(|p| format!("{}:{}", p.key, p.program)).collect(), fallback.reason);
        if !self.records.contains_key(&key) && self.records.len() >= MAX_RECORDS {
            self.more.0 += 1;
            self.more.1 += use_.draws;
            self.more.2 += use_.triangles * use_.draws;
            return;
        }
        let snapshot = self.snapshot.clone();
        let record = self.records.entry(key).or_insert_with(|| Record {
            snapshot,
            shader: fallback.shader.clone(),
            reason: fallback.reason,
            programs: fallback.programs.clone(),
            detail: fallback.detail.clone(),
            parts: 0,
            draws: 0,
            triangles: 0,
            samples: Vec::new(),
            bounds: None,
        });
        record.parts += 1;
        record.draws += use_.draws;
        record.triangles += use_.triangles * use_.draws;
        for sample in use_.samples {
            if record.samples.len() < MAX_SAMPLES {
                record.samples.push(sample);
            }
        }
        record.bounds = union(record.bounds, use_.bounds);
    }

    /// The records so far.
    #[cfg(test)]
    pub fn records(&self) -> impl Iterator<Item = &Record> {
        self.records.values()
    }

    /// Parts and triangles kept from the title's programs.
    pub fn fallen(&self) -> (u64, u64) {
        // A slow or noted pair is drawn by the title's programs all the same.
        let (parts, triangles) = self.records.values().filter(|r| !r.reason.drawn()).fold((0, 0), |(p, t), r| (p + r.parts, t + r.triangles));
        (parts + self.more.0, triangles + self.more.2)
    }

    /// One line: title against WGSL parts and triangles, and the records.
    pub fn summary(&self) -> String {
        let (parts, triangles) = self.fallen();
        format!(
            "title {} parts ({:.1} M triangles), fallback {parts} parts ({:.1} M triangles) in {} records{}",
            self.drawn.0,
            self.drawn.1 as f64 / 1e6,
            triangles as f64 / 1e6,
            self.records.len(),
            if self.more.0 > 0 { format!(" (+{} parts past the cap)", self.more.0) } else { String::new() }
        )
    }

    /// The file this session writes, under `cache`.
    pub fn path(&self, cache: &Path) -> PathBuf {
        let seconds = self.started.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        cache.join("title-fallbacks").join(format!("{}-{}.jsonl", self.snapshot, stamp(seconds)))
    }

    /// Writes every record (and a last line of the overflow, where there
    /// is one) to the session's file, replacing what it held.
    pub fn write(&self, cache: &Path) -> Result<PathBuf, String> {
        let path = self.path(cache);
        vg_content::ensure_outside_repo(&path).map_err(|e| e.to_string())?;
        let mut text = String::new();
        for record in self.records.values() {
            text.push_str(&serde_json::to_string(record).map_err(|e| e.to_string())?);
            text.push('\n');
        }
        if self.more.0 > 0 {
            let (parts, draws, triangles, _) = self.more;
            text.push_str(&serde_json::json!({ "snapshot": self.snapshot, "more": { "parts": parts, "draws": draws, "triangles": triangles } }).to_string());
            text.push('\n');
        }
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(path)
    }
}

/// A pair by its programs' (key, native program): mesh, pixel.
pub type HungPair = ((u64, u32), (u64, u32));

/// The pairs that did not finish on the GPU with a snapshot, from its
/// hung file (`hung_path`): a line each, `<mesh key>:<program> <pixel
/// key>:<program> <mesh name> <pixel name>`. Both `title-render` and the
/// window add to it and refuse what it lists ([`Hung::refuses`]).
#[derive(Debug, Default)]
pub struct Hung {
    pairs: std::collections::HashSet<HungPair>,
}

impl Hung {
    /// The hung file at `path` (empty where there is none).
    pub fn read(path: &Path) -> Hung {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        Hung { pairs: text.lines().filter_map(parse_hung).collect() }
    }

    /// Why `pair` is refused, if it is: listed itself, or its mesh program
    /// listed with another pixel program (both hung pairs measured so far
    /// hung in the mesh program: the trunk's with the camera fed zeros, so
    /// nothing reached its pixel program; the foliage one with two pixel
    /// programs).
    pub fn refuses(&self, pair: HungPair) -> Option<&'static str> {
        if self.pairs.contains(&pair) {
            return Some("did not finish on the GPU in an earlier run (the snapshot's hung list)");
        }
        self.pairs.iter().any(|h| h.0 == pair.0).then_some("its mesh program did not finish on the GPU with another pixel program in an earlier run")
    }
}

/// Programs whose draws are wrong under the emulation, found by
/// comparing pictures (a bisect against the WGSL view) or by a capture:
/// the snapshot's file `<snapshot>-wrong.txt` beside its hung file, a line
/// each, the program's name and then why. A pair with either program
/// listed is refused and logged as `mismatch` with that note (a pixel
/// program is listed where its mesh program also draws pairs that are
/// right, as `MS_VS_TransformD` does).
#[derive(Debug, Default)]
pub struct Wrong {
    notes: std::collections::HashMap<String, String>,
}

impl Wrong {
    /// The snapshot's file (empty where there is none).
    pub fn read(cache: &Path, snapshot: &str) -> Wrong {
        let text = std::fs::read_to_string(cache.join("title-fallbacks").join(format!("{snapshot}-wrong.txt"))).unwrap_or_default();
        let notes = text.lines().filter_map(|l| l.split_once(' ')).map(|(name, why)| (bare(name).to_owned(), why.trim().to_owned())).collect();
        Wrong { notes }
    }

    /// Why a program named `name` is refused, if it is (the shader
    /// file's names and the lab's differ by a `_Wrapped` ending).
    pub fn refuses(&self, name: &str) -> Option<&str> {
        self.notes.get(bare(name)).map(String::as_str)
    }

    /// Why the pair of programs named `mesh` and `pixel` is refused, if
    /// it is.
    pub fn refuses_pair(&self, mesh: &str, pixel: &str) -> Option<&str> {
        self.refuses(mesh).or_else(|| self.refuses(pixel))
    }
}

/// A program's name without the lab's `_Wrapped` ending.
fn bare(name: &str) -> &str {
    name.strip_suffix("_Wrapped").unwrap_or(name)
}

/// The hung file of snapshot `snapshot` under `cache`.
pub fn hung_path(cache: &Path, snapshot: &str) -> PathBuf {
    cache.join("title-fallbacks").join(format!("{snapshot}-hung.txt"))
}

/// Adds `pair` (its programs' names) to the snapshot's hung file.
pub fn add_hung(cache: &Path, snapshot: &str, pair: HungPair, names: [&str; 2]) {
    let path = hung_path(cache, snapshot);
    let line = format!("{:016x}:{} {:016x}:{} {} {}\n", pair.0.0, pair.0.1, pair.1.0, pair.1.1, names[0], names[1]);
    let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::OpenOptions::new().create(true).append(true).open(&path)).and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
    if let Err(e) = written {
        eprintln!("title: {}: {e}", path.display());
    }
}

fn parse_hung(line: &str) -> Option<HungPair> {
    let program = |word: &str| -> Option<(u64, u32)> {
        let (key, number) = word.split_once(':')?;
        Some((u64::from_str_radix(key, 16).ok()?, number.parse().ok()?))
    };
    let mut words = line.split_whitespace();
    Some((program(words.next()?)?, program(words.next()?)?))
}

/// The box about both.
fn union(a: Option<[[f32; 3]; 2]>, b: Option<[[f32; 3]; 2]>) -> Option<[[f32; 3]; 2]> {
    match (a, b) {
        (Some(a), Some(b)) => Some([std::array::from_fn(|i| a[0][i].min(b[0][i])), std::array::from_fn(|i| a[1][i].max(b[1][i]))]),
        (a, b) => a.or(b),
    }
}

/// `YYYYMMDD-HHMMSS` (UTC) of seconds since 1970.
fn stamp(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    // Days to a civil date (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}-{:02}{:02}{:02}", rest / 3600, rest / 60 % 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fallback(shader: &str, reason: Reason) -> Fallback {
        Fallback { shader: shader.into(), reason, programs: vec![ProgramId::new("PS_x", 0xab, 0, "Ps")], detail: Box::default() }
    }

    fn use_at(x: f32, samples: usize) -> Use {
        Use { triangles: 10, draws: 2, samples: (0..samples).map(|n| Sample { archetype: "a".into(), placement: Some(n as u32), position: [x, 0.0, 0.0] }).collect(), bounds: Some([[x, 0.0, 0.0], [x + 1.0, 1.0, 1.0]]) }
    }

    #[test]
    fn records_are_counted_once_per_shader_programs_and_reason() {
        let mut log = Log::new("snap");
        log.add(&fallback("standard", Reason::Untranslated), use_at(0.0, 4));
        log.add(&fallback("standard", Reason::Untranslated), use_at(5.0, 4));
        log.add(&fallback("standard", Reason::Flagged), use_at(1.0, 1));
        let records: Vec<&Record> = log.records().collect();
        assert_eq!(records.len(), 2);
        let first = records.iter().find(|r| r.reason == Reason::Untranslated).unwrap();
        assert_eq!((first.parts, first.draws, first.triangles), (2, 4, 40));
        assert_eq!(first.samples.len(), MAX_SAMPLES);
        assert_eq!(first.bounds, Some([[0.0, 0.0, 0.0], [6.0, 1.0, 1.0]]));
        assert_eq!(log.fallen(), (3, 60));
    }

    #[test]
    fn past_the_cap_parts_go_to_the_summary() {
        let mut log = Log::new("snap");
        for n in 0..MAX_RECORDS + 3 {
            log.add(&fallback(&format!("s{n}"), Reason::NoPair), use_at(0.0, 0));
        }
        assert_eq!(log.records().count(), MAX_RECORDS);
        assert!(log.summary().contains("+3 parts past the cap"));
        let line = serde_json::to_string(log.records().next().unwrap()).unwrap();
        assert!(line.contains("\"reason\":\"no-pair\"") && line.contains("\"key\":\"00000000000000ab\""));
    }

    #[test]
    fn a_hung_pair_reads_back() {
        assert_eq!(parse_hung("00000000000000ab:0 00000000000000cd:1 MS_a PS_b"), Some(((0xab, 0), (0xcd, 1))));
        assert!(parse_hung("nonsense").is_none());
        let folder = tempfile::tempdir().unwrap();
        for (pair, names) in [(((1, 0), (2, 0)), ["MS_m", "PS_p"]), (((1, 0), (3, 0)), ["MS_m", "PS_q"]), (((4, 0), (5, 0)), ["MS_n", "PS_r"])] {
            add_hung(folder.path(), "snap", pair, names);
        }
        let hung = Hung::read(&hung_path(folder.path(), "snap"));
        assert!(hung.refuses(((1, 0), (9, 0))).is_some());
        assert!(hung.refuses(((4, 0), (5, 0))).is_some());
        assert!(hung.refuses(((6, 0), (5, 0))).is_none());
    }

    #[test]
    fn a_wrong_program_refuses_its_pairs() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path().join("title-fallbacks");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("snap-wrong.txt"), "MS_a_Wrapped fans\nPS_b strays\n").unwrap();
        let wrong = Wrong::read(folder.path(), "snap");
        assert_eq!(wrong.refuses_pair("MS_a", "PS_x"), Some("fans"));
        assert_eq!(wrong.refuses_pair("MS_y", "PS_b_Wrapped"), Some("strays"));
        assert_eq!(wrong.refuses_pair("MS_y", "PS_x"), None);
    }

    #[test]
    fn the_stamp_is_a_utc_date_and_time() {
        assert_eq!(stamp(0), "19700101-000000");
        assert_eq!(stamp(951_782_400 + 3661), "20000229-010101");
    }
}
