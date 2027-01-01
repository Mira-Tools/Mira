//! What the user keeps about a version: its picture, tags, author, where it is from, notes. The
//! details of the list show it, and a sheet opens it from a version's menu.

use std::{path::PathBuf, rc::Rc};

use gpui_kit::component::input::InputEvent;
use qaqr_core::{
    api::{
        arknights::{ModName, VersionInfo, arknights_version},
        arknights_library::{Edit, arknights_draw_cover, arknights_edit_versions, arknights_facts},
        characters::ImageSource,
        desktop, mods,
    },
    dialogs::{self, FileFilter, PickOptions},
    games::arknights::facts::Facts,
    task::{self, CancelToken},
    view::dates,
};
use qaqr_ui::{label::tooltip, prelude::*};

use crate::{
    actions::{VersionRef, quietly, rename},
    library::{ArknightsEvent, ArknightsLibrary},
};

const PICTURES: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];
const PICTURE: Pixels = px(210.);

fn say(name: &str) -> String {
    t!(&format!("desktop.ark.versions.{name}"))
}

pub struct About {
    version: VersionRef,
    facts: Option<Rc<Facts>>,
    info: Option<Rc<VersionInfo>>,
    cover: Option<ImageSource>,
    author: Entity<InputState>,
    source: Entity<InputState>,
    tag: Entity<InputState>,
    notes: Entity<TextareaState>,
    /// What is in the fields differs from what was read.
    edited: bool,
    error: Option<SharedString>,
    reading: Option<Task<()>>,
    cover_reading: Option<Task<()>>,
    cancel: CancelToken,
    _changes: [Subscription; 4],
}

impl Drop for About {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl About {
    pub fn new(version: VersionRef, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let library = ArknightsLibrary::global(cx);
        cx.subscribe(&library, |this, _, event: &ArknightsEvent, cx| match event {
            ArknightsEvent::Cover(name) if *name == this.version.owner => this.read_cover(cx),
            ArknightsEvent::Mods(owner)
                if owner.as_ref().is_none_or(|owner| *owner == this.version.owner.character_name) =>
            {
                this.read(cx);
            }
            _ => {}
        })
        .detach();
        let field = |hint: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let author = field(say("authorHint"), window, cx);
        let source = field("https://".into(), window, cx);
        let tag = field(say("addTag"), window, cx);
        let notes = cx.new(|cx| TextareaState::new(window, cx).placeholder(say("notesHint")));
        // A field is saved when it is left, so that there is no button to forget.
        let follow = |this: &mut Self, event: &InputEvent, cx: &mut Context<Self>| match event {
            InputEvent::Change => this.edited = this.edits(cx) != Edit::default(),
            InputEvent::Blur | InputEvent::PressEnter { .. } => this.save(cx),
            InputEvent::Focus => {}
        };
        let changes = [
            cx.subscribe(&author, move |this, _, event: &InputEvent, cx| follow(this, event, cx)),
            cx.subscribe(&source, move |this, _, event: &InputEvent, cx| follow(this, event, cx)),
            cx.subscribe(&notes, move |this, _, event: &InputEvent, cx| match event {
                // Enter begins a new line here.
                InputEvent::PressEnter { .. } => {}
                event => follow(this, event, cx),
            }),
            cx.subscribe_in(&tag, window, |this, tag, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let text = tag.read(cx).value().trim().to_owned();
                    if !text.is_empty() {
                        tag.update(cx, |tag, cx| tag.set_value("", window, cx));
                        // Several can be typed at once.
                        let tags = text.split([',', '，', '、']).map(str::to_owned).collect();
                        this.change(Edit { add_tags: tags, ..Default::default() }, cx);
                    }
                }
            }),
        ];
        let mut this = Self {
            version,
            facts: None,
            info: None,
            cover: None,
            author,
            source,
            tag,
            notes,
            edited: false,
            error: None,
            reading: None,
            cover_reading: None,
            cancel: CancelToken::new(),
            _changes: changes,
        };
        this.read(cx);
        this.read_cover(cx);
        this.fill(window, cx);
        this
    }

    /// Shows another version, or the same one in its present state.
    pub fn show(&mut self, version: VersionRef, window: &mut Window, cx: &mut Context<Self>) {
        if self.version == version {
            return;
        }
        let is_other = self.version.owner != version.owner;
        if is_other {
            self.save(cx);
            (self.facts, self.info, self.cover, self.error) = (None, None, None, None);
        }
        self.version = version;
        if is_other {
            self.fill(window, cx);
            self.read(cx);
            self.read_cover(cx);
        }
        cx.notify();
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.cancel.cancel();
        self.cancel = CancelToken::new();
        let (owner, cancel) = (self.version.owner.clone(), self.cancel.clone());
        self.reading = Some(cx.spawn(async move |this, cx| {
            let wanted = owner.clone();
            let found = task::attempt(move || {
                let mut facts = arknights_facts(Some(&owner.character_name), &cancel)?;
                Ok((facts.remove(&owner), arknights_version(&owner)?))
            });
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                if this.version.owner != wanted {
                    return;
                }
                match found {
                    Ok((facts, info)) => {
                        this.facts = facts.map(Rc::new);
                        this.info = Some(Rc::new(info));
                    }
                    Err(error) => log::debug!("about a version: {error:#}"),
                }
                cx.notify();
            });
        }));
    }

    fn read_cover(&mut self, cx: &mut Context<Self>) {
        let ModName { character_name, mod_name } = self.version.owner.clone();
        self.cover_reading = Some(cx.spawn(async move |this, cx| {
            let found = task::attempt(move || mods::mod_cover(&character_name, &mod_name)).await;
            let _ = this.update(cx, |this, cx| {
                this.cover = found.ok().flatten();
                cx.notify();
            });
        }));
    }

    /// Puts what was read into the fields, unless the user is typing in them.
    fn fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edited {
            return;
        }
        let facts = self.facts.clone().unwrap_or_default();
        for (field, value) in [(&self.author, &facts.author), (&self.source, &facts.source_url)] {
            if field.read(cx).value().as_ref() != value.as_str() {
                field.clone().update(cx, |field, cx| field.set_value(value.clone(), window, cx));
            }
        }
        if self.notes.read(cx).value().as_ref() != facts.notes.as_str() {
            self.notes.clone().update(cx, |field, cx| field.set_value(facts.notes.clone(), window, cx));
        }
        self.edited = false;
    }

    /// What the fields say that is not what was read.
    fn edits(&self, cx: &App) -> Edit {
        let Some(facts) = &self.facts else { return Edit::default() };
        let text = |value: SharedString| value.trim().to_owned();
        let (author, source, notes) =
            (text(self.author.read(cx).value()), text(self.source.read(cx).value()), text(self.notes.read(cx).value()));
        Edit {
            author: (author != facts.author).then_some(author),
            source_url: (source != facts.source_url).then_some(source),
            notes: (notes != facts.notes.trim()).then_some(notes),
            ..Default::default()
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.edited) {
            return;
        }
        let edit = self.edits(cx);
        let Some(facts) = self.facts.as_mut().map(Rc::make_mut).filter(|_| edit != Edit::default()) else { return };
        // The fields keep what was typed while it is being saved.
        for (own, new) in [
            (&mut facts.author, &edit.author),
            (&mut facts.source_url, &edit.source_url),
            (&mut facts.notes, &edit.notes),
        ] {
            if let Some(new) = new {
                own.clone_from(new);
            }
        }
        self.change(edit, cx);
    }

    fn change(&mut self, edit: Edit, cx: &mut Context<Self>) {
        let names = [self.version.owner.clone()];
        cx.spawn(async move |this, cx| {
            let result = task::attempt(move || arknights_edit_versions(&names, &edit)).await;
            let _ = this.update(cx, |this, cx| {
                this.error = result.err().map(|error| error.to_string().into());
                this.read(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn choose_cover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ModName { character_name, mod_name } = self.version.owner.clone();
        let work = move || {
            let options = PickOptions {
                title: say("chooseCover"),
                filters: vec![FileFilter { name: t!("desktop.mods.pictures"), extensions: PICTURES.map(str::to_owned).to_vec() }],
                ..Default::default()
            };
            let Some(file): Option<PathBuf> = dialogs::pick_file(&options) else { return Ok(()) };
            mods::set_mod_preview(&character_name, &mod_name, &file).map(drop)
        };
        quietly(work, window, cx);
    }

    fn paste_cover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ModName { character_name, mod_name } = self.version.owner.clone();
        let work = move || {
            let pasted = mods::set_mod_preview_from_clipboard(&character_name, &mod_name)?;
            pasted.map(drop).ok_or_else(|| anyhow::Error::msg(say("noPicture")))
        };
        quietly(work, window, cx);
    }

    fn draw_cover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.version.owner.clone();
        quietly(move || arknights_draw_cover(&owner), window, cx);
    }

    fn picture(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tokens = cx.tokens().clone();
        let button = |id: &'static str, symbol: Lucide, label: String| IconButton::new(id, symbol, label).small().on_image();
        div()
            .group("cover")
            .relative()
            .h(PICTURE)
            .w_full()
            .rounded(radius::CARD)
            .bg(tokens.placeholder())
            .map(|place| match &self.cover {
                Some(cover) => place.child(Picture::source(cover).contain().rounded(radius::CARD)),
                None => place
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(Lucide::Image, px(26.), tokens.fg3)),
            })
            .child(
                div()
                    .absolute()
                    .right(px(8.))
                    .bottom(px(8.))
                    .flex()
                    .gap(px(4.))
                    .child(
                        button("choose-cover", Lucide::ImagePlus, say("chooseCover"))
                            .on_click(cx.listener(|this, _, window, cx| this.choose_cover(window, cx))),
                    )
                    .child(
                        button("paste-cover", Lucide::ClipboardPaste, t!("mods.actions.pastePreview"))
                            .on_click(cx.listener(|this, _, window, cx| this.paste_cover(window, cx))),
                    )
                    .child(
                        button("draw-cover", Lucide::RotateCcw, say("drawCover"))
                            .on_click(cx.listener(|this, _, window, cx| this.draw_cover(window, cx))),
                    ),
            )
    }

    fn tags(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tags = self.facts.as_ref().map(|facts| facts.tags.clone()).unwrap_or_default();
        chips()
            .children(tags.into_iter().map(|tag| {
                let removed = tag.clone();
                Chip::new(SharedString::from(format!("tag {tag}")), format!("#{tag}")).on_remove(cx.listener(
                    move |this, _, _, cx| {
                        this.change(Edit { remove_tags: vec![removed.clone()], ..Default::default() }, cx);
                    },
                ))
            }))
            .child(div().w(px(110.)).child(TextField::of(&self.tag).small().max_length(200)))
    }

    /// When it came, when it was used, what it takes.
    fn numbers(&self) -> Vec<InfoRow> {
        let Some(facts) = &self.facts else { return Vec::new() };
        let mut rows = vec![InfoRow::new(say("added"), dates::from_millis(facts.added_at))];
        if self.version.enabled {
            rows.push(InfoRow::new(say("lastUsed"), t!("arknights.parts.inUse")));
        } else if let Some(at) = facts.used_at {
            rows.push(InfoRow::new(say("lastUsed"), dates::from_millis(at)));
        } else {
            rows.push(InfoRow::new(say("lastUsed"), say("never")));
        }
        rows.push(InfoRow::new(say("size"), crate::places::bytes(facts.size)));
        if self.version.parts > 1 {
            rows.push(InfoRow::new(say("parts"), self.version.parts.to_string()));
        }
        let package = self.info.as_ref().map(|info| info.package_name.clone()).filter(|name| !name.is_empty());
        rows.extend(package.map(|name| InfoRow::new(say("package"), name)));
        rows
    }
}

impl Render for About {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fill(window, cx);
        let tokens = cx.tokens().clone();
        let title = self.version.title.clone();
        let (owner, name) = (self.version.owner.clone(), title.clone());
        let label = |text: String| div().text_size(text::SMALL).text_color(tokens.fg3).child(text);
        let block = |text: String, control: AnyElement| div().flex().flex_col().gap(px(6.)).child(label(text)).child(control);
        let link = self.facts.as_ref().map(|facts| facts.source_url.clone()).filter(|link| !link.is_empty());
        let open = link.map(|link| {
            IconButton::new("open-source", Lucide::ExternalLink, t!("arknights.version.source")).small().on_click(
                move |_, window, cx| {
                    let link = link.clone();
                    quietly(move || desktop::open_external_url(&link), window, cx);
                },
            )
        });
        let source = TextField::of(&self.source).small().max_length(2000);
        let source = match open {
            Some(open) => source.suffix(open),
            None => source,
        };
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(self.picture(cx))
            .child(
                div()
                    .id("title")
                    .cursor_pointer()
                    .tooltip(tooltip(t!("arknights.version.rename")))
                    .text_size(text::LARGE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_clamp(3)
                    .child(title)
                    .on_click(move |_, window, cx| rename(owner.clone(), name.clone(), window, cx)),
            )
            .children(self.error.clone().map(|error| Notice::new(Tone::Danger, error)))
            .child(block(say("tags"), self.tags(cx).into_any_element()))
            .child(block(say("author"), TextField::of(&self.author).small().max_length(80).into_any_element()))
            .child(block(say("source"), source.into_any_element()))
            .child(block(
                t!("arknights.version.notes"),
                TextArea::new(&self.notes).rows(4).limit(4000).into_any_element(),
            ))
            .child(div().flex().flex_col().children(self.numbers()))
    }
}

/// Opens it beside whatever page is shown.
pub fn open(version: VersionRef, window: &mut Window, cx: &mut App) {
    let subtitle = version.owner.character_name.clone();
    let view = cx.new(|cx| About::new(version, window, cx));
    let closing = view.clone();
    Sheet::new(say("about"))
        .subtitle(subtitle)
        .width(px(400.))
        .body(view)
        .before_close(move |_, cx| {
            closing.update(cx, |about, cx| about.save(cx));
            true
        })
        .buttons(|_, _| vec![DialogButton::close()])
        .open(window, cx);
}
