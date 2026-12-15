//! The roles the shader lab gives a program's bindings (`roles` in its
//! `meta.jsonl`, from `meta_version` 2): what the program does with each
//! buffer, found from its data flow, so a batched placement's records and
//! instance list are known whatever registers a program puts them at.
//! Packs before version 2 carry none, and their bindings are recognised
//! by register (`emulate.rs`).

/// The `meta_version` from which a program's line carries its roles.
pub const ROLES_VERSION: u32 = 2;

/// The record layout this path writes (`camera::placement_record`): words
/// `4k..4k+3` the turn's column `k` and the position on axis `k`.
pub const TURN_COLUMNS: &str = "turn_columns_translation_w";

/// Bytes of one placement record.
pub const RECORD_BYTES: u32 = 64;

/// What a binding is, as the lab finds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Words whose low bits index placement records (the batch's culled list).
    InstanceList,
    /// This frame's placement records.
    RecordsCurrent,
    /// The last frame's placement records (for motion).
    RecordsPrevious,
    /// One placement's two matrices, this frame's and the last's.
    SinglePlacementPair,
    SkinFirstMatrixList,
    SkinRecord,
    BonePalette,
    /// The program's own constant tables (`code.pack`, from `meta_version` 3).
    CodeWords,
    /// Anything else, or a binding the data flow did not settle.
    #[serde(other)]
    Other,
}

/// A binding named by its group and number (the translation's own).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub struct BindingRef {
    pub group: u32,
    pub binding: u32,
}

/// A range of bits the program reads from an instance list's word.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct BitField {
    pub name: String,
    pub shift: u32,
    pub width: u32,
}

/// One binding's role, with what the lab states for that role.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Role {
    pub group: u32,
    pub binding: u32,
    pub role: Kind,
    /// An instance list's record buffers (this frame's first), or a skin
    /// list's bone palette.
    #[serde(default)]
    pub indexes: Vec<BindingRef>,
    /// Bytes per index of a list.
    #[serde(default)]
    pub multiplier: Option<u32>,
    #[serde(default)]
    pub fields: Vec<BitField>,
    /// Bytes per record.
    #[serde(default)]
    pub stride: Option<u32>,
    /// How a record's words make its placement ([`TURN_COLUMNS`], or
    /// `unknown`).
    #[serde(default)]
    pub layout: Option<String>,
    /// Why a binding that looks like a placement buffer was left `other`.
    #[serde(default)]
    pub ambiguous: Option<String>,
}

impl Role {
    /// Whether these are placement records laid out as this path writes them.
    pub fn records_as_written(&self) -> bool {
        self.stride == Some(RECORD_BYTES) && self.layout.as_deref() == Some(TURN_COLUMNS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_are_read_with_their_details() {
        let text = r#"[{"group":0,"binding":0,"role":"other"},
            {"group":0,"binding":8,"role":"instance_list","indexes":[{"group":0,"binding":9},{"group":0,"binding":10}],"multiplier":64,"fields":[{"name":"record","shift":0,"width":16},{"name":"crossfade","shift":16,"width":8}]},
            {"group":0,"binding":9,"role":"records_current","stride":64,"layout":"turn_columns_translation_w"},
            {"group":0,"binding":10,"role":"records_previous","stride":64,"layout":"unknown"},
            {"group":0,"binding":11,"role":"other","ambiguous":"two record reads"},
            {"group":0,"binding":12,"role":"a_role_from_later"}]"#;
        let roles: Vec<Role> = serde_json::from_str(text).unwrap();
        assert_eq!(roles[1].role, Kind::InstanceList);
        assert_eq!(roles[1].indexes, vec![BindingRef { group: 0, binding: 9 }, BindingRef { group: 0, binding: 10 }]);
        assert_eq!((roles[1].multiplier, roles[1].fields[1].shift), (Some(64), 16));
        assert!(roles[2].records_as_written());
        assert!(!roles[3].records_as_written());
        assert_eq!(roles[4].ambiguous.as_deref(), Some("two record reads"));
        assert_eq!(roles[5].role, Kind::Other);
    }
}
