//! What the tools say is wrong, in words of the manager. They name each cause with a code ("Codes"
//! in their contract). The message beside it is technical and goes to the log.

use super::{
    files,
    worker::{ENGINE_UNAVAILABLE, GAME_CHANGED, INPUT_CHANGED},
};
use crate::prelude::*;

/// An original of the game is damaged. No Mod is to blame, and only this bundle stays the game's.
pub const GAME_FILE_DAMAGED: &str = "gameFileDamaged";
pub(super) const UNBOUND: &str = "unbound";
pub(super) const AMBIGUOUS: &str = "ambiguous";
pub(super) const CONFLICT: &str = "conflict";
const FAILED: &str = "failed";

const CODES: [&str; 20] = [
    "badPicture",
    "pictureTooLarge",
    "unclearMask",
    "badSkeleton",
    "skeletonVersion",
    "badAtlas",
    "missingPage",
    "badSound",
    "badValues",
    "unknownFile",
    "badBinding",
    UNBOUND,
    AMBIGUOUS,
    CONFLICT,
    "badBundle",
    GAME_FILE_DAMAGED,
    GAME_CHANGED,
    INPUT_CHANGED,
    ENGINE_UNAVAILABLE,
    FAILED,
];

/// Names in a text before the rest is only hinted at.
const LISTED: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cause {
    pub code: &'static str,
    /// The files, bundles or resources it is about, as far as they are known.
    pub names: Vec<String>,
}

impl Cause {
    /// Of a row about one Mod, page or input, or of the answer of a request that failed.
    pub fn of(row: &Map<String, Value>) -> Self {
        let text = |field: &str| row.get(field).and_then(Value::as_str).filter(|text| !text.is_empty());
        let list = |field: &str| -> Vec<String> {
            row.get(field).and_then(|value| Vec::deserialize(value).ok()).unwrap_or_default()
        };
        let (missing, ambiguous) = (list("missing"), list("ambiguous"));
        // Tools from before the codes list only the names.
        let code = text("code").unwrap_or(match (missing.is_empty(), ambiguous.is_empty()) {
            (false, _) => UNBOUND,
            (true, false) => AMBIGUOUS,
            _ => FAILED,
        });
        let code = CODES.into_iter().find(|known| *known == code).unwrap_or(FAILED);
        let names = match (text("bundle"), text("file")) {
            (Some(bundle), _) if code == GAME_FILE_DAMAGED => vec![bundle.to_owned()],
            (_, Some(file)) => vec![files::file_name(Path::new(file))],
            _ if code == AMBIGUOUS => ambiguous,
            _ => missing,
        };
        Self { code, names }
    }

    pub fn of_value(row: &Value) -> Self {
        row.as_object().map_or_else(|| Self { code: FAILED, names: Vec::new() }, Self::of)
    }

    /// What is wrong, with the names.
    pub fn reason(&self) -> String {
        let what = match self.code {
            INPUT_CHANGED | GAME_CHANGED | ENGINE_UNAVAILABLE => t!(format!("desktop.arknights.errors.{}", self.code)),
            code => t!(format!("desktop.arknights.causes.{code}.what")),
        };
        if self.names.is_empty() {
            return what;
        }
        let more = if self.names.len() > LISTED { "…" } else { "" };
        let names = self.names[..self.names.len().min(LISTED)].join(&t!("common.listSeparator"));
        t!("desktop.arknights.causes.named", names = format!("{names}{more}"), what = what)
    }

    /// What helps. Nothing where the reason says it.
    pub fn step(&self) -> String {
        match self.code {
            INPUT_CHANGED | GAME_CHANGED | ENGINE_UNAVAILABLE => String::new(),
            code => t!(format!("desktop.arknights.causes.{code}.step")),
        }
    }

    /// Both, for a message of its own.
    pub fn sentence(&self) -> String {
        let (reason, step) = (self.reason(), self.step());
        if step.is_empty() { reason } else { t!("desktop.arknights.causes.both", reason = reason, step = step) }
    }

    pub fn error(&self) -> Error {
        coded(self.code, self.sentence())
    }
}

/// Writes down what the tools said themselves.
pub(super) fn log(row: &Value) {
    let text = |field: &str| row[field].as_str().unwrap_or_default();
    warn!(
        "Arknights tools: {} {} {}{}: {} {}",
        text("code"),
        text("mod"),
        text("file"),
        text("bundle"),
        text("error"),
        text("where")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_has_a_text_and_technical_messages_stay_out_of_it() {
        for code in CODES {
            let cause = Cause::of_value(&json!({ "code": code, "error": "ValueError: x", "file": "a/b.png" }));
            let text = cause.sentence();
            assert_eq!(cause.code, code);
            assert!(
                !text.contains("desktop.") && !text.contains("{{") && !text.contains("ValueError"),
                "{code}: {text}"
            );
            assert!(text.contains("b.png") && !text.contains("a/b.png"), "{code}: {text}");
        }
        let of = |row: Value| Cause::of_value(&row).code;
        assert_eq!(of(json!({ "missing": ["a.png"], "ambiguous": [] })), UNBOUND);
        assert_eq!(of(json!({ "missing": [], "ambiguous": ["a.png"] })), AMBIGUOUS);
        assert_eq!((of(json!({ "code": "of later tools" })), of(Value::Null)), (FAILED, FAILED));
        let damaged = Cause::of_value(&json!({ "code": GAME_FILE_DAMAGED, "bundle": "chararts/a.ab" }));
        assert_eq!(damaged.names, ["chararts/a.ab"]);
        let many: Vec<_> = (0..6).map(|number| format!("{number}.png")).collect();
        let text = Cause::of_value(&json!({ "missing": many })).reason();
        assert!(text.contains("3.png") && !text.contains("4.png") && text.contains('…'), "{text}");
    }
}
