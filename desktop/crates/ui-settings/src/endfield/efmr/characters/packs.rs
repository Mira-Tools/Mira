//! Packs of recorded voices: which are used, and which of them comes first.

use qaqr_core::{
    api::efmr::{self, LoadedPack, VoiceChange, VoicePack, VoiceSettings, Voices},
    task,
};
use qaqr_ui::prelude::*;
use qaqr_ui_extras::voice_packs;

use super::super::state::Efmr;

fn text(key: &str) -> String {
    t!(format!("desktop.efmr.packs.{key}"))
}

fn change(efmr: &WeakEntity<Efmr>, change: VoiceChange, cx: &mut App) {
    let _ = efmr.update(cx, |efmr, cx| {
        efmr.write(move || efmr::set_voice(&change), |status, voices| status.voices = Some(voices), cx);
    });
}

/// Author, size and how much of it the game knows.
fn facts(pack: &VoicePack, loaded: Option<&LoadedPack>) -> String {
    let count = (pack.entries > 0).then(|| match loaded.filter(|loaded| loaded.recognised > 0) {
        Some(loaded) => t!("desktop.efmr.packs.known", known = loaded.recognised, count = pack.entries),
        None => t!("desktop.efmr.packs.count", count = pack.entries),
    });
    [Some(pack.author.clone()).filter(|author| !author.is_empty()), count].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn remove(efmr: WeakEntity<Efmr>, pack: &VoicePack, window: &mut Window, cx: &mut App) {
    let (file, name) = (pack.file.clone(), pack.name.clone());
    Question::new(t!("desktop.efmr.packs.removeTitle", name = name))
        .detail(text("removeDetail"))
        .danger()
        .action(text("remove"))
        .then(window, cx, move |_, cx| {
            let _ = efmr.update(cx, |efmr, cx| {
                efmr.write(move || efmr::remove_voice_pack(&file), |status, voices| status.voices = Some(voices), cx);
            });
        });
}

fn row(efmr: &Entity<Efmr>, packs: &[VoicePack], place: usize, play: Option<&Voices>) -> SettingRow {
    let pack = &packs[place];
    let id = |part: &str| SharedString::from(format!("{}-{part}", pack.file));
    let moved = |id: SharedString, icon, label: &str, to: Option<usize>| {
        let (efmr, files) = (efmr.downgrade(), packs.iter().map(|pack| pack.file.clone()).collect::<Vec<_>>());
        IconButton::new(id, icon, text(label)).small().disabled(to.is_none()).on_click(move |_, _, cx| {
            let Some(to) = to else { return };
            let mut files = files.clone();
            files.swap(place, to);
            change(&efmr, VoiceChange::PackOrder(files), cx);
        })
    };
    let up = moved(id("up"), Lucide::ArrowUp, "up", place.checked_sub(1));
    let down = moved(id("down"), Lucide::ArrowDown, "down", Some(place + 1).filter(|to| *to < packs.len()));
    let (owner, gone) = (efmr.downgrade(), pack.clone());
    let remove = IconButton::new(id("remove"), Lucide::Trash, text("remove"))
        .small()
        .on_click(move |_, window, cx| remove(owner.clone(), &gone, window, cx));
    let (owner, file) = (efmr.downgrade(), pack.file.clone());
    let switch = Switch::new(id("switch"), pack.enabled)
        // One that cannot be used can still be turned off.
        .disabled(pack.problem.is_some() && !pack.enabled)
        .on_change(move |on: &bool, _, cx| change(&owner, VoiceChange::Pack(file.clone(), *on), cx));
    let is_pack = |loaded: &&LoadedPack| loaded.file.to_lowercase() == pack.file.to_lowercase();
    let loaded = play.and_then(|play| play.packs.iter().find(is_pack));
    let partly = || loaded.filter(|loaded| !loaded.problems.is_empty()).map(|_| text("partly"));
    let problem = pack.problem.clone().or_else(|| loaded?.error.clone()).or_else(partly);
    let facts = facts(pack, loaded);
    SettingRow::new(id("pack"), pack.name.clone())
        .when(!pack.version.is_empty(), |row| row.badge(Badge::new(pack.version.clone())))
        .when(!facts.is_empty(), |row| row.description(facts))
        .when_some(problem, |row, problem| row.note(Tone::Warning, problem))
        .when(packs.len() > 1, |row| row.control(div().flex().child(up).child(down)))
        .control(remove)
        .control(switch)
}

/// Lets the user pick packs, and takes them in.
fn pick(efmr: Entity<Efmr>, cx: &mut App) {
    voice_packs::import(efmr::pick_voice_packs, move |cx| efmr.update(cx, |efmr, cx| efmr.written(cx)), cx);
}

/// Nothing for an EFMR without packs.
pub fn packs(efmr: &Entity<Efmr>, settings: &VoiceSettings, play: Option<&Voices>, _: &App) -> Option<SettingGroup> {
    let packs = settings.packs.as_ref().filter(|_| settings.fault.is_none())?;
    let open = IconButton::new("voice-folder", Lucide::FolderOpen, text("openFolder")).on_click(|_, _, cx| {
        cx.spawn(async move |cx| {
            if let Err(error) = task::attempt(efmr::open_voice_folder).await {
                cx.update(|cx| Toast::error(&error).show(cx));
            }
        })
        .detach();
    });
    let owner = efmr.clone();
    let import = Button::new("import-voices", text("import")).small().icon(Lucide::Download).on_click(move |_, _, cx| pick(owner.clone(), cx));
    let group = SettingGroup::new(text("title")).description(text("summary")).action(open).action(import);
    if packs.is_empty() {
        return Some(group.child(EmptyState::new(Lucide::AudioLines, text("none")).detail(text("noneHint"))));
    }
    let asleep = !settings.enabled && packs.iter().any(|pack| pack.enabled);
    let asleep = asleep.then(|| div().py(px(8.)).child(Notice::new(Tone::Info, text("asleep"))));
    Some(group.children(asleep).children((0..packs.len()).map(|place| row(efmr, packs, place, play))))
}
