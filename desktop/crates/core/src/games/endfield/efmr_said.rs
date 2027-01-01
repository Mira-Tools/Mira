//! What EFMR says in English about performances, packs of voices and the login, in the words of this program. Its log has
//! the same sentences, so they stay English there. One about a performance that is not known stays as it is.

/// Sentences by their words in the texts. A name can follow a sentence. The first that fits counts.
type Sentences = &'static [(&'static str, &'static [&'static str])];

/// Below `desktop.efmr.motion.said`.
const MOVEMENTS: Sentences = &[
    ("noCharacter", &["no character in the world"]),
    ("unsupported", &["not available in this version of the game"]),
    (
        "noMotion",
        &["no motion files", "no motion and no camera in the files", "no motion in the file", "no camera in the file", "empty motion file"],
    ),
    ("skeleton", &["character has", "character bones out of order", "unexpected axes of the character", "legs without length"]),
    ("notMotion", &["not a VMD motion file", "not an EFMR motion file"]),
    ("newer", &["motion file of another version"]),
    ("tooLarge", &["motion file too large", "model file too large"]),
    ("notFound", &["motion file not found", "model file not found"]),
    ("unreadable", &["motion file could not be read", "model file could not be read"]),
    (
        "broken",
        &[
            "truncated motion file",
            "truncated bone motion",
            "too many",
            "unnamed track in the motion file",
            "malformed",
            "invalid",
            "expression named twice in the motion file",
            "trailing data in the motion file",
        ],
    ),
];

/// Below `desktop.efmr.packs.problems`.
const PACKS: Sentences = &[
    ("unplayable", &["none of the entries can be used"]),
    ("missing", &["not found"]),
    ("noManifest", &["no manifest.json"]),
    ("badManifest", &["manifest.json", "no id, name or version"]),
    ("otherKind", &["no voice package"]),
    ("newer", &["written for another version"]),
    ("empty", &["no entries"]),
];

/// Below `desktop.efmr.login.problems`.
const LOGIN: Sentences = &[
    ("noModel", &["no such character", "no model for menus", "the game has no entity for it", "no usable model"]),
    ("slow", &["load took too long", "its motions took too long"]),
    ("noMotion", &["none of its motions", "no motions in its controller", "no animation configuration", "no animator controller"]),
    ("unreadable", &["load failed", "its motions cannot be read", "its motions could not be loaded"]),
    ("noAdministrator", &["no administrator on this title screen"]),
];

fn known(text: &str, all: Sentences) -> Option<&'static str> {
    let fits = |known: &str| text.strip_prefix(known).is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', ':']));
    all.iter().find(|(_, sentences)| sentences.iter().any(|known| fits(known))).map(|(key, _)| *key)
}

/// Why a pack of voices cannot be used.
pub fn voices(text: &str) -> String {
    t!(format!("desktop.efmr.packs.problems.{}", known(text, PACKS).unwrap_or("other")))
}

/// Why somebody else does not show at the login.
pub fn login(text: &str) -> String {
    t!(format!("desktop.efmr.login.problems.{}", known(text, LOGIN).unwrap_or("other")))
}

/// Why a work did not play. The name of a file comes first when it is about one.
pub fn movement(text: &str) -> String {
    let said = |text| known(text, MOVEMENTS).map(|key| t!(format!("desktop.efmr.motion.said.{key}")));
    let about_file = || {
        let (file, rest) = text.split_once(": ")?;
        Some(t!("desktop.efmr.motion.said.file", file = file, text = said(rest)?))
    };
    said(text).or_else(about_file).unwrap_or_else(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_are_known_with_and_without_a_file() {
        assert_eq!(movement("no character in the world"), "场景里没有可以跳的角色");
        assert_eq!(movement("b.vmd: truncated motion file"), "b.vmd：文件不完整或已损坏");
        assert_eq!(movement("character has no bone pelvis"), "这个角色的骨骼不能用来播放");
        assert_eq!(movement("x.vmd: something new"), "x.vmd: something new");
        for (sentence, expected) in [("manifest.json cannot be read", "语音清单有误，请联系作者"), ("something new", "EFMR 无法使用这个语音包")] {
            assert_eq!(voices(sentence), expected);
        }
        assert_eq!(login("its motions took too long to load"), "载入角色的时间太长");
        assert_eq!(login("something new"), "这次没能换上，登录画面仍是管理员");
    }
}
