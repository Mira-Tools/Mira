//! The service with the real tools and the installed game, which is only read. No game runs: the
//! runtime is a stand-in that takes every patch. It needs
//!
//! - `ARKNIGHTS_TOOLS`: a command that is the worker, its parts separated by `|`, such as
//!   `python.exe|…\python\worker.py`
//! - `ARKNIGHTS_GAME`: the path of `Arknights.exe`
//!
//! `cargo test -p qaqr-core --lib real_tools -- --ignored --nocapture`

use std::{
    fs,
    io::Write as _,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Instant,
};

use super::{
    super::{
        GAME, enhance, files, layout,
        names::{Names, Outfit},
        preview_worker, problems,
        testing::Library,
        worker::fake::{self, Tools},
    },
    *,
};
use crate::prelude::*;

const OPERATOR: &str = "阿米娅";
const ID: &str = "char_002_amiya";

#[derive(Default)]
struct Game {
    running: bool,
    last_patch: String,
}

struct Real {
    command: Vec<String>,
    game: Mutex<Game>,
    bundles: PathBuf,
    /// Action and seconds of every request that did not go to tools that stay.
    times: Mutex<Vec<(String, f32)>>,
}

impl Tools for Real {
    fn capabilities(&self) -> Vec<&'static str> {
        vec![
            "manifest-error-v1",
            "explicit-resources-v1",
            "serve-all-v1",
            "skeleton-check-v1",
            "incremental-bundle-build-v10",
            "bundle-variants-v1",
            "launch-state-v1",
            "texture-store-v1",
            "enhance-v1",
            "partial-bindings-v1",
            "matching-bundle-files-v1",
        ]
    }

    fn serve(&self) -> Option<Command> {
        let mut command = Command::new(&self.command[0]);
        command.args(&self.command[1..]).arg("--serve");
        Some(command)
    }

    fn native(&self, _: &[&str]) -> Result<Value> {
        Ok(json!({ "success": true }))
    }

    fn worker(&self, request: &Value) -> Result<Value> {
        let began = Instant::now();
        let mut child = Command::new(&self.command[0])
            .args(&self.command[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdin.take().unwrap().write_all(request.to_string().as_bytes())?;
        let output = child.wait_with_output()?;
        let action = request["action"].as_str().unwrap_or("analyze");
        let kind = if request["patch"] == true {
            "patch"
        } else if request["dryRun"] == true {
            "plan"
        } else {
            action
        };
        self.times.lock().unwrap().push((kind.to_owned(), began.elapsed().as_secs_f32()));
        serde_json::from_slice(&output.stdout).with_context(|| String::from_utf8_lossy(&output.stderr).into_owned())
    }

    fn process(&self) -> Option<u32> {
        self.game.lock().unwrap().running.then_some(1)
    }

    fn runtime(&self, request: &str) -> Result<Value> {
        let mut game = self.game.lock().unwrap();
        match request {
            "" => {}
            "?launch" => game.last_patch.clear(),
            patch => {
                let text = fs::read_to_string(patch)?;
                ensure!(text.starts_with("QAQR-ARKNIGHTS-PATCH\t1"), "no patch: {text}");
                for row in text.lines().filter(|line| line.starts_with("BUNDLE")) {
                    let file = Path::new(patch).with_file_name("").join(row.split('\t').nth(2).unwrap());
                    ensure!(file.is_file(), "missing: {}", file.display());
                }
                game.last_patch = patch.to_owned();
            }
        }
        Ok(
            json!({ "success": true, "protocol": 2, "pid": 1, "manifest": self.bundles.join("manifest.tsv"), "lastPatch": game.last_patch }),
        )
    }
}

#[test]
#[ignore = "needs the tools and the installed game"]
fn versions_of_an_operator_are_imported_built_switched_and_enlarged() {
    let (Ok(command), Ok(game)) = (std::env::var("ARKNIGHTS_TOOLS"), std::env::var("ARKNIGHTS_GAME")) else {
        panic!("ARKNIGHTS_TOOLS and ARKNIGHTS_GAME");
    };
    let library = Library::new();
    let bundles = library.root.join("PC-Bundles");
    let outfit = Outfit { name_zh: "原皮".into(), aliases: vec![ID.into()], ..Outfit::default() };
    let names = Names {
        operators: [(ID.to_owned(), OPERATOR.to_owned())].into(),
        sections: [(OPERATOR.to_owned(), vec![outfit])].into(),
        index: None,
    };
    let real = Arc::new(Real {
        command: command.split('|').map(str::to_owned).collect(),
        game: Mutex::default(),
        bundles: bundles.clone(),
        times: Mutex::default(),
    });
    fake::set(Some((real.clone(), Arc::new(names))));
    config::update(|config| {
        config.set("arknightsLegacyDataRoot", &library.root);
        config.set("games", json!([{ "id": GAME, "modFolderPath": library.mods, "gamePath": game }]));
        Ok(())
    })
    .unwrap();
    ready().unwrap();
    let bundle = format!("chararts/{ID}.ab");
    // Two versions of the operator's battle model and artwork: the game's own, made darker.
    for (version, factor) in [("A", 2u16), ("B", 3)] {
        for part in [format!("{bundle}::battle::{ID}"), format!("{bundle}::illustration::{ID}_2")] {
            let kind = part.split("::").nth(1).unwrap();
            let folder = library.mods.join(layout::INCOMING).join(OPERATOR).join(format!("{kind}{version}"));
            fs::create_dir_all(folder.parent().unwrap()).unwrap();
            let request =
                json!({ "action": "export", "gamePath": game, "bundle": bundle, "part": part, "output": folder });
            let answer = real.worker(&request).unwrap();
            assert_eq!(answer["success"], true, "{answer}");
            for file in fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().path()) {
                if file.extension().is_some_and(|kind| kind == "png") {
                    let mut picture = image::open(&file).unwrap().to_rgba8();
                    picture.pixels_mut().for_each(|pixel| {
                        pixel.0[..3].iter_mut().for_each(|own| *own = (u16::from(*own) * factor / 4) as u8)
                    });
                    picture.save(&file).unwrap();
                }
            }
            let imported = prepare_imported_mod(&folder, false).unwrap();
            println!("imported {:?}", describe_versions(&imported.installed));
            assert!(!imported.installed.is_empty() && imported.unavailable.is_empty());
        }
    }
    let versions = layout::all_versions(&library.mods).unwrap();
    let name = |kind: &str, version: &str| {
        let own = versions.iter().find(|it| it.mod_name.contains(kind) && it.mod_name.ends_with(&format!("{version}")));
        ModName::new(OPERATOR, own.unwrap_or_else(|| panic!("{kind} {version} in {versions:?}")).mod_name.clone())
    };
    let pick = |names: &[ModName]| {
        let mut request = UseVersions { r#use: names.to_vec(), ..UseVersions::default() };
        loop {
            match use_versions(request.clone()).unwrap() {
                UseOutcome::Done { reload, reload_error, .. } => {
                    assert_eq!(reload_error, None);
                    return reload;
                }
                UseOutcome::Confirm { approval, .. } => request.approval = Some(approval),
            }
        }
    };
    pick(&[name("战斗", "A"), name("立绘", "A")]);
    let timed = |label: &str, action: &mut dyn FnMut()| {
        let began = Instant::now();
        action();
        println!("{label}: {:.2} s", began.elapsed().as_secs_f32());
    };
    timed("first build", &mut || {
        let prepared = prepare_loader().unwrap();
        println!(
            "{} bundles, {} made, skipped {:?}",
            prepared.bundle_count, prepared.built_count, prepared.skipped_mods
        );
        assert!(prepared.skipped_mods.is_empty() && prepared.bundle_count == 1);
    });
    timed("unchanged", &mut || assert!(prepare_loader().unwrap().cached));
    assert!(problems::list().iter().all(|problem| !problem.kind.needs_attention()));
    real.game.lock().unwrap().running = true;
    timed("switch to B", &mut || assert_eq!(pick(&[name("战斗", "B")]).bundle_count, 1));
    timed("back to A", &mut || assert!(pick(&[name("战斗", "A")]).auto_reloaded));
    timed("to B again", &mut || assert!(pick(&[name("战斗", "B")]).auto_reloaded));
    real.game.lock().unwrap().running = false;
    timed("build for B", &mut || assert!(!prepare_loader().unwrap().cached));
    // A bundle under any name becomes versions of the parts it changes.
    let built = walkdir::WalkDir::new(&bundles).into_iter().flatten().map(walkdir::DirEntry::into_path);
    let built = built.filter(|file| !file.starts_with(bundles.join("reloads"))).find(|file| files::holds_bundle(file));
    let packed = library.mods.join(layout::INCOMING).join("其他").join("packed");
    fs::create_dir_all(&packed).unwrap();
    fs::copy(built.unwrap(), packed.join("packed")).unwrap();
    timed("import of a bundle", &mut || {
        let imported = prepare_imported_mod(&packed, false).unwrap();
        println!("{:?} {:?}", describe_versions(&imported.installed), imported.unavailable.len());
        assert!(!imported.installed.is_empty());
    });
    let status = enhance::status();
    println!("pages to enlarge: {}, {} MB", status.left, status.needed_bytes >> 20);
    assert!(status.left > 0);
    enhance::set_paused(false).unwrap();
    let began = Instant::now();
    while enhance::status().left > 0 && began.elapsed().as_secs() < 90 {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    println!("enlarged in {:.1} s: {:?}", began.elapsed().as_secs_f32(), enhance::status());
    // The library takes them in by itself, since no game runs.
    timed("build with enlarged pages", &mut || {
        let began = Instant::now();
        while enhance::status().ready > 0 && began.elapsed().as_secs() < 60 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let (status, prepared) = (enhance::status(), prepare_loader().unwrap());
        println!("{} made, cached {}, {status:?}", prepared.built_count, prepared.cached);
        assert!(prepared.cached && status.ready == 0 && status.left == 0 && status.error.is_none());
    });
    // A switch while no game runs: only what it changed is looked at, enlarged and taken in.
    let settled = || {
        let began = Instant::now();
        let busy = |it: &enhance::EnhanceStatus| it.preparing || it.running || it.left + it.ready > 0;
        while busy(&enhance::status()) || super::state::is_busy() {
            assert!(began.elapsed().as_secs() < 120, "{:?}", enhance::status());
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    real.times.lock().unwrap().clear();
    timed("switch without a game", &mut || {
        pick(&[name("战斗", "A")]);
        settled();
    });
    timed("and back, with nothing left to enlarge", &mut || {
        pick(&[name("战斗", "B")]);
        settled();
    });
    println!("requests of these: {:?}", real.times.lock().unwrap());
    println!("store: {} MB", enhance::cache_bytes() >> 20);
    // A damaged file costs its own Mod and no other.
    let damaged = layout::all_versions(&library.mods).unwrap().into_iter().find(|it| it.enabled).unwrap();
    let page = walkdir::WalkDir::new(&damaged.path).into_iter().flatten().map(walkdir::DirEntry::into_path);
    let page = page.filter(|file| file.extension().is_some_and(|kind| kind == "png")).next().unwrap();
    fs::write(page, "no picture").unwrap();
    on_mods_changed(GAME);
    timed("build with a damaged Mod", &mut || {
        let prepared = prepare_loader().unwrap();
        println!("skipped {:?}", prepared.skipped_mods);
        assert!(prepared.skipped_mods.len() == 1 && prepared.bundle_count == 1);
        let problems = problems::list();
        assert!(problems[0].version.mod_name == damaged.mod_name && problems[0].kind.needs_attention(), "{problems:?}");
    });
    println!("requests: {:?}", real.times.lock().unwrap());
    println!("models: {:?}", fs::read_to_string(library.root.join("model-findings.json")).map(|text| text.len()));
    preview_worker::stop();
    fake::set(None);
}
