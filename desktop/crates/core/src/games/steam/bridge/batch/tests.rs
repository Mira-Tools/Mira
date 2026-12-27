use super::*;

fn status(id: &str, app: Option<u32>) -> SteamGameStatus {
    SteamGameStatus {
        game_id: id.into(),
        steam_root: Some(r"D:\Steam".into()),
        game_path: Some(format!(r"D:\Fixture\{id}.exe")),
        client_ready: true,
        app_id: app,
        account_known: app.is_some(),
        owned: app.is_some(),
        metadata_ready: app.is_some(),
        ..Default::default()
    }
}

fn requests(states: &[SteamGameStatus]) -> Vec<GameRequest<'_>> {
    states.iter().map(|s| GameRequest { game_id: &s.game_id, ..Default::default() }).collect()
}

#[test]
fn one_batch_keeps_bindings_installs_new_ones_and_enables_shared_timing() -> Result<()> {
    let mut config = Config::default();
    config.set(
        "games",
        json!([
            {"id": "endfield", "gamePath": "existing.exe", "primaryLoader":"efmr"},
            {"id": "zzz", "steamRecordTime":false},
            {"id": "arknights", "gamePath":"other.exe", "steamController":false},
            {"id": "silver-palace", "dualSenseXInput":true, "steamInput":false, "custom":32},
            {"id": "honkai-star-rail", "hidden":true},
        ]),
    );
    let mut existing = status("endfield", Some(4732690));
    existing.installed = true;
    existing.phase = Some("enabled".into());
    let mut missing = status("honkai-star-rail", None);
    missing.client_ready = false;
    missing.game_path = None;
    let states =
        [existing, status("zzz", Some(4162040)), status("arknights", None), status("silver-palace", None), missing];
    let plan = Plan::build(requests(&states), &states, &config)?;
    assert_eq!(plan.keep, ["endfield"]);
    assert_eq!(plan.count(), 4);
    assert_eq!(plan.bind.len(), 1);
    assert_eq!(plan.bind[0].app_id, Some(4162040));
    assert_eq!(plan.shared, ["arknights", "silver-palace"]);
    assert_eq!(plan.missing, ["honkai-star-rail"]);
    let preview = plan.preview(&states, &Shared::Ready);
    assert!(preview.detail.contains("4162040") && preview.detail.contains("480"));
    assert_eq!(preview.cancel_id, 0);
    plan.save(&mut config)?;
    for id in ["endfield", "zzz", "arknights", "silver-palace"] {
        assert!(config.game(id).unwrap().flag(RECORD_TIME, false));
    }
    assert_eq!(config.game("endfield").unwrap().text("gamePath"), "existing.exe");
    assert!(!config.game("arknights").unwrap().flag("steamController", true));
    let silver = config.game("silver-palace").unwrap();
    assert!(silver.flag("dualSenseXInput", false) && !silver.flag("steamInput", true));
    assert_eq!(silver.value("custom"), &json!(32));
    assert_eq!(silver.text("gamePath"), r"D:\Fixture\silver-palace.exe");
    assert!(!config.game("honkai-star-rail").unwrap().has(RECORD_TIME));
    Ok(())
}

#[test]
fn shared_only_batches_do_not_require_a_store_app_and_never_take_an_occupied_id() -> Result<()> {
    let mut owned_elsewhere = status("unowned", Some(91));
    owned_elsewhere.owned = false;
    let mut broken = status("damaged", None);
    broken.installed = true;
    broken.phase = Some("prepared".into());
    let mut ambiguous = status("edition", None);
    ambiguous.choice_required = true;
    let states = [
        status("plain", None),
        owned_elsewhere,
        ambiguous,
        status("same-id-a", Some(44)),
        status("same-id-b", Some(44)),
        broken,
    ];
    let plan = Plan::build(requests(&states), &states, &Config::default())?;
    assert!(plan.bind.is_empty());
    assert_eq!(plan.shared, ["plain", "unowned", "edition", "same-id-a", "same-id-b"]);
    assert_eq!(plan.check, ["damaged"]);
    Ok(())
}

#[test]
fn spacewar_setup_is_shared_and_never_rewrites_a_configured_account() -> Result<()> {
    let mut timing = SteamTiming { app_id: 480, ..Default::default() };
    let check = |state: &SteamTiming| Shared::from_status(state.clone());
    assert!(matches!(check(&timing)?, Shared::Pending(_)));
    timing.installed = true;
    assert_eq!(check(&timing)?, Shared::Setup);
    timing.running = true;
    assert!(matches!(check(&timing)?, Shared::Pending(_)));
    timing.configured = true;
    assert_eq!(check(&timing)?, Shared::Ready);
    timing.app_id = 4732690;
    assert!(check(&timing).is_err());
    Ok(())
}
