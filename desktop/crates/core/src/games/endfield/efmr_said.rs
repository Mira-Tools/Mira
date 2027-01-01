//! What EFMR says in English about performances, in the words of this program. Its log has the same sentences, so they
//! stay English there. One that is not known stays as it is.

/// The sentences by their words below `desktop.efmr.motion.said`. A name can follow a sentence. The first that fits
/// counts.
const MOVEMENTS: &[(&str, &[&str])] = &[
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

fn known(text: &str) -> Option<String> {
    let fits = |known: &str| text.strip_prefix(known).is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', ':']));
    let (key, _) = MOVEMENTS.iter().find(|(_, sentences)| sentences.iter().any(|known| fits(known)))?;
    Some(t!(format!("desktop.efmr.motion.said.{key}")))
}

/// Why a work did not play. The name of a file comes first when it is about one.
pub fn movement(text: &str) -> String {
    let about_file = || {
        let (file, rest) = text.split_once(": ")?;
        Some(t!("desktop.efmr.motion.said.file", file = file, text = known(rest)?))
    };
    known(text).or_else(about_file).unwrap_or_else(|| text.to_owned())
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
    }
}
