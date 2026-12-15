//! What the title's programs can draw: the dump's shader file (each
//! material shader's programs), the lab's IR pack and its record of each
//! program, and for a material its G-buffer pair, or the [`Fallback`]
//! that says why there is none. Shared by `title-render` and the World
//! view's title path.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use vg_content::model::{CUTOUT_BUCKET, DECAL_BUCKET};

use vg_content::shaders::{Listed, Program, ShaderFile, ShaderPrograms};
use vg_game::shader_states::{BlendState, Declared};

use super::fallback::{Fallback, ProgramId, Reason};
use super::index;
use super::pack::Pack;
use super::pipeline::{PairKey, Refused};

/// A program the lab could not translate: its name, stage and the lab's
/// reason, verbatim.
#[derive(Debug, Clone)]
struct Untranslated {
    name: String,
    stage: String,
    reason: String,
}

/// The shader file's programs, the material shaders' lists, the pack and
/// what is found as it is asked.
pub struct Catalogue {
    file: ShaderFile,
    programs: Vec<Program>,
    by_hash: HashMap<u32, ShaderPrograms>,
    keys: HashMap<usize, Option<u64>>,
    /// Whether a pair's programs meet, as found.
    meets: HashMap<PairKey, bool>,
    pub pack: Pack,
    /// The snapshot's folder (a link followed) and its name, for reports.
    pub snapshot: PathBuf,
    pub snapshot_name: String,
    /// The lab's record file (`meta.jsonl`, else `index.jsonl`).
    meta: PathBuf,
    /// The programs the lab could not translate, by key (read once).
    untranslated: HashMap<(u64, u32), Untranslated>,
    /// The records of the programs of the pairs asked for.
    pub records: HashMap<(u64, u32), index::Program>,
}

impl Catalogue {
    /// Opens the dump's shader file and the snapshot `pack` (a folder
    /// holding `ir.pack` and `meta.jsonl` or `index.jsonl`).
    pub fn open(dump: &Path, pack: &Path) -> Result<Catalogue, String> {
        let path = dump.join("shaders.rpf");
        let file = ShaderFile::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let programs = file.programs();
        let by_hash = file.shader_programs(&programs);
        let snapshot = std::fs::canonicalize(pack).unwrap_or_else(|_| pack.to_path_buf());
        let snapshot_name = snapshot.file_name().map_or_else(|| "snapshot".to_owned(), |n| n.to_string_lossy().into_owned());
        let opened = Pack::open(&snapshot.join("ir.pack"))?;
        let meta = ["meta.jsonl", "index.jsonl"].iter().map(|f| snapshot.join(f)).find(|p| p.exists()).unwrap_or_else(|| snapshot.join("index.jsonl"));
        let untranslated = read_untranslated(&meta);
        Ok(Catalogue { file, programs, by_hash, keys: HashMap::new(), meets: HashMap::new(), pack: opened, snapshot, snapshot_name, meta, untranslated, records: HashMap::new() })
    }

    /// Records in the shader file, and material shaders described.
    pub fn sizes(&self) -> (usize, usize) {
        (self.programs.len(), self.by_hash.len())
    }

    fn key(&mut self, record: usize) -> Option<u64> {
        let (file, programs) = (&self.file, &self.programs);
        *self.keys.entry(record).or_insert_with(|| programs.get(record).and_then(|p| file.key(p).ok()))
    }

    /// The name of material shader `hash` (its hash in hex where no
    /// description gives it).
    pub fn shader_name(&self, hash: u32) -> String {
        self.by_hash.get(&hash).map_or_else(|| format!("{hash:08x}"), |s| s.name.clone())
    }

    /// The blend state `pair` is drawn with where it is a decal's: the one
    /// its G-buffer pass names, or the title code's decal state where it
    /// names none; where the passes are not read, the one its description
    /// declares, or the code's where it declares none.
    pub fn blend(&self, pair: &PairKey) -> Option<BlendState> {
        let described = self.by_hash.get(&pair.blend?)?;
        if let Some(named) = super::programs::gbuffer_blend(described) {
            return Some(named.unwrap_or(super::blend::CODE_DECAL));
        }
        match described.blend {
            Declared::Blend(state) => Some(state),
            Declared::None => Some(super::blend::CODE_DECAL),
            Declared::Unread => None,
        }
    }

    /// The G-buffer pair of shader `hash` for a material in draw bucket
    /// `bucket` (`vg_content::model`), or why there is none.
    pub fn pair(&mut self, hash: u32, bucket: u8) -> Result<PairKey, Fallback> {
        let cut_out = bucket == CUTOUT_BUCKET;
        let shader = self.shader_name(hash);
        let fall = |reason: Reason, programs: Vec<ProgramId>| Fallback { shader: shader.clone(), reason, programs, detail: Box::default() };
        let Some(described) = self.by_hash.get(&hash) else {
            return Err(fall(Reason::NoShader, Vec::new()));
        };
        // A decal is blended over the surfaces under it, by the blend
        // state its G-buffer pass names (or its shader declares) or,
        // naming none, the one the title's code sets; drawn without one it
        // would cover them whole.
        let pass_read = super::programs::gbuffer_blend(described).is_some();
        let blend = match (bucket == DECAL_BUCKET, described.blend) {
            (false, _) => None,
            (true, _) if pass_read => Some(hash),
            (true, Declared::Blend(_) | Declared::None) => Some(hash),
            (true, Declared::Unread) => {
                let mut fallback = fall(Reason::BlendUntraced, Vec::new());
                fallback.detail.error = Some("blend state not read (the description is laid out otherwise)".into());
                return Err(fallback);
            }
        };
        let Some((meshes, pixel)) = super::programs::gbuffer_pair(described, cut_out).map(|(m, p)| (m.into_iter().cloned().collect::<Vec<_>>(), p.clone())) else {
            return Err(fall(Reason::NoPair, Vec::new()));
        };
        let Some(pixel_key) = self.translated(&pixel) else {
            return Err(fall(Reason::Untranslated, vec![self.listed_id(&pixel)]));
        };
        let mut untranslated = None;
        for mesh in &meshes {
            let Some(mesh_key) = self.translated(mesh) else {
                untranslated.get_or_insert_with(|| self.listed_id(mesh));
                continue;
            };
            let pair = PairKey { mesh: (mesh_key, 0), pixel: (pixel_key, 0), blend };
            let pack = &self.pack;
            if *self.meets.entry(pair).or_insert_with(|| meets(pack, pair)) {
                return Ok(pair);
            }
        }
        let pixel_id = self.listed_id(&pixel);
        Err(match untranslated {
            Some(mesh) => fall(Reason::Untranslated, vec![mesh, pixel_id]),
            None => {
                let mut ids: Vec<ProgramId> = meshes.iter().map(|m| self.listed_id(m)).collect();
                ids.push(pixel_id);
                fall(Reason::PairingFailed, ids)
            }
        })
    }

    /// The key of a listed program that the pack holds.
    fn translated(&mut self, listed: &Listed) -> Option<u64> {
        self.key(listed.record).filter(|&k| self.pack.stage(k, 0).is_some())
    }

    /// A listed program's identity, with the lab's reason where it was not
    /// translated.
    fn listed_id(&mut self, listed: &Listed) -> ProgramId {
        let name = listed.name.clone().unwrap_or_default();
        let key = self.key(listed.record).unwrap_or(0);
        let failed = self.untranslated.get(&(key, 0));
        let stage = failed.map_or_else(|| stage_of_name(&name).to_owned(), |f| f.stage.clone());
        let mut id = ProgramId::new(failed.map_or(name.as_str(), |f| f.name.as_str()), key, 0, &stage);
        id.reason = match failed {
            Some(f) => Some(f.reason.clone()),
            None if self.pack.stage(key, 0).is_none() => Some("not in the pack nor in its record file".into()),
            None => None,
        };
        id
    }

    /// A pair's programs' identities, by their records.
    pub fn pair_ids(&self, pair: PairKey) -> Vec<ProgramId> {
        [pair.mesh, pair.pixel]
            .iter()
            .map(|&(key, program)| match self.records.get(&(key, program)) {
                Some(r) => ProgramId::new(&r.name, key, program, &r.stage),
                None => ProgramId::new("", key, program, ""),
            })
            .collect()
    }

    /// The fallback for a pair whose pipeline was refused.
    pub fn refused(&self, shader: &str, pair: PairKey, refused: &Refused) -> Fallback {
        Fallback { shader: shader.to_owned(), reason: refused.reason, programs: self.pair_ids(pair), detail: refused.detail.clone() }
    }

    /// Reads the records of the programs of `pairs`.
    pub fn read_records(&mut self, pairs: &HashSet<PairKey>) -> Result<(), String> {
        let keys: HashSet<u64> = pairs.iter().flat_map(|p| [p.mesh.0, p.pixel.0]).filter(|k| !self.records.keys().any(|(r, _)| r == k)).collect();
        if keys.is_empty() {
            return Ok(());
        }
        self.records.extend(index::read(&self.meta, &keys)?);
        Ok(())
    }

    /// The record file read.
    pub fn meta(&self) -> &Path {
        &self.meta
    }

    /// The names of the programs a material shader (by its name's hash)
    /// lists: its vertex and mesh programs, then its pixel programs.
    pub fn listed_names(&self, shader: u32) -> Option<(Vec<String>, Vec<String>)> {
        let listed = self.by_hash.get(&shader)?;
        let names = |l: &[vg_content::shaders::Listed]| l.iter().map(|p| p.name.clone().unwrap_or_default()).collect();
        Some((names(&listed.vertex), names(&listed.pixel)))
    }

    /// The name of the program of container `key` (empty if not known).
    pub fn program_name(&self, key: u64) -> String {
        self.keys.iter().find(|(_, k)| **k == Some(key)).and_then(|(r, _)| self.programs.get(*r)).and_then(|p| p.name.clone()).unwrap_or_default()
    }

    /// Whether a program of `pair` has one of `words` in its name.
    pub fn skipped(&self, pair: PairKey, words: &[String]) -> bool {
        let named = |key: u64| self.keys.iter().find(|(_, k)| **k == Some(key)).and_then(|(r, _)| self.programs.get(*r)).and_then(|p| p.name.as_deref()).unwrap_or("");
        let (mesh, pixel) = (named(pair.mesh.0), named(pair.pixel.0));
        words.iter().any(|w| mesh.contains(w.as_str()) || pixel.contains(w.as_str()))
    }
}

/// The stage a program's name says (`MS_`, `PS_`, ...), for a program the
/// lab has no record of.
fn stage_of_name(name: &str) -> &'static str {
    let bare = name.rsplit(':').next().unwrap_or(name);
    match bare.split('_').next().unwrap_or("") {
        "MS" | "MSR" | "MSNC" | "MST" => "Ms",
        "PS" | "TL" => "Ps",
        "VS" => "Vs",
        "CS" => "Cs",
        _ => "",
    }
}

/// The lab's records of the programs it could not translate (lines with
/// `"ok":false`).
fn read_untranslated(meta: &Path) -> HashMap<(u64, u32), Untranslated> {
    let Ok(text) = std::fs::read_to_string(meta) else {
        return HashMap::new();
    };
    text.lines()
        .filter(|line| line.contains("\"ok\":false"))
        .filter_map(|line| serde_json::from_str::<index::Program>(line).ok())
        .filter_map(|p| Some(((u64::from_str_radix(&p.key_hex, 16).ok()?, p.program), Untranslated { name: p.name, stage: p.stage, reason: p.reason })))
        .collect()
}

/// Whether the pair's programs meet (`interface::meet`).
fn meets(pack: &Pack, pair: PairKey) -> bool {
    let (mut mesh, pixel) = match (pack.module(pair.mesh.0, pair.mesh.1), pack.module(pair.pixel.0, pair.pixel.1)) {
        (Ok(mesh), Ok(pixel)) => (mesh, pixel),
        (mesh, pixel) => {
            let why = [mesh.err(), pixel.err()].into_iter().flatten().collect::<Vec<_>>().join("; ");
            eprintln!("title: {:016x} + {:016x} not read from the pack: {why}", pair.mesh.0, pair.pixel.0);
            return false;
        }
    };
    // Packs that name the signatures or the forms: the lab's linkers decide.
    let met = match super::linksem::link_pair(&mesh, &pixel) {
        Ok(Some(_)) => Ok(()),
        Err(why) => Err(why),
        Ok(None) if super::pipeline::lab_linked(&mesh, &pixel) => super::link::link(&mesh, &pixel).map(|_| ()),
        // Either older convention: the pipeline decides by the pixel
        // program's record.
        Ok(None) => super::interface::meet(&mut mesh, &pixel, super::interface::Halves::HighAt16).map(|_| ()),
    };
    match met {
        Ok(_) => true,
        Err(why) => {
            eprintln!("title: {:016x} + {:016x} do not meet: {why}", pair.mesh.0, pair.pixel.0);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stage_is_told_by_the_name() {
        assert_eq!(stage_of_name("MS_VS_TransformD_c5fd36bb_Wrapped"), "Ms");
        assert_eq!(stage_of_name("rtdirectionalshadows:CS_RTShadowTrace_0c84ea88"), "Cs");
        assert_eq!(stage_of_name("PS_DeferredTextured_c5fd36bb"), "Ps");
        assert_eq!(stage_of_name("odd"), "");
    }
}
