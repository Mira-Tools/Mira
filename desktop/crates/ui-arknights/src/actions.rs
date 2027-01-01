//! What a page can do to versions: use them, give parts back to the game, and everything behind
//! a version's menu. Switches may be made one after the other without waiting; their questions
//! come before anything is changed.

use std::{
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use qaqr_core::{
    api::{
        arknights::{
            ModName, PATCH_SHOWN, ReloadResult, SwitchedVersion, UseOutcome, UsePart, UseVersions, VersionInfo,
            arknights_reload_mod, arknights_use_part, arknights_use_versions, arknights_version,
        },
        arknights_library::{
            Base, Switched, arknights_pin_versions, arknights_remove_versions, arknights_switch_versions,
        },
        desktop, mods,
    },
    error::Result,
    games::arknights::{
        service,
        view::{
            parts::{Part, Version},
            relations::{Change, affected_stories},
        },
    },
    task,
};
use qaqr_ui::prelude::*;

use crate::{
    about, export,
    library::ArknightsLibrary,
    page::{self, Links},
    places::{add_menu, say_switched},
    tools,
};

/// One message at a time about what the running game shows.
const RELOAD: &str = "arknights-reload";
/// Names listed in a question before the rest is only counted.
const LISTED: usize = 8;
/// A menu that was not drawn for this long was closed.
const CLOSED: Duration = Duration::from_millis(400);

/// Switches versions for every page of Arknights.
#[derive(Default)]
pub struct Operations {
    /// What the running operation of a menu was started from.
    running: Option<SharedString>,
    /// The switches that are not done, by what they were started from: a version's id, a part's
    /// key. With the state each version will have.
    switching: HashMap<SharedString, HashMap<String, bool>>,
    details: HashMap<String, Details>,
}

struct Details {
    info: Option<Rc<VersionInfo>>,
    drawn: Instant,
}

struct Current(Entity<Operations>);

impl Global for Current {}

fn limited(lines: impl ExactSizeIterator<Item = String>) -> Vec<String> {
    let rest = lines.len().saturating_sub(LISTED);
    let mut shown: Vec<_> = lines.take(LISTED).collect();
    if rest > 0 {
        shown.push(t!("desktop.arknights.andMore", count = rest));
    }
    shown
}

impl Operations {
    pub fn global(cx: &mut App) -> Entity<Self> {
        if !cx.has_global::<Current>() {
            let operations = cx.new(|cx: &mut Context<Self>| {
                cx.spawn(async |this, cx| {
                    let mut shown = PATCH_SHOWN.stream();
                    while let Some(reload) = shown.latest().await {
                        // Whatever it waited for is over, so the message goes or says what is left.
                        let update = this.update(cx, |_, cx| match reload_text(&reload) {
                            Some(text) => Toast::new(text).info().key(RELOAD).show(cx),
                            None => Toast::dismiss(RELOAD, cx),
                        });
                        if update.is_err() {
                            break;
                        }
                    }
                })
                .detach();
                Self::default()
            });
            cx.set_global(Current(operations));
        }
        cx.global::<Current>().0.clone()
    }

    /// Whether something behind a menu is going on. Switches do not count.
    pub fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    /// Whether an operation or a switch was started from here and is not done.
    pub fn is_running(&self, id: &str) -> bool {
        self.running.as_deref() == Some(id) || self.switching.contains_key(id)
    }

    /// Whether a part still shows the state from before a switch that is going on. Another choice
    /// made from it would be about versions that are no longer as they are shown.
    pub fn is_settling(&self, part: &Part) -> bool {
        let differs = |wish: &HashMap<String, bool>| {
            part.versions.iter().any(|version| wish.get(&version.id).is_some_and(|enabled| *enabled != version.enabled))
        };
        self.switching.values().any(differs)
    }

    /// Takes a version into use, or releases it when it is. `None` gives the part back to the game.
    pub fn choose(&mut self, part: &Part, chosen: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_settling(part) {
            return;
        }
        let request = match part.request(chosen) {
            Ok(request) => request,
            Err(error) => return Toast::error(&error).show_in(window, cx),
        };
        let id = chosen.map_or_else(|| part.key.clone(), str::to_owned);
        let send = move |approval: Option<String>| arknights_use_part(UsePart { approval, ..request.clone() });
        self.switch(id.into(), part.changes(chosen), send, window, cx);
    }

    /// Gives parts back to the game in one step.
    pub fn release<'a>(
        &mut self,
        id: impl Into<SharedString>,
        parts: impl Iterator<Item = &'a Part> + Clone,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let used = parts.clone().flat_map(|part| part.versions.iter().filter(|version| version.enabled));
        let release: Vec<_> = used.map(|version| version.owner().clone()).collect();
        if release.is_empty() {
            return;
        }
        let changes = parts.flat_map(|part| part.changes(None)).collect();
        self.switch(id.into(), changes, use_versions(UseVersions { release, ..Default::default() }), window, cx);
    }

    /// Switches a Mod off that replaces something of the game.
    pub fn release_mod(&mut self, owner: ModName, key: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let change = Change { owner: owner.clone(), enable: false, parts: None, keys: key.map(|key| vec![key]) };
        let request = UseVersions { release: vec![owner.clone()], ..Default::default() };
        self.switch(owner.id().into(), vec![change], use_versions(request), window, cx);
    }

    /// Asks what has to be asked, then switches.
    fn switch(
        &mut self,
        id: SharedString,
        changes: Vec<Change>,
        send: impl Fn(Option<String>) -> Result<UseOutcome> + Clone + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.switching.contains_key(&id) {
            return;
        }
        let wish = changes.iter().map(|change| (change.owner.id(), change.enable)).collect();
        self.switching.insert(id.clone(), wish);
        cx.notify();
        let waits = say_waiting(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = Self::carry_out(changes, send, cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.switching.remove(&id);
                cx.notify();
                if waits && !matches!(&result, Ok(true)) {
                    Toast::dismiss(SWITCHED, cx);
                }
                if let Err(error) = result {
                    Toast::error(&error).show_in(window, cx);
                    // What the page showed was out of date.
                    ArknightsLibrary::global(cx).update(cx, |library, cx| library.read_again(None, cx));
                }
            });
        })
        .detach();
    }

    /// Whether a message says what came of it.
    async fn carry_out(
        changes: Vec<Change>,
        send: impl Fn(Option<String>) -> Result<UseOutcome> + Clone + Send + 'static,
        cx: &mut AsyncWindowContext,
    ) -> Result<bool> {
        if !Self::confirm_shared(changes, cx).await? {
            return Ok(false);
        }
        let mut approval = None;
        loop {
            let (send, answer) = (send.clone(), approval.take());
            match task::attempt(move || send(answer)).await? {
                UseOutcome::Done { changed, reload_error, reload, .. } => {
                    let switched = Switched { changed, reload_error, reload, ..Default::default() };
                    return cx.update(|window, cx| {
                        if switched.changed.is_empty() {
                            say_reload(&switched.reload, window, cx);
                            return false;
                        }
                        say_switched(switched_text(&switched.changed, cx), &switched, true, window, cx);
                        true
                    });
                }
                UseOutcome::Confirm { approval: wanted, conflicts } => {
                    let agreed = cx.update(|window, cx| {
                        let lines = limited(conflicts.iter().map(|other| {
                            let owner = &other.name;
                            let name = format!("{} · {}", owner.character_name, owner.mod_name.replace('›', " · "));
                            if other.enabled {
                                t!("arknights.parts.willDisable", name = name)
                            } else {
                                t!("arknights.parts.willSkip", name = name)
                            }
                        }));
                        Question::new(t!("arknights.parts.conflictTitle"))
                            .detail(t!("arknights.parts.conflictHint"))
                            .lines(lines)
                            .warning()
                            .action(t!("arknights.parts.confirmSwitch"))
                            .confirm(window, cx)
                    })?;
                    if !agreed.await {
                        return Ok(false);
                    }
                    approval = Some(wanted);
                }
            }
        }
    }

    /// A resource that several stories show changes in all of them. The user is told once.
    async fn confirm_shared(changes: Vec<Change>, cx: &mut AsyncWindowContext) -> Result<bool> {
        let is_story =
            |change: &Change| change.keys.as_ref().is_none_or(|keys| keys.iter().any(|key| key.starts_with("avg/")));
        if changes.is_empty() || !changes.iter().any(is_story) {
            return Ok(true);
        }
        let library = cx.update(|_, cx| ArknightsLibrary::global(cx))?;
        while !library.read_with(cx, |library, _| library.has_stories() || library.error().is_some()) {
            cx.background_executor().timer(Duration::from_millis(120)).await;
        }
        let stories = library.read_with(cx, |library, _| {
            let directory = library.directory();
            affected_stories(&directory.book, &directory.mods, &changes)
        });
        if stories.is_empty() {
            return Ok(true);
        }
        let first = changes[0].enable;
        let action = if changes.iter().any(|change| change.enable != first) {
            t!("common.actions.confirm")
        } else if first {
            t!("common.actions.enable")
        } else {
            t!("common.actions.disable")
        };
        let agreed = cx.update(|window, cx| {
            Question::new(t!("arknights.storyRelations.shared", count = stories.len()))
                .detail(t!("arknights.storyRelations.impact"))
                .lines(limited(stories.iter().map(|story| story.title.clone())))
                .action(action)
                .confirm(window, cx)
        })?;
        Ok(agreed.await)
    }

    /// Does something to a version that needs no question, and says how it went.
    fn run(
        &mut self,
        id: SharedString,
        work: impl FnOnce() -> Result<Option<String>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() {
            return;
        }
        self.running = Some(id);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = task::attempt(work).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.running = None;
                this.details.clear();
                cx.notify();
                match result {
                    Ok(Some(text)) => Toast::new(text).success().show_in(window, cx),
                    Ok(None) => {}
                    Err(error) => Toast::error(&error).show_in(window, cx),
                }
            });
        })
        .detach();
    }

    fn rename(&mut self, from: ModName, name: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let owner = from.clone();
            let result = task::attempt(move || mods::rename_mod(&owner.character_name, &owner.mod_name, &name)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.details.clear();
                match result {
                    Ok(name) => cx.emit(Renamed { to: ModName::new(from.character_name.clone(), name), from }),
                    Err(error) => Toast::error(&error).show_in(window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Notes, tags and source of a version, read when its menu opens.
    fn details(&mut self, owner: &ModName, cx: &mut Context<Self>) -> Option<Rc<VersionInfo>> {
        let id = owner.id();
        let now = Instant::now();
        let opened = self.details.get(&id).is_none_or(|details| now - details.drawn > CLOSED);
        let details = self.details.entry(id.clone()).or_insert(Details { info: None, drawn: now });
        details.drawn = now;
        let known = details.info.clone();
        if opened {
            let owner = owner.clone();
            cx.spawn(async move |this, cx| {
                let info = task::attempt(move || arknights_version(&owner)).await;
                let _ = this.update(cx, |this, cx| {
                    if let (Some(details), Ok(info)) = (this.details.get_mut(&id), info) {
                        details.info = Some(Rc::new(info));
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        known
    }

    /// Takes a version of a list into use, or releases it. What it makes room for is asked about.
    pub fn toggle(&mut self, owner: ModName, enable: bool, window: &mut Window, cx: &mut Context<Self>) {
        let change = Change { owner: owner.clone(), enable, parts: None, keys: None };
        let (r#use, release) = if enable { (vec![owner.clone()], Vec::new()) } else { (Vec::new(), vec![owner.clone()]) };
        let request = UseVersions { r#use, release, ..Default::default() };
        self.switch(owner_id(&owner), vec![change], use_versions(request), window, cx);
    }

    /// Switches many versions in one step. What is in their way makes room without a question, as
    /// the message offers the way back.
    pub fn switch_many(
        &mut self,
        r#use: Vec<ModName>,
        release: Vec<ModName>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = SharedString::from("many");
        if self.switching.contains_key(&id) || (r#use.is_empty() && release.is_empty()) {
            return;
        }
        let wish = r#use.iter().map(|name| (name.id(), true)).chain(release.iter().map(|name| (name.id(), false)));
        self.switching.insert(id.clone(), wish.collect());
        cx.notify();
        say_waiting(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = task::attempt(move || arknights_switch_versions(r#use, release)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.switching.remove(&id);
                cx.notify();
                match result {
                    Ok(switched) => say_switched(switched_text(&switched.changed, cx), &switched, true, window, cx),
                    Err(error) => {
                        Toast::dismiss(SWITCHED, cx);
                        Toast::error(&error).show_in(window, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Asks, then moves versions to the recycle bin with everything they hold.
    pub fn remove(&mut self, versions: Vec<VersionRef>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = versions.first() else { return };
        let (used, count) = (versions.iter().filter(|version| version.enabled).count(), versions.len());
        let title = if count == 1 {
            t!("arknights.version.remove", name = first.title)
        } else {
            t!("desktop.ark.versions.removeTitle", count = count)
        };
        let mut notes = Vec::new();
        if count == 1 && first.parts > 1 {
            notes.push(t!("desktop.ark.versions.removeParts", count = first.parts));
        }
        if used > 0 && count > 1 {
            notes.push(t!("desktop.ark.versions.removeUsed", count = used));
        }
        notes.push(t!("mods.delete.recycleHint"));
        let lines = limited(versions.iter().map(VersionRef::name).collect::<Vec<_>>().into_iter());
        let question = Question::new(title).detail(notes.join("\n")).danger().action(t!("common.actions.recycle"));
        let question = if count > 1 { question.lines(lines) } else { question };
        let this = cx.entity();
        question.then(window, cx, move |window, cx| {
            let names: Vec<_> = versions.into_iter().map(|version| version.owner).collect();
            this.update(cx, |this, cx| {
                let work = move || {
                    let done = arknights_remove_versions(&names)?;
                    let text = match done.failed.first() {
                        None => t!("desktop.ark.versions.removed", count = done.removed),
                        Some((name, error)) => t!(
                            "desktop.ark.versions.removedPartly",
                            count = done.removed,
                            failed = done.failed.len(),
                            name = name.mod_name.replace('›', " · "),
                            error = error
                        ),
                    };
                    Ok(Some(text))
                };
                this.run("remove".into(), work, window, cx);
            });
        });
    }

    /// Everything that can be done with one version besides using it, on its card and in lists.
    pub fn menu(&mut self, version: &VersionRef, links: &Links, cx: &mut Context<Self>) -> Menu {
        let VersionRef { owner, title, enabled, part, .. } = version.clone();
        let details = self.details(&owner, cx);
        let busy = self.is_busy();
        let compact = links.open_in_manager.is_some();
        let mut menu = Menu::new().width(px(240.));
        if let Some(details) = &details {
            let tags = details.tags.iter().map(|tag| format!("#{tag}")).collect::<Vec<_>>().join(" ");
            let about =
                [tags, details.notes.clone()].into_iter().filter(|text| !text.trim().is_empty()).collect::<Vec<_>>();
            if !about.is_empty() {
                menu = menu.title(about.join("\n"));
            }
            let archive = details.archive_info.clone().unwrap_or_default();
            for (value, id) in [
                (archive.file, "arknights.version.archive.file"),
                (archive.password, "arknights.version.archive.password"),
            ] {
                if value.is_empty() {
                    continue;
                }
                menu = menu.item(MenuItem::new(t!(id, value = value)).icon(Lucide::Copy).on_click(
                    move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                        Toast::new(t!("common.status.copied")).success().show_in(window, cx);
                    },
                ));
            }
            menu = menu.separator();
        }
        if enabled {
            let owner = owner.clone();
            menu = menu.item(MenuItem::new(t!("arknights.reloadMod")).icon(Lucide::RefreshCw).disabled(busy).on_click(
                cx.listener(move |this, _, window, cx| {
                    let (id, owner) = (owner_id(&owner), owner.clone());
                    let work = move || {
                        let done = arknights_reload_mod(&owner)?;
                        Ok(Some(reload_text(&done).unwrap_or_else(|| {
                            t!("desktop.arknights.reloadedBundles", count = done.bundle_count)
                        })))
                    };
                    this.run(id, work, window, cx);
                }),
            ));
        }
        let pinned = details.as_ref().is_some_and(|info| info.pinned);
        let pin = if pinned { "characters.actions.unpin" } else { "characters.actions.pinShort" };
        menu = menu
            .item(
                MenuItem::new(t!(pin))
                    .icon(if pinned { Lucide::PinOff } else { Lucide::Pin })
                    .disabled(busy || details.is_none())
                    .on_click({
                        let owner = owner.clone();
                        cx.listener(move |this, _, window, cx| {
                            let names = [owner.clone()];
                            let work = move || arknights_pin_versions(&names, !pinned).map(|()| None);
                            this.run("pin".into(), work, window, cx);
                        })
                    }),
            )
            .item(MenuItem::new(t!("common.actions.rename")).icon(Lucide::Pencil).shortcut("F2").disabled(busy).on_click({
                let (owner, title) = (owner.clone(), title.clone());
                move |_, window, cx| rename(owner.clone(), title.clone(), window, cx)
            }))
            .item(MenuItem::new(t!("desktop.ark.versions.about")).icon(Lucide::StickyNote).on_click({
                let version = version.clone();
                move |_, window, cx| about::open(version.clone(), window, cx)
            }));
        if !part.is_empty() {
            menu = menu.item(add_menu(owner.clone(), part, cx));
        }
        let package = details.as_ref().map(|info| info.package_name.clone()).filter(|name| !name.is_empty() && !compact);
        if let Some(package) = package {
            let open = links.open.clone();
            menu = menu.item(MenuItem::new(t!("desktop.ark.versions.samePackage")).icon(Lucide::Package).on_click(
                move |_, window, cx| {
                    let query = format!("来源:\"{package}\"");
                    open(page::Target::Versions(query.into()), None, window, cx);
                },
            ));
        }
        menu = menu
            .separator()
            .item(MenuItem::new(t!("arknights.version.folder")).icon(Lucide::FolderOpen).on_click({
                let owner = owner.clone();
                move |_, window, cx| {
                    let owner = owner.clone();
                    quietly(move || desktop::open_mod_folder(&owner.character_name, &owner.mod_name), window, cx);
                }
            }))
            .item(MenuItem::new(t!("mods.actions.copyPath")).icon(Lucide::Copy).on_click({
                let owner = owner.clone();
                move |_, window, cx| match service::resolve_mod(&owner.character_name, &owner.mod_name) {
                    Ok(folder) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(folder.display().to_string()));
                        Toast::new(t!("common.status.copied")).success().show_in(window, cx);
                    }
                    Err(error) => Toast::error(&error).show_in(window, cx),
                }
            }));
        if let Some(address) =
            details.as_ref().map(|info| info.source_url.clone()).filter(|address| !address.is_empty())
        {
            menu = menu.item(MenuItem::new(t!("arknights.version.source")).icon(Lucide::ExternalLink).on_click(
                move |_, window, cx| {
                    let address = address.clone();
                    quietly(move || desktop::open_external_url(&address), window, cx);
                },
            ));
        }
        if let Some(open) = links.open_in_manager.clone() {
            let owner = owner.clone();
            menu = menu.item(
                MenuItem::new(t!("overlay.library.showManager"))
                    .icon(Lucide::AppWindow)
                    .on_click(move |_, window, cx| open(owner.clone(), window, cx)),
            );
        }
        menu = menu
            .item(MenuItem::new(t!("desktop.ark.export.version")).icon(Lucide::Upload).on_click({
                let owner = owner.clone();
                move |_, window, cx| export::open(vec![owner.clone()], window, cx)
            }))
            .items(export::can_edit().then(|| {
                let (base, title) = (Base::Version(owner.clone()), title.to_string());
                MenuItem::new(t!("desktop.ark.export.edit"))
                    .icon(Lucide::Brush)
                    .on_click(move |_, window, cx| export::part(base.clone(), title.clone(), window, cx))
            }))
            .item(MenuItem::new(t!("arknights.tools")).icon(Lucide::Wrench).disabled(busy).on_click({
                let (owner, title) = (owner.clone(), title.clone());
                move |_, window, cx| tools::open(owner.clone(), title.clone(), window, cx)
            }));
        let remove = MenuItem::new(t!("common.actions.delete")).icon(Lucide::Trash).shortcut("Del").danger();
        let version = version.clone();
        menu.separator().item(remove.disabled(busy).on_click(
            cx.listener(move |this, _, window, cx| this.remove(vec![version.clone()], window, cx)),
        ))
    }
}

/// A version as menus and questions speak about it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VersionRef {
    pub owner: ModName,
    pub title: SharedString,
    pub enabled: bool,
    /// The part it is looked at for, empty when it holds none.
    pub part: String,
    /// How many parts it holds.
    pub parts: usize,
}

impl VersionRef {
    pub fn of_card(part: &Part, version: &Version) -> Self {
        Self {
            owner: version.owner().clone(),
            title: version.title().to_owned().into(),
            enabled: version.enabled,
            part: version.holds.as_ref().map(|_| part.key.clone()).unwrap_or_default(),
            parts: version.game_mod.bundles.len(),
        }
    }

    fn name(&self) -> String {
        format!("{} · {}", self.owner.character_name, self.title)
    }
}

/// What a switch came to, in one sentence.
pub(crate) fn switched_text(changed: &[SwitchedVersion], cx: &mut App) -> String {
    let on: Vec<_> = changed.iter().filter(|version| version.enabled).collect();
    let off = changed.len() - on.len();
    let directory = ArknightsLibrary::global(cx).read(cx).directory().clone();
    let title = |version: &SwitchedVersion| directory.title_of(&version.name);
    match (on.as_slice(), off) {
        ([], 0) => t!("desktop.ark.versions.nothingChanged"),
        ([], 1) => t!("desktop.ark.versions.releasedOne", name = title(&changed[0])),
        ([], count) => t!("desktop.ark.versions.released", count = count),
        ([only], _) => t!("desktop.ark.versions.usedOne", name = title(only)),
        (on, 0) => t!("desktop.ark.versions.used", count = on.len()),
        (on, off) => t!("desktop.ark.versions.usedAndReleased", count = on.len(), off = off),
    }
}

/// The message about a switch. The next one takes its place.
pub(crate) const SWITCHED: &str = "arknights-switch";

/// Says that a switch comes after what the start of the game needs, which can take minutes.
fn say_waiting(window: &mut Window, cx: &mut App) -> bool {
    let waits = service::is_building();
    if waits {
        Toast::new(t!("desktop.arknights.afterBuild")).info().key(SWITCHED).sticky().show_in(window, cx);
    }
    waits
}

/// What the user has to know about a change the running game took.
pub fn reload_text(reload: &ReloadResult) -> Option<String> {
    reload.note()
}

/// One message at a time: several quick switches say the same.
pub fn say_reload(reload: &ReloadResult, window: &Window, cx: &mut App) {
    if let Some(text) = reload_text(reload) {
        Toast::new(text).info().key(RELOAD).show_in(window, cx);
    }
}

fn use_versions(request: UseVersions) -> impl Fn(Option<String>) -> Result<UseOutcome> + Clone + Send + 'static {
    move |approval| arknights_use_versions(UseVersions { approval, ..request.clone() })
}

fn owner_id(owner: &ModName) -> SharedString {
    owner.id().into()
}

/// Does something whose success can be seen.
pub(crate) fn quietly(work: impl FnOnce() -> Result<()> + Send + 'static, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            if let Err(error) = task::attempt(work).await {
                let _ = cx.update(|window, cx| Toast::error(&error).show_in(window, cx));
            }
        })
        .detach();
}

/// A version has another name. Lists that remember it by the old one follow.
#[derive(Clone, Debug)]
pub struct Renamed {
    pub from: ModName,
    pub to: ModName,
}

impl EventEmitter<Renamed> for Operations {}

/// Asks for another name.
pub(crate) fn rename(owner: ModName, title: SharedString, window: &mut Window, cx: &mut App) {
    let state = cx.new(|cx| InputState::new(window, cx).default_value(title.clone()).placeholder(title));
    let focus = state.read(cx).focus_handle(cx);
    let shown = state.clone();
    Dialog::new(t!("arknights.version.rename"))
        .small()
        .focus(&focus)
        .body_with(move |_, _| TextField::of(&shown).max_length(160))
        .buttons(move |_, cx| {
            let name = state.read(cx).value().trim().to_owned();
            let owner = owner.clone();
            vec![
                DialogButton::cancel(),
                DialogButton::new(t!("common.actions.save")).primary().disabled(name.is_empty()).on_click(
                    move |window, cx| {
                        let (from, name) = (owner.clone(), name.clone());
                        Operations::global(cx).update(cx, |this, cx| this.rename(from, name, window, cx));
                    },
                ),
            ]
        })
        .open(window, cx);
}
