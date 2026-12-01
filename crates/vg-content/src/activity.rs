//! What a scenario point is for: an activity group, told from the name
//! of its scenario type where the dictionary of names (`names.rs`)
//! holds it, by plain English keywords.
//!
//! The plain XML defines no grouping of scenario types (no task or type
//! info file names them; a manager of dynamic scenarios lists a few
//! types under lists such as rest or fallback scenarios). Where a type's
//! name says nothing the keywords know, the names of the lists an XML
//! payload puts it in are asked too; that is shown as where it is
//! defined. A type the dictionary does not name stays unnamed: most of
//! them, since the types' names are not in the plain payloads.

use crate::names::Names;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Group {
    Idle,
    Sit,
    Lean,
    Sleep,
    Consume,
    Phone,
    Work,
    Shop,
    Music,
    Exercise,
    Guard,
    Vehicle,
    Animal,
    /// Named, but no keyword applies.
    Other,
    /// The dictionary does not name the type.
    Unnamed,
}

impl Group {
    pub const ALL: [Group; 15] = [
        Group::Idle,
        Group::Sit,
        Group::Lean,
        Group::Sleep,
        Group::Consume,
        Group::Phone,
        Group::Work,
        Group::Shop,
        Group::Music,
        Group::Exercise,
        Group::Guard,
        Group::Vehicle,
        Group::Animal,
        Group::Other,
        Group::Unnamed,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Group::Idle => "Idle or stand",
            Group::Sit => "Sit",
            Group::Lean => "Lean",
            Group::Sleep => "Sleep or lie",
            Group::Consume => "Smoke, drink or eat",
            Group::Phone => "Phone",
            Group::Work => "Work or labour",
            Group::Shop => "Shop or vend",
            Group::Music => "Music or dance",
            Group::Exercise => "Exercise",
            Group::Guard => "Guard or police",
            Group::Vehicle => "Vehicle or parking",
            Group::Animal => "Animal",
            Group::Other => "Other (named)",
            Group::Unnamed => "Unnamed",
        }
    }

    /// A short name, for the self-test's steps.
    pub fn short(self) -> &'static str {
        match self {
            Group::Idle => "idle",
            Group::Sit => "sit",
            Group::Lean => "lean",
            Group::Sleep => "sleep",
            Group::Consume => "consume",
            Group::Phone => "phone",
            Group::Work => "work",
            Group::Shop => "shop",
            Group::Music => "music",
            Group::Exercise => "exercise",
            Group::Guard => "guard",
            Group::Vehicle => "vehicle",
            Group::Animal => "animal",
            Group::Other => "other",
            Group::Unnamed => "unnamed",
        }
    }

    /// Its colour (linear RGB, opaque); an unnamed point takes one of
    /// [`unnamed_shade`]'s instead.
    pub fn colour(self) -> [f32; 4] {
        let [r, g, b] = match self {
            Group::Idle => [0.15, 0.55, 1.0],
            Group::Sit => [0.1, 0.9, 0.3],
            Group::Lean => [0.0, 0.85, 0.85],
            Group::Sleep => [0.55, 0.35, 1.0],
            Group::Consume => [1.0, 0.55, 0.1],
            Group::Phone => [1.0, 1.0, 0.2],
            Group::Work => [0.75, 0.45, 0.2],
            Group::Shop => [1.0, 0.3, 0.55],
            Group::Music => [0.95, 0.2, 0.95],
            Group::Exercise => [0.6, 1.0, 0.1],
            Group::Guard => [0.1, 0.2, 0.9],
            Group::Vehicle => [0.9, 0.9, 0.9],
            Group::Animal => [0.55, 0.75, 0.35],
            Group::Other => [1.0, 0.1, 0.1],
            Group::Unnamed => [0.45, 0.45, 0.5],
        };
        [r, g, b, 1.0]
    }
}

/// Shades an unnamed point takes by its type's hash: points of one
/// type share a shade (so a type can be followed by eye), many types
/// share each.
pub const UNNAMED_SHADES: usize = 8;

/// The shade number of an unnamed type.
pub fn unnamed_shade(scenario: u32) -> usize {
    (scenario.wrapping_mul(0x9e37_79b9) >> 29) as usize % UNNAMED_SHADES
}

/// The colour of an unnamed shade: greys tinted toward a hue each, all
/// duller than any group's.
pub fn shade_colour(n: usize) -> [f32; 4] {
    let hue = n as f32 / UNNAMED_SHADES as f32 * std::f32::consts::TAU;
    let tint = |phase: f32| 0.42 + 0.16 * (hue + phase).cos();
    [tint(0.0), tint(2.094), tint(4.189), 1.0]
}

/// The groups' keywords, asked in this order: the more particular first
/// (a type that stands and smokes is a smoker).
const RULES: &[(Group, &[&str])] = &[
    (Group::Animal, &["animal", "dog", "cat", "bird", "pigeon", "seagull", "gull", "crow", "horse", "deer", "chicken", "hen", "cow", "pig", "gator", "alligator", "fish", "boar", "coyote", "rat", "perch", "flock"]),
    (Group::Guard, &["guard", "police", "cop", "security", "patrol", "bouncer", "soldier", "sheriff", "sentry", "lookout", "weapon"]),
    (Group::Vehicle, &["vehicle", "car", "park", "parking", "parked", "drive", "driver", "bike", "bicycle", "boat", "taxi", "truck", "bus", "motorbike"]),
    (Group::Music, &["music", "dance", "dancing", "guitar", "drum", "sing", "busk", "busker", "dj", "band", "piano", "musician"]),
    (Group::Exercise, &["exercise", "jog", "jogging", "gym", "yoga", "pushup", "pullup", "situp", "muscle", "workout", "stretch", "weights", "swim"]),
    (Group::Phone, &["phone", "mobile", "cellphone", "call", "texting", "selfie"]),
    (Group::Consume, &["smoke", "smoking", "smoker", "cigar", "cigarette", "joint", "drink", "drinking", "beer", "coffee", "tea", "eat", "eating", "food", "bbq", "grill", "snack", "drunk", "wine", "cocktail"]),
    (Group::Shop, &["shop", "vend", "vending", "atm", "buy", "store", "cashier", "till", "market", "stall", "vendor", "customer", "kiosk", "sell"]),
    (Group::Work, &["work", "worker", "labour", "labor", "clipboard", "hammer", "sweep", "broom", "clean", "cleaner", "mop", "weld", "drill", "dig", "shovel", "garden", "gardener", "rake", "leaf", "leafblower", "build", "construct", "construction", "repair", "mechanic", "janitor", "maid", "staff", "wash", "paint", "carry", "fishing", "farm", "farmer", "host", "waiter", "bartender", "chef", "cook"]),
    (Group::Sleep, &["sleep", "sleeping", "lie", "lying", "lay", "bed", "nap", "rest", "sunbathe", "tan"]),
    (Group::Sit, &["sit", "sitting", "seat", "seated", "bench", "chair", "sofa", "couch", "stool", "squat"]),
    (Group::Lean, &["lean", "leaning", "railing"]),
    (Group::Idle, &["stand", "standing", "idle", "wait", "waiting", "loiter", "hang", "hangout", "impatient", "watch", "chat", "talk", "gather", "crowd"]),
];

/// Every keyword of the groups, in their order: the head words scenario
/// names are composed from (`compose.rs`).
pub fn keywords() -> Vec<&'static str> {
    RULES.iter().flat_map(|(_, words)| words.iter().copied()).collect()
}

/// The words of a name in lower case: split at anything not a letter
/// and where a capital follows a small letter.
pub fn words(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut last_lower = false;
    for c in name.chars() {
        let starts = c.is_ascii_uppercase() && last_lower;
        if (!c.is_ascii_alphabetic() || starts) && !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
        if c.is_ascii_alphabetic() {
            word.push(c.to_ascii_lowercase());
        }
        last_lower = c.is_ascii_lowercase();
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// Whether a word is the keyword: the same, or a plural of it.
fn is(word: &str, keyword: &str) -> bool {
    word == keyword || word.strip_suffix('s').is_some_and(|w| w == keyword) || word.strip_suffix("es").is_some_and(|w| w == keyword)
}

/// The group a name's keywords give, and the keyword.
pub fn of_name(name: &str) -> Option<(Group, &'static str)> {
    let words = words(name);
    RULES
        .iter()
        .find_map(|(group, keywords)| keywords.iter().find(|k| words.iter().any(|w| is(w, k))).map(|k| (*group, *k)))
}

/// How a type's group was told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum How {
    /// A keyword of its name.
    Name(&'static str),
    /// A keyword of the XML list or element it is defined in (named in
    /// words).
    Defined(&'static str, String),
    /// Not named, or named without a keyword: a keyword of the name of
    /// the scenario info file that defines it (`scenario_info.rs`).
    File(&'static str, String),
    /// Named, no keyword.
    NoKeyword,
    Unnamed,
}

/// A scenario type's group, how it was told, and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    pub group: Group,
    pub how: How,
    pub name: Option<String>,
}

/// The activity of the scenario type `scenario`.
pub fn of(scenario: u32, names: &Names) -> Activity {
    // The file that defines it, where its name says nothing.
    // (In lower case: the dictionary may keep it as `SiT`, which reads as
    // two words.)
    let file = names.scenario_file(scenario).and_then(|f| names.dictionary.lower(f)).map(str::to_ascii_lowercase);
    let by_file = |name: Option<String>| {
        file.as_ref().map(|f| {
            let (group, keyword) = of_name(f).unwrap_or((Group::Other, ""));
            Activity { group, how: How::File(keyword, f.clone()), name }
        })
    };
    let Some(name) = names.dictionary.lower(scenario) else {
        return by_file(None).unwrap_or(Activity { group: Group::Unnamed, how: How::Unnamed, name: None });
    };
    let name = Some(name.to_owned());
    if let Some((group, keyword)) = of_name(name.as_deref().unwrap_or("")) {
        return Activity { group, how: How::Name(keyword), name };
    }
    for r in names.references_to(scenario) {
        let around = [r.list, r.element].map(|h| names.dictionary.exact(h).unwrap_or(""));
        if let Some((group, keyword)) = around.iter().find_map(|a| of_name(a)) {
            return Activity { group, how: How::Defined(keyword, names.reference_text(r)), name };
        }
    }
    by_file(name.clone()).unwrap_or(Activity { group: Group::Other, how: How::NoKeyword, name })
}

impl Activity {
    /// How it was told, in words.
    pub fn how_text(&self) -> String {
        match &self.how {
            How::Name(k) => format!("its name says \"{k}\" (a keyword rule)"),
            How::Defined(k, at) => format!("listed in {at}, whose name says \"{k}\" (a keyword rule)"),
            How::File("", file) => format!("defined in the scenario info file {file}, whose name has no keyword"),
            How::File(k, file) => format!("defined in the scenario info file {file}, whose name says \"{k}\" (a keyword rule)"),
            How::NoKeyword => "named, but no keyword rule applies".into(),
            How::Unnamed => "the plain payloads do not name this type".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_without_a_telling_name_is_grouped_by_the_file_that_defines_it() {
        use crate::names::{Collector, Source};
        let mut c = Collector::default();
        for word in ["sit", "levdes"] {
            c.add(word, Source::Member);
        }
        let mut names = Names { dictionary: c.finish(), ..Names::default() };
        names.scenario_files = vec![(1, crate::schema::hash_lower("sit")), (2, crate::schema::hash_lower("levdes"))];
        assert_eq!(of(1, &names).group, Group::Sit);
        assert_eq!(of(2, &names).group, Group::Other);
        assert_eq!(of(3, &names).group, Group::Unnamed);
    }
    use crate::names::{Collector, Reference, Source};
    use crate::schema::{hash, hash_lower};

    #[test]
    fn words_split_at_case_and_marks() {
        assert_eq!(words("Made_UpSmoke02x"), ["made", "up", "smoke", "x"]);
        assert_eq!(words("DPS_Lean_Wall"), ["dps", "lean", "wall"]);
    }

    #[test]
    fn keywords_give_groups_the_particular_first() {
        assert_eq!(of_name("Stand_Smoke_Made_Up").map(|g| g.0), Some(Group::Consume));
        assert_eq!(of_name("MADE_UP_SIT_BENCH").map(|g| g.0), Some(Group::Sit));
        assert_eq!(of_name("made_up_lean_rail").map(|g| g.0), Some(Group::Lean));
        assert_eq!(of_name("stand").map(|g| g.0), Some(Group::Idle));
        assert_eq!(of_name("MadeUpGuardsPost").map(|g| g.0), Some(Group::Guard));
        assert_eq!(of_name("walk"), None);
        // A word that only starts like a keyword is not one.
        assert_eq!(of_name("standalone_cart").map(|g| g.0), None);
    }

    #[test]
    fn a_type_is_named_defined_or_unnamed() {
        let mut c = Collector::default();
        for n in ["made_up_sit_low", "Made_Up_Thing", "RestMadeUps", "walk"] {
            c.add(n, Source::Xml);
        }
        let mut names = Names { dictionary: c.finish(), ..Names::default() };
        names.references.push(Reference { named: hash_lower("Made_Up_Thing"), root: 1, element: 2, list: hash("RestMadeUps") });
        names.settle();
        assert_eq!(of(hash_lower("made_up_sit_low"), &names).group, Group::Sit);
        let defined = of(hash_lower("made_up_thing"), &names);
        assert_eq!(defined.group, Group::Sleep, "{defined:?}");
        assert!(matches!(defined.how, How::Defined("rest", _)));
        assert_eq!(of(hash_lower("walk"), &names).group, Group::Other);
        assert_eq!(of(12345, &names).group, Group::Unnamed);
        assert!(unnamed_shade(12345) < UNNAMED_SHADES);
    }
}
