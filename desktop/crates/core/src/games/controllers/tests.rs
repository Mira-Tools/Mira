use super::super::definitions::{BUILTIN_GAMES, WUTHERING_WAVES};
use super::*;
use crate::support::testing;
use ControllerField::*;

fn game(id: &str) -> GameConfig {
    let mut game = GameConfig::default();
    game.set("id", id);
    game
}

#[test]
fn only_silver_palace_accepts_sony_settings_even_if_another_game_has_those_fields() {
    for id in BUILTIN_GAMES.iter().map(|game| game.id).chain(["custom"]) {
        let mut game = game(id);
        let read = |game: &GameConfig| ControllerSettings::from_game(game, false);
        assert_eq!(read(&game).route(), Routing::Default);
        assert!(read(&game).steam_input);
        for field in [DualSense, DualSenseEdge] {
            assert_eq!(field.check(id).is_ok(), id == SILVER_PALACE);
            game.set(field.key(), true);
        }
        assert_eq!(read(&game).direct().any(), id == SILVER_PALACE);
        assert_eq!(read(&game).sony.is_some(), id == SILVER_PALACE);
        game.set(SteamController.key(), true);
        assert_eq!(read(&game).route(), Routing::Steam);
        assert!(!read(&game).direct().steam);
        game.set(SteamInput.key(), false);
        assert_eq!(read(&game).route(), Routing::Direct);
        assert!(read(&game).direct().steam);
    }
}

#[test]
fn updates_are_per_game_and_per_device_and_preserve_the_chosen_input_method() -> Result<()> {
    let _guard = testing::exclusive();
    let old = config::current();
    config::update(|c| {
        c.set(
            "games",
            json!([
                {"id": SILVER_PALACE, "custom": 42},
                {"id": WUTHERING_WAVES}
            ]),
        );
        Ok(())
    })?;
    let result = (|| -> Result<()> {
        let ds = set(SILVER_PALACE, DualSense, true)?.settings.direct();
        assert!(ds.accepts(Device::DualSense) && !ds.accepts(Device::Edge));
        set(SILVER_PALACE, DualSenseEdge, true)?;
        let dse = set(SILVER_PALACE, DualSense, false)?.settings.direct();
        assert!(!dse.accepts(Device::DualSense) && dse.accepts(Device::Edge));
        assert!(set(WUTHERING_WAVES, DualSenseEdge, true).is_err());
        set(WUTHERING_WAVES, SteamInput, false)?;
        assert_eq!(routing(WUTHERING_WAVES), Routing::Default);
        let wuwa = set(WUTHERING_WAVES, SteamController, true)?;
        assert!(wuwa.settings.direct().steam && wuwa.settings.sony.is_none());
        assert!(!set(WUTHERING_WAVES, SteamController, false)?.settings.steam_input);
        let sp = settings::settings_game(Some(SILVER_PALACE))?;
        assert!(sp.flag(DualSenseEdge.key(), false) && !sp.flag(SteamController.key(), false));
        assert_eq!(sp.value("custom"), &json!(42));
        Ok(())
    })();
    config::update(|config| {
        *config = (*old).clone();
        Ok(())
    })?;
    result
}

#[test]
fn endfield_uses_exactly_one_steam_controller_reader_and_no_new_sony_settings() {
    let mut game = game(ENDFIELD);
    game.set(SteamController.key(), true);
    game.set(SteamInput.key(), false);
    let efmr = ControllerSettings::from_game(&game, true);
    assert!(efmr.efmr && efmr.sony.is_none() && !efmr.direct().any());
    let efmi = ControllerSettings::from_game(&game, false);
    assert!(efmi.direct().steam);
    assert!(!efmi.direct().accepts(Device::Edge));
}

#[test]
fn active_efmr_locks_the_common_choices_without_erasing_them() -> Result<()> {
    let _guard = testing::exclusive();
    let old = config::current();
    config::update(|c| {
        c.set(
            "games",
            json!([{
                "id": ENDFIELD, "primaryLoader": "efmr", "steamController": true, "steamInput": false
            }]),
        );
        Ok(())
    })?;
    let result = (|| -> Result<()> {
        assert!(status(ENDFIELD)?.settings.efmr);
        assert!(set(ENDFIELD, SteamInput, true).is_err());
        assert!(set(ENDFIELD, SteamController, false).is_err());
        settings::update_game(ENDFIELD, |game| game.set("primaryLoader", "efmi"))?;
        let common = status(ENDFIELD)?.settings;
        assert!(!common.efmr && common.direct().steam);
        Ok(())
    })();
    config::update(|c| {
        *c = (*old).clone();
        Ok(())
    })?;
    result
}
