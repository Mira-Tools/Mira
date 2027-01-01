//! What SPF says in English, in the words of this program.
//!
//! SPF's log and its replies have the same sentences, so they stay English there. Several of them mean the same to
//! the player and share their words here. One that is not known stays as it is.

use crate::i18n;

/// The sentences about works and the characters that play them, by their words. A name can follow a sentence.
/// The first that fits counts.
const MOVEMENTS: &[(&str, &[&str])] = &[
    ("noMotion", &["no motion files", "no motion and no camera in the files", "set.ini names neither a motion nor a camera"]),
    ("noSetIni", &["set.ini cannot be read"]),
    ("offset", &["audio_offset is not a number of seconds"]),
    ("spacing", &["spacing is not a number of metres"]),
    ("scale", &["scale is not a number up to 5"]),
    ("notVmd", &["not a VMD motion file"]),
    ("brokenMotion", &["truncated motion file", "truncated bone motion"]),
    ("notFound", &["file not found"]),
    ("tooLarge", &["file too large"]),
    ("unreadable", &["file could not be opened", "file could not be read"]),
    ("notPmx", &["not a PMX model", "unknown PMX version"]),
    ("modelPose", &["model without legs of a usable length", "model faces an unexpected way"]),
    ("modelBones", &["model without"]),
    (
        "brokenModel",
        &[
            "truncated model file",
            "malformed model header",
            "model value out of range",
            "unknown vertex weights",
            "too many bones",
            "IK chain too long",
            "IK reference out of range",
            "bone reference out of range",
            "bones form a loop",
            "bones nested too deep",
        ],
    ),
    ("noCharacter", &["no character in the world"]),
    (
        "notReady",
        &["the character has no mesh", "the character's mesh is not in the world", "the character's place cannot be read"],
    ),
    (
        "skeleton",
        &[
            "the character's skeleton cannot be read",
            "the character's bones cannot be read",
            "the character's bind pose cannot be read",
            "the character has no bone",
            "the character does not stand as expected",
            "the leader has another skeleton",
            "character bones out of order",
            "standard skeleton order",
            "bone driven twice",
            "nothing drives the pelvis",
            "nothing drives a leg",
            "legs without length",
        ],
    ),
    (
        "noPose",
        &[
            "the game has no PoseableMeshComponent",
            "no component could be added to the character",
            "the leader takes no mesh",
            "the leader is gone",
            "the pose cannot be written",
            "the pose does not reach the character",
        ],
    ),
    ("noMedia", &["Windows has no media features installed"]),
    ("soundFormat", &["Windows cannot read this kind of file", "Windows has no decoder for this file", "Windows cannot go back in this file"]),
    ("unreadable", &["the file cannot be opened"]),
    ("silent", &["there is no sound in the file"]),
    ("brokenSound", &["the file broke off"]),
];
const MISSING: &str = " names a missing file";
/// The end of a show that needs no explanation.
const USUAL: [&str; 3] = ["finished", "stopped", "replaced"];

fn words(key: &str) -> String {
    t!(format!("desktop.spf.said.{key}"))
}

fn known_movement(text: &str) -> Option<String> {
    if let Some(key) = text.strip_suffix(MISSING).filter(|key| !key.contains(' ')) {
        return Some(t!("desktop.spf.said.missing", key = key));
    }
    let fits = |known: &str| text.strip_prefix(known).is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', ':']));
    MOVEMENTS.iter().find(|(_, sentences)| sentences.iter().any(|known| fits(known))).map(|(key, _)| words(key))
}

/// Why a work cannot be played or what goes wrong while it plays: `error` and `problem` of the movements.
pub fn movement(text: &str) -> String {
    if let Some(sound) = text.strip_prefix("music: ") {
        return t!("desktop.spf.said.music", text = movement(sound));
    }
    known_movement(text)
        // The name of the file comes first when it is about one of them.
        .or_else(|| {
            let (file, rest) = text.split_once(": ")?;
            Some(t!("desktop.spf.said.file", file = file, text = known_movement(rest)?))
        })
        .unwrap_or_else(|| text.to_owned())
}

/// Why a show ended or did not begin. Nothing when it played to its end or was stopped.
pub fn ending(reason: &str) -> Option<String> {
    if reason.is_empty() || USUAL.contains(&reason) {
        return None;
    }
    let known = format!("desktop.spf.motion.reasons.{reason}");
    Some(if i18n::exists(&known) { t!(known) } else { movement(reason) })
}

fn range(text: &str) -> Option<String> {
    let (text, key) = match text.strip_prefix("metres from ") {
        Some(rest) => (rest, "metres"),
        None => (text.strip_prefix("a number from ").or_else(|| text.strip_prefix("from ")).unwrap_or(text), "range"),
    };
    let (low, high) = text.split_once(" to ")?;
    let is_number = |text: &str| text.trim_end_matches('%').parse::<f64>().is_ok();
    (is_number(low) && is_number(high)).then(|| t!(format!("desktop.spf.said.{key}"), low = low, high = high))
}

/// What an entry has to be.
fn wanted(text: &str) -> Option<String> {
    match text {
        "a key, such as f7, or none" => return Some(words("aKey")),
        "a single key" => return Some(words("singleKey")),
        "two different buttons, such as l3+r3" => return Some(words("twoButtons")),
        _ => {}
    }
    if let Some(buttons) = text.strip_prefix("off or a button: ") {
        return Some(t!("desktop.spf.said.button", buttons = buttons));
    }
    let text = text.replace(", or ", ", ").replace(" or ", ", ");
    let option = |text: &str| if text.contains(' ') { range(text) } else { Some(text.to_owned()) };
    let mut options = text.split(", ").map(option).collect::<Option<Vec<_>>>()?;
    let last = options.pop()?;
    Some(if options.is_empty() { last } else { t!("desktop.spf.said.either", first = options.join("、"), last = last) })
}

fn known_setting(text: &str) -> Option<String> {
    if text == "larger than 64 KiB" {
        return Some(words("fileTooLarge"));
    }
    if let Some(section) = text.strip_prefix("unknown section ") {
        return Some(t!("desktop.spf.said.section", section = section.trim_matches(['[', ']'])));
    }
    let entry = text.strip_prefix("unknown entry ").map(|entry| entry.rsplit(' ').next().unwrap_or(entry));
    if let Some(key) = entry.or_else(|| text.strip_suffix(" is not a setting")) {
        return Some(t!("desktop.spf.said.entry", key = key));
    }
    if let Some((both, shared)) = text.split_once(" have the same ") {
        let (first, second) = both.split_once(" and ")?;
        return Some(match shared.split_once(", ") {
            Some((_, key)) => t!("desktop.spf.said.sameKey", first = first, second = second, key = key),
            None => t!("desktop.spf.said.sameButton", first = first, second = second),
        });
    }
    if let Some((key, value)) = text.split_once(" cannot be ") {
        return Some(t!("desktop.spf.said.cannotBe", key = key, value = value.trim_matches('"')));
    }
    let (key, wants) = text.split_once(" has to be ").or_else(|| text.split_once(" is "))?;
    Some(t!("desktop.spf.said.hasToBe", key = key, wanted = wanted(wants)?))
}

/// What is wrong with a settings file, with the line and the entry it is about.
pub fn setting(text: &str) -> String {
    let (line, rest) = match text.strip_prefix("line ").and_then(|text| text.split_once(": ")) {
        Some((line, rest)) if line.parse::<u32>().is_ok() => (Some(line), rest),
        _ => (None, text),
    };
    let rest = known_setting(rest).unwrap_or_else(|| rest.to_owned());
    line.map(|line| t!("desktop.spf.said.line", line = line, text = rest)).unwrap_or(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movements_are_told_in_the_words_of_this_program() {
        assert_eq!(movement("music names a missing file"), "set.ini 里 music 指定的文件不存在");
        assert_eq!(movement("月下: face2 names a missing file"), "月下：set.ini 里 face2 指定的文件不存在");
        assert_eq!(movement("dance.vmd: truncated bone motion"), "dance.vmd：动作文件不完整");
        assert_eq!(movement("music: Windows cannot read this kind of file (0xC00D36C4)"), "音乐：Windows 不支持这种音乐格式");
        assert_eq!(movement("the character has no bone Bip001-Spine"), "这个角色的骨架用不了这个动作");
        assert_eq!(movement("bone driven twice: Bip001"), "这个角色的骨架用不了这个动作");
        assert_eq!(movement("body.pmx: model without 左足,右足"), "body.pmx：模型缺少必需的骨骼");
        assert_eq!(movement("body.pmx: model without legs of a usable length"), "body.pmx：模型的姿势或比例无法使用");
        for unknown in ["bad allocation", "dance.vmd: bad allocation", "music: bad allocation: twice"] {
            assert!(movement(unknown).ends_with(unknown.trim_start_matches("music: ")), "{unknown}");
        }
        for (key, _) in MOVEMENTS {
            assert!(i18n::exists(&format!("desktop.spf.said.{key}")), "{key}");
        }
    }

    #[test]
    fn only_an_unusual_end_is_explained() {
        assert_eq!(ending("finished"), None);
        assert_eq!(ending("fight").as_deref(), Some("进入战斗"));
        assert_eq!(ending("no character in the world").as_deref(), Some("场景中没有角色"));
        assert_eq!(ending("something new").as_deref(), Some("something new"));
    }

    #[test]
    fn a_wrong_setting_keeps_its_line_and_its_name() {
        for (said, told) in [
            ("line 12: move_speed has to be a number from 0.1 to 1000", "第 12 行：move_speed 的可用值：0.1 到 1000"),
            ("line 3: bloom has to be game or off", "第 3 行：bloom 的可用值：game 或 off"),
            ("line 3: sharpen has to be game, or a number from 0 to 3", "第 3 行：sharpen 的可用值：game 或 0 到 3"),
            ("line 4: fov has to be off, 10 to 150, or 50% to 200%", "第 4 行：fov 的可用值：off、10 到 150 或 50% 到 200%"),
            ("line 4: dof_focus has to be auto, or metres from 0.1 to 1000", "第 4 行：dof_focus 的可用值：auto 或 0.1 到 1000 米"),
            ("line 5: toggle has to be a key, such as f7, or none", "第 5 行：toggle 的可用值：按键名（例如 f7）或 none"),
            ("line 5: unknown entry [camera] speed", "第 5 行：没有 speed 这个设置"),
            ("line 5: unknown section [cam]", "第 5 行：没有 [cam] 这一节"),
            ("line 6: speed is not a setting", "第 6 行：没有 speed 这个设置"),
            ("line 6: volume cannot be \"loud\"", "第 6 行：volume 不能是 loud"),
            ("line 7: texture_max_size is 0 or from 64 to 16384", "第 7 行：texture_max_size 的可用值：0 或 64 到 16384"),
            (
                "line 8: corner is top_left, top_right, bottom_left or bottom_right",
                "第 8 行：corner 的可用值：top_left、top_right、bottom_left 或 bottom_right",
            ),
            ("toggle and hold have the same key, F7", "toggle 和 hold 使用了同一个按键 F7"),
            ("pad_move and pad_turn have the same stick", "pad_move 和 pad_turn 使用了同一个手柄按键或摇杆"),
            ("larger than 64 KiB", "文件超过 64 KiB"),
            ("line 9: something new", "第 9 行：something new"),
            ("something new", "something new"),
        ] {
            assert_eq!(setting(said), told);
        }
    }
}
