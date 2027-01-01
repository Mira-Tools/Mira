//! What the Unreal packages of a Mod replace: in a few words, and as a list on a sheet.

use std::{collections::BTreeMap, rc::Rc};

use qaqr_core::api::mods::{Asset, AssetKind};
use qaqr_ui::{collection::VirtualState, label::tooltip, prelude::*};

const ROW: Pixels = px(44.);
const HEADING: Pixels = px(34.);

fn text_of(kind: AssetKind, count: usize) -> String {
    let key = match kind {
        AssetKind::Mesh => "mesh",
        AssetKind::Texture => "texture",
        AssetKind::Material => "material",
        AssetKind::Animation => "animation",
        AssetKind::Blueprint => "blueprint",
        AssetKind::Interface => "interface",
        AssetKind::Effect => "effect",
        AssetKind::Sound => "sound",
        AssetKind::Other => "other",
        AssetKind::Unnamed => "unnamed",
    };
    t!(format!("desktop.pakContents.kinds.{key}"), count = count)
}

/// `模型 2 · 贴图 30`.
pub(super) fn summary<'a>(assets: impl IntoIterator<Item = &'a Asset>) -> String {
    let mut counts: BTreeMap<AssetKind, usize> = BTreeMap::new();
    for asset in assets {
        *counts.entry(asset.kind).or_default() += 1;
    }
    counts.into_iter().map(|(kind, count)| text_of(kind, count)).collect::<Vec<_>>().join(" · ")
}

enum Row {
    Heading(SharedString),
    /// The name and the folder it is in.
    Asset(SharedString, SharedString),
    Unnamed(SharedString),
}

fn rows(mut assets: Vec<Asset>) -> Vec<Row> {
    assets.sort_by(|left, right| (left.kind, &left.path).cmp(&(right.kind, &right.path)));
    let mut rows = Vec::new();
    for assets in assets.chunk_by(|left, right| left.kind == right.kind) {
        let kind = assets[0].kind;
        if kind == AssetKind::Unnamed {
            rows.push(Row::Unnamed(t!("desktop.pakContents.unnamedAssets", count = assets.len()).into()));
            continue;
        }
        rows.push(Row::Heading(text_of(kind, assets.len()).into()));
        rows.extend(assets.iter().map(|asset| {
            let (folder, name) = asset.path.rsplit_once('/').unwrap_or(("", &asset.path));
            Row::Asset(name.to_owned().into(), folder.to_owned().into())
        }));
    }
    rows
}

struct List {
    rows: Rc<Vec<Row>>,
    state: VirtualState,
}

/// Shows assets by kind on a sheet.
pub(super) fn open(title: String, subtitle: String, assets: Vec<Asset>, window: &mut Window, cx: &mut App) {
    let list = cx.new(|cx| List { rows: Rc::new(rows(assets)), state: VirtualState::new(cx) });
    Sheet::new(title).subtitle(subtitle).width(px(560.)).fill().body(list).open(window, cx);
}

impl List {
    fn row(&mut self, index: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let line = |text: SharedString| div().truncate().child(text);
        match self.rows.get(index) {
            Some(Row::Heading(text)) => div()
                .h_full()
                .px(px(4.))
                .flex()
                .items_end()
                .pb(px(6.))
                .text_size(text::SMALL)
                .text_color(tokens.fg3)
                .child(text.clone())
                .into_any_element(),
            Some(Row::Asset(name, folder)) => div()
                .id(index)
                .h_full()
                .px(px(4.))
                .flex()
                .flex_col()
                .justify_center()
                .tooltip(tooltip(format!("{folder}/{name}")))
                .child(line(name.clone()))
                .child(line(folder.clone()).text_size(text::SMALL).text_color(tokens.fg3))
                .into_any_element(),
            Some(Row::Unnamed(text)) => {
                div().px(px(4.)).pt(px(12.)).text_color(tokens.fg3).child(text.clone()).into_any_element()
            }
            None => div().into_any_element(),
        }
    }
}

impl Render for List {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows.clone();
        div().size_full().child(
            VirtualList::new("assets", &self.state, rows.len(), cx.processor(Self::row))
                .heights(move |index, _, _| if matches!(rows.get(index), Some(Row::Heading(_))) { HEADING } else { ROW }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Asset, AssetKind, rows, summary, text_of};

    #[test]
    fn a_list_is_told_by_kind_and_what_has_no_name_is_only_counted() {
        let asset = |path: &str, kind| Asset { path: path.into(), kind, ..Default::default() };
        let assets = [
            asset("/Game/a/T_1", AssetKind::Texture),
            asset("/Game/a/SK_Body", AssetKind::Mesh),
            asset("/Game/a/T_2", AssetKind::Texture),
            asset("", AssetKind::Unnamed),
        ];
        let expected = [(AssetKind::Mesh, 1), (AssetKind::Texture, 2), (AssetKind::Unnamed, 1)];
        assert_eq!(summary(&assets), expected.map(|(kind, count)| text_of(kind, count)).join(" · "));
        assert_eq!(rows(assets.into()).len(), 6);
    }
}
