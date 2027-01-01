//! What the engine says in English about movements, in the words of this program. The library that reads motions is
//! the one SPF has, so most of its sentences have their words there.

use crate::{games::pak::spf::said as spf, i18n};

/// The sentences of the engine's own, by what they begin with.
const SENTENCES: &[(&str, &[&str])] = &[
    ("nobody", &["no character whose skeleton is known", "the skeleton of the character is not known yet"]),
    ("gone", &["the character is gone", "nobody left to dance"]),
    (
        "rig",
        &[
            "the vertices have another form",
            "the mesh has no usable size",
            "a section uses more bones",
            "too few bones",
            "character bones out of order",
            "character has no bone",
            "motion skeleton lacks",
            "legs without length",
            "unexpected axes",
            "twist bone driven twice",
        ],
    ),
    ("media", &["Media Foundation is"]),
];

fn known(text: &str) -> Option<&'static str> {
    let is_it = |(_, sentences): &&(&str, &[&str])| sentences.iter().any(|sentence| text.starts_with(sentence));
    SENTENCES.iter().find(is_it).map(|(key, _)| *key)
}

/// Why a work does not play. One that is not known stays as it is.
pub fn movement(text: &str) -> String {
    known(text).map_or_else(|| spf::movement(text), |key| t!(format!("desktop.engine.said.{key}")))
}

/// What kind of reason it is, without the name of a work or a file.
pub fn movement_kind(text: &str) -> &'static str {
    known(text).unwrap_or("other")
}

/// Why sections for a mesh were left alone although it seems to be in the game.
pub fn doubt(word: &str) -> String {
    let key = format!("desktop.engine.matches.doubts.{word}");
    if i18n::exists(&key) { t!(key) } else { t!("desktop.engine.matches.doubts.other", word = word) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_the_engine_gives_for_a_reason_has_words() {
        for (key, sentences) in SENTENCES {
            for sentence in *sentences {
                assert_eq!(movement(sentence), t!(format!("desktop.engine.said.{key}")));
            }
        }
        // A file goes before the sentence of the library.
        let named = movement("dance.vmd: not a VMD motion file");
        assert!(named.contains("dance.vmd") && !named.contains("not a"), "{named}");
        for word in ["few_segments", "ambiguous", "bones", "bones_unusable", "bones_unread", "shape_keys", "shape_keys_unseen", "off"] {
            assert!(!doubt(word).contains(word), "{word}");
        }
        assert!(doubt("brand_new").contains("brand_new"));
    }
}
