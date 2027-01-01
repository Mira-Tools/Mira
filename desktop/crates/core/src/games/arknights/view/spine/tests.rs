use super::{
    atlas::{AtlasFile, PageFile, RegionFile},
    data::{SkeletonData, Turn},
    skeleton::Skeleton,
    *,
};
use crate::prelude::*;
use std::sync::Arc;

fn near(actual: f64, expected: f64, what: &str) {
    assert!((actual - expected).abs() < 1e-3, "{what}: {actual} != {expected}");
}

fn region(name: &str, x: f64, width: f64, height: f64) -> RegionFile {
    RegionFile { name: name.into(), x, width, height, original_width: width, original_height: height, ..Default::default() }
}

fn rig(skeleton: &Value) -> Skeleton {
    rig_on(skeleton, RegionFile { rotate: Turn::Quarter, ..region("a", 0., 2., 4.) })
}

fn rig_on(skeleton: &Value, region: RegionFile) -> Skeleton {
    let atlas = AtlasFile { pages: vec![PageFile { width: 8., height: 8. }], regions: vec![region] };
    let skeleton = serde_json::from_value(skeleton.clone()).unwrap();
    Skeleton::new(Arc::new(SkeletonData::new(skeleton, atlas, &[(8, 8)], None, None).unwrap()))
}

/// Writes a model with one page the way the tools hand one over.
fn model(folder: &Path, skeleton: &Value, atlas: &str, page: &image::RgbaImage) -> ModelFiles {
    let mut skeleton = skeleton.clone();
    skeleton["skeleton"] = json!({ "spine": "3.8.99" });
    std::fs::write(folder.join("skeleton.json"), skeleton.to_string()).unwrap();
    std::fs::write(folder.join("own.atlas"), atlas).unwrap();
    page.save(folder.join("page.png")).unwrap();
    let pages = vec![Page { path: folder.join("page.png"), is_page: true, ..Default::default() }];
    ModelFiles {
        skeleton: folder.join("skeleton.json"),
        atlases: vec![AtlasFiles { file: folder.join("own.atlas"), pages }],
        ..Default::default()
    }
}

/// An arm and a hand at a right angle to the root, with a mesh on it.
fn arm() -> Value {
    json!({
        "bones": [
            { "name": "root" },
            { "name": "arm", "parent": "root", "x": 10, "rotation": 90, "length": 10 },
            { "name": "hand", "parent": "arm", "x": 10, "length": 10 },
            { "name": "target", "parent": "root", "x": 15, "y": 5 }
        ],
        "slots": [{ "name": "back", "bone": "root", "attachment": "mesh" }, { "name": "front", "bone": "root" }],
        "skins": [{ "name": "default", "attachments": { "back": { "mesh": {
            "type": "mesh", "path": "a", "uvs": [0, 0, 1, 0, 0, 1], "triangles": [0, 1, 2], "vertices": [0, 0, 1, 0, 0, 1]
        } } } }],
        "animations": {
            "turn": { "bones": { "arm": { "rotate": [{ "time": 0, "angle": 0 }, { "time": 1, "angle": 90 }] } } },
            "bend": {
                "deform": { "default": { "back": { "mesh": [{ "time": 0, "offset": 2, "vertices": [5, 5] }] } } },
                "drawOrder": [{ "time": 0, "offsets": [{ "slot": "back", "offset": 1 }] }]
            }
        }
    })
}

fn pose(skeleton: &mut Skeleton, animation: &str, time: f64) {
    let at = skeleton.data.animations.iter().position(|own| own.name == animation);
    skeleton.pose(at, time);
}

/// Where a bone starts and where a bone of the length 10 ends.
fn reach(skeleton: &Skeleton, bone: usize) -> [f64; 4] {
    let world = skeleton.bones[bone].world;
    [world.x, world.y, world.x + world.a * 10., world.y + world.c * 10.]
}

#[test]
fn bones_follow_their_parents_and_turn_from_the_setup_pose() {
    let mut rig = rig(&arm());
    rig.pose(None, 0.);
    near(reach(&rig, 2)[1], 10., "setup y");
    assert_eq!(rig.data.animations[0].duration, 1.);
    pose(&mut rig, "turn", 1.);
    near(reach(&rig, 2)[0], 0., "turned x");
    pose(&mut rig, "turn", 0.5);
    near(reach(&rig, 2)[0], 10. + 10. * 135f64.to_radians().cos(), "halfway x");
}

#[test]
fn an_animation_without_length_applies_its_keys_at_the_start() {
    let mut json = arm();
    json["ik"] = json!([{ "name": "reach", "bones": ["arm", "hand"], "target": "target", "mix": 0 }]);
    json["animations"]["Default"] = json!({
        "bones": { "arm": { "rotate": [{ "angle": 90 }] }, "target": { "translate": [{ "x": 1, "y": 2 }] } },
        "ik": { "reach": [{ "mix": 1, "bendPositive": false }] }
    });
    let mut rig = rig(&json);
    pose(&mut rig, "Default", 0.);
    let [.., x, y] = reach(&rig, 2);
    near(x, 16., "the chain reaches the moved target");
    near(y, 7., "the chain reaches the moved target");
}

#[test]
fn a_chain_without_ik_strength_follows_the_animated_first_bone() {
    let mut json = arm();
    json["bones"].as_array_mut().unwrap().push(json!({ "name": "fingers", "parent": "hand", "x": 5 }));
    json["ik"] = json!([{ "name": "reach", "bones": ["arm", "hand"], "target": "target" }]);
    json["animations"]["turn"]["ik"] = json!({ "reach": [{ "time": 0, "mix": 0 }] });
    let mut rig = rig(&json);
    rig.pose(None, 0.);
    near(reach(&rig, 2)[2], 15., "within reach");
    for time in [0., 0.5, 1., 0.25] {
        pose(&mut rig, "turn", time);
        let angle = (1. + time) * std::f64::consts::FRAC_PI_2;
        near(reach(&rig, 4)[0], 10. + 15. * angle.cos(), "hand x");
        near(reach(&rig, 4)[1], 15. * angle.sin(), "hand y");
    }
}

#[test]
fn curves_follow_ten_straight_segments() {
    let mut json = arm();
    json["animations"]["ease"] = json!({ "bones": { "arm": { "translate": [
        { "time": 0, "curve": [0, 1, 0, 1] }, { "time": 1, "x": 10 }
    ] } } });
    let mut rig = rig(&json);
    pose(&mut rig, "ease", 0.0045);
    near(reach(&rig, 1)[0], 10. + 10. * (0.271 + 0.488) / 2., "eased x");
}

#[test]
fn chains_on_paths_reach_the_end_and_fold_along_the_start() {
    let line = |points: [f64; 12]| {
        json!({ "line": { "type": "path", "vertexCount": 6, "constantSpeed": true, "vertices": points } })
    };
    let mut json = arm();
    json["slots"][1]["attachment"] = json!("line");
    json["path"] = json!([{ "name": "sleeve", "bones": ["arm"], "target": "front", "spacingMode": "percent", "spacing": 1, "rotateMode": "chainScale" }]);
    json["skins"][0]["attachments"]["front"] = line([-1., -1., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4.]);
    let mut whole = rig(&json);
    whole.pose(None, 0.);
    near(reach(&whole, 2)[0], 3., "the end of the path");
    json["path"] = json!([{ "name": "fold", "bones": ["arm"], "target": "front", "positionMode": "percent", "position": 0.5,
        "spacingMode": "length", "spacing": -12, "rotateMode": "chainScale" }]);
    json["skins"][0]["attachments"]["front"] = line([-4., 0., 0., 0., 4., 0., 8., 0., 12., 0., 16., 0.]);
    let mut folded = rig(&json);
    folded.pose(None, 0.);
    near(reach(&folded, 1)[0], 6., "the middle of the path");
    near(reach(&folded, 2)[0], 8., "forward where the chain folds");
}

#[test]
fn tiny_axes_scale_up_again_and_collapsed_limbs_stay_finite() {
    let mut json = arm();
    json["bones"][1]["scaleX"] = json!(1e-7);
    json["transform"] = json!([{ "name": "follow", "bones": ["arm"], "target": "target", "rotateMix": 0, "translateMix": 0, "scaleMix": 1, "shearMix": 0 }]);
    let mut tiny = rig(&json);
    tiny.pose(None, 0.);
    near(reach(&tiny, 2)[1], 10., "the arm expands with the target");
    json["bones"][0]["scaleX"] = json!(0);
    json["bones"][1]["scaleX"] = json!(1);
    json["transform"] = json!([]);
    json["ik"] = json!([{ "name": "reach", "bones": ["arm", "hand"], "target": "target" }]);
    let mut collapsed = rig(&json);
    collapsed.pose(None, 0.);
    assert!((0..4).all(|bone| reach(&collapsed, bone).iter().all(|value| value.is_finite())));
}

#[test]
fn meshes_take_deform_keys_and_order_keys_move_slots() {
    let mut rig = rig(&arm());
    let uvs: Vec<f32> = rig.data.attachments[0].uvs.iter().map(|value| (value * 1000.).round() / 1000.).collect();
    assert_eq!(uvs, [0., 0.25, 0., 0., 0.5, 0.25]);
    pose(&mut rig, "bend", 0.);
    let mut points = Vec::new();
    rig.attachment_vertices(0, 0, &mut points);
    for (point, expected) in points.iter().zip([0., 0., 6., 5., 0., 1.]) {
        near((*point).into(), expected, "a deformed point");
    }
    assert_eq!(rig.shown().map(|shown| shown.slot).collect::<Vec<_>>(), [1, 0]);
    rig.pose(None, 0.);
    assert_eq!(rig.shown().map(|shown| shown.slot).collect::<Vec<_>>(), [0, 1]);
}

/// A picture of distinct texels is packed turned each way. Drawn as a region and as a mesh,
/// every texel must come back where it was.
#[test]
fn regions_turned_by_any_quarter_come_back_as_they_were() {
    const W: usize = 3;
    const H: usize = 2;
    for turn in [0, 90, 180, 270] {
        let packed = |i: usize, j: usize| match turn {
            90 => (j, W - 1 - i),
            180 => (W - 1 - i, H - 1 - j),
            270 => (H - 1 - j, i),
            _ => (i, j),
        };
        let (w, h) = (W as f64 / 2., H as f64 / 2.);
        let rotate = match turn {
            90 => Turn::Quarter,
            180 => Turn::Half,
            270 => Turn::ThreeQuarters,
            _ => Turn::None,
        };
        let region = RegionFile { y: 1., rotate, ..region("r", 1., W as f64, H as f64) };
        let rig = rig_on(
            &json!({
                "bones": [{ "name": "root" }],
                "slots": [{ "name": "region", "bone": "root", "attachment": "r" }, { "name": "mesh", "bone": "root", "attachment": "m" }],
                "skins": [{ "name": "default", "attachments": {
                    "region": { "r": { "width": W, "height": H } },
                    "mesh": { "m": { "type": "mesh", "path": "r", "uvs": [0, 1, 0, 0, 1, 0, 1, 1], "triangles": [0, 1, 2, 0, 2, 3],
                        "vertices": [-w, -h, -w, h, w, h, w, -h] } }
                } }]
            }),
            region,
        );
        for attachment in &rig.data.attachments {
            // Bottom left, top left, top right, bottom right.
            let corner = |at: usize| [f64::from(attachment.uvs[at * 2]), f64::from(attachment.uvs[at * 2 + 1])];
            let (origin, up, right) = (corner(0), corner(1), corner(3));
            for (i, j) in (0..W).flat_map(|i| (0..H).map(move |j| (i, j))) {
                let (s, t) = ((i as f64 + 0.5) / W as f64, 1. - (j as f64 + 0.5) / H as f64);
                let texel = [0, 1].map(|axis| {
                    let at = origin[axis] + s * (right[axis] - origin[axis]) + t * (up[axis] - origin[axis]);
                    (at * 8.).floor() as usize - 1
                });
                assert_eq!((texel[0], texel[1]), packed(i, j), "turned {turn}: texel {i},{j}");
            }
        }
    }
}

#[test]
fn a_clip_wraps_what_is_drawn_until_its_slot() {
    let mut json = arm();
    json["slots"] = json!([
        { "name": "clip", "bone": "root", "attachment": "outline" }, { "name": "back", "bone": "root", "attachment": "mesh" },
        { "name": "front", "bone": "root", "attachment": "mesh", "blend": "additive" }
    ]);
    let mesh = json["skins"][0]["attachments"]["back"].clone();
    json["skins"][0]["attachments"]["front"] = mesh;
    json["skins"][0]["attachments"]["clip"] =
        json!({ "outline": { "type": "clipping", "end": "back", "vertexCount": 4, "vertices": [0, 0, 4, 0, 4, 4, 0, 4] } });
    let folder = tempfile::tempdir().unwrap();
    let atlas = "\npage.png\nformat: RGBA8888\na\n  rotate: false\n  xy: 0, 0\n  size: 2, 4\n  orig: 2, 4\n  offset: 0, 0\n  index: -1\n";
    let files = model(folder.path(), &json, atlas, &image::RgbaImage::new(8, 8));
    let files = ModelFiles { role: Some(crate::games::arknights::preview::Role::Front), ..files };
    let mut player = SpinePlayer::new(SpineModel::open(&files).unwrap());
    let geometry = player.frame();
    let kinds: Vec<_> = geometry.draws.iter().map(|draw| (draw.kind, draw.indices.len())).collect();
    let mesh = |blend| (DrawKind::Triangles { page: 0, blend }, 3);
    assert_eq!(kinds, [(DrawKind::ClipStart, 6), mesh(Blend::Normal), (DrawKind::ClipEnd, 0), mesh(Blend::Additive)]);
    // What lies beside the region of a small figure stays hidden.
    assert_eq!(geometry.vertices[4].bounds, [0., 0., 0.25, 0.5]);
    let first = geometry.vertices.clone();
    assert_eq!(player.frame().vertices, first);
    player.set_animation("bend");
    assert_ne!(player.frame().vertices, first);
    player.set_animation("turn");
    assert_eq!(player.frame().vertices, first);
    let mut other = SpinePlayer::new(player.model().clone());
    assert_eq!(other.bounds(), player.bounds());
    assert_eq!(other.frame().vertices, first);
}

#[test]
fn small_figures_list_their_pose_first_and_open_moving() {
    use crate::games::arknights::preview::Role;
    let choose = |names: &[(&'static str, f64)], role| {
        let animations: Vec<_> =
            names.iter().map(|(name, duration)| AnimationInfo { name: (*name).into(), duration: *duration, events: Vec::new() }).collect();
        let (order, initial) = player::animation_choices(&animations, Some(role));
        (order.into_iter().map(|at| names[at].0).collect::<Vec<_>>(), initial.map(|at| names[at].0))
    };
    let all = [("Attack", 3.), ("Default", 0.), ("Idle", 3.), ("Relax", 3.)];
    for (role, initial) in [(Role::Battle, "Idle"), (Role::Front, "Idle"), (Role::Back, "Idle"), (Role::Build, "Relax")] {
        assert_eq!(choose(&all, role), (vec!["Default", "Attack", "Idle", "Relax"], Some(initial)));
    }
    assert_eq!(choose(&all, Role::Dynamic).1, Some("Idle"));
    assert_eq!(choose(&all[..2], Role::Front).1, Some("Default"));
    assert_eq!(choose(&[("Idle", 0.), ("Default", 1.)], Role::Front).1, Some("Default"));
    assert_eq!(choose(&[("Default", 0.), ("Loop", 2.)], Role::Dynamic).1, Some("Loop"));
}

#[test]
fn a_drawn_model_shows_its_texture_the_right_way_up() {
    let folder = tempfile::tempdir().unwrap();
    // The left half of the page is red above green, the right half half-transparent blue.
    let page = image::RgbaImage::from_fn(16, 8, |x, y| {
        image::Rgba(if x >= 8 { [0, 0, 255, 128] } else if y < 4 { [255, 0, 0, 255] } else { [0, 255, 0, 255] })
    });
    let quad = |x: f64| json!({ "width": 80, "height": 80, "x": x });
    let skeleton = json!({
        "bones": [{ "name": "root" }],
        "slots": [{ "name": "below", "bone": "root", "attachment": "left" }, { "name": "above", "bone": "root", "attachment": "right" }],
        "skins": [{ "name": "default", "attachments": { "below": { "left": quad(0.) }, "above": { "right": quad(40.) } } }]
    });
    let atlas = "page.png\nsize: 16,8\nleft\nbounds: 0,0,8,8\nright\nbounds: 8,0,8,8\n";
    let files = model(folder.path(), &skeleton, atlas, &page);
    let settings = ModelSettings { view: Some([-40., -40., 80., 40.]), ..Default::default() };
    let picture = draw_model(SpineModel::open(&ModelFiles { settings, ..files }).unwrap(), 60, false).unwrap();
    assert_eq!(picture.dimensions(), (60, 40));
    let pixel = |x, y| picture.get_pixel(x, y).0;
    assert_eq!((pixel(5, 5), pixel(5, 35)), ([255, 0, 0, 255], [0, 255, 0, 255]));
    assert_eq!(pixel(30, 5), [127, 0, 128, 255], "half covered by blue");
    assert_eq!(pixel(55, 20), [0, 0, 255, 128], "blue alone keeps its colour");
}

#[test]
fn an_animation_goes_over_into_the_next_one() {
    let mut json = arm();
    json["slots"][1]["attachment"] = Value::Null;
    json["skins"][0]["attachments"]["front"] = json!({ "a": { "width": 2, "height": 4 } });
    json["animations"] = json!({
        "from": { "bones": {
            "arm": { "rotate": [{ "angle": 170 }] }, "hand": { "translate": [{ "x": 8 }] }
        }, "slots": { "front": { "attachment": [{ "name": "a" }] } } },
        "to": { "bones": { "arm": { "rotate": [{ "angle": -170 }, { "time": 2, "angle": -170 }] }, "target": { "translate": [{ "y": 4 }] } } }
    });
    let folder = tempfile::tempdir().unwrap();
    let files = model(folder.path(), &json, "page.png\na\nbounds: 0,0,2,4\n", &image::RgbaImage::new(8, 8));
    let settings = ModelSettings { mix: 0.4, mixes: vec![("to".into(), "from".into(), 0.)], ..Default::default() };
    let mut player = SpinePlayer::new(SpineModel::open(&ModelFiles { settings, ..files }).unwrap());
    let shown = |player: &mut SpinePlayer| {
        let drawn = player.frame().vertices.len();
        let bones: Vec<_> = player.bones().collect();
        let turned = |bone: [[f32; 2]; 2]| f64::from(bone[1][1] - bone[0][1]).atan2((bone[1][0] - bone[0][0]).into()).to_degrees();
        (turned(bones[1]).rem_euclid(360.), bones[3][0][1], drawn)
    };
    player.set_animation("from");
    let (angle, target, drawn) = shown(&mut player);
    near(angle, 260., "the old animation");
    assert_eq!((target, drawn), (5., 7), "the slot of the old animation is drawn");
    player.change_animation("to", true);
    player.pass(0.1, 0.1);
    let (angle, target, drawn) = shown(&mut player);
    near(angle, 265., "a quarter of the shorter way around");
    assert_eq!((target, drawn), (6., 3), "what is shown changes at once");
    player.pass(0.5, 0.4);
    let (angle, target, _) = shown(&mut player);
    near(angle, 280., "the new animation");
    assert_eq!((target, player.is_mixing()), (9., false));
    player.change_animation("from", true);
    assert!(!player.is_mixing(), "this pair is not mixed");
}

/// A binary skeleton of one bone with a mesh of three points and an animation that turns it.
fn binary() -> Vec<u8> {
    let text = |text: &str| [&[text.len() as u8 + 1], text.as_bytes()].concat();
    let numbers = |values: &[f32]| values.iter().flat_map(|value| value.to_be_bytes()).collect::<Vec<u8>>();
    [
        text("hash"), text("3.8.99"), numbers(&[0.; 4]), vec![0],
        [vec![2], text("mesh"), text("a")].concat(),
        // Two bones: rotation, x, y, scales, shears, length.
        [vec![2], text("root"), numbers(&[0., 0., 0., 1., 1., 0., 0., 0.]), vec![0, 0]].concat(),
        [text("arm"), vec![0], numbers(&[90., 5., 0., 1., 1., 0., 0., 10.]), vec![0, 0]].concat(),
        [vec![1], text("front"), vec![1], vec![255, 0, 0, 255], vec![255; 4], vec![1, 0]].concat(),
        vec![0, 0, 0],
        // The default skin: slot 0 has one mesh that hangs on both bones.
        vec![1, 0, 1, 1, 0, 2, 2, 255, 255, 255, 255, 3],
        numbers(&[0., 0., 1., 0., 0., 1.]),
        vec![3, 0, 0, 0, 1, 0, 2, 1],
        [vec![1, 0], numbers(&[0., 0., 1.]), vec![1, 1], numbers(&[2., 0., 1.]), vec![1, 1], numbers(&[0., 2., 1.])].concat(),
        vec![3],
        vec![0, 0],
        // One animation with two keys of a turn.
        [vec![1], text("turn"), vec![0, 1, 1, 1, 0, 2], numbers(&[0., 0.]), vec![0], numbers(&[1., 90.])].concat(),
        vec![0, 0, 0, 0, 0, 0],
    ]
    .concat()
}

#[test]
fn a_binary_skeleton_plays_and_a_damaged_one_is_refused() {
    let read = |data: &[u8]| {
        let atlas = AtlasFile { pages: vec![PageFile { width: 8., height: 8. }], regions: vec![region("a", 0., 2., 4.)] };
        SkeletonData::new(file::read(data)?, atlas, &[(8, 8)], None, None)
    };
    let whole = binary();
    let mut rig = Skeleton::new(Arc::new(read(&whole).unwrap()));
    rig.pose(Some(0), 1.);
    let mut points = Vec::new();
    rig.attachment_vertices(0, 0, &mut points);
    for (point, expected) in points.iter().zip([0., 0., 3., 0., 5., -2.]) {
        near((*point).into(), expected, "a point on the turned arm");
    }
    for size in 0..whole.len() {
        assert!(read(&whole[..size]).is_err(), "cut at {size}");
    }
    // None of these may end the program, whatever they are taken for.
    for at in 0..whole.len() {
        for value in [0, 1, 127, 128, 255] {
            let mut damaged = whole.clone();
            damaged[at] = value;
            if let Ok(data) = read(&damaged) {
                let mut rig = Skeleton::new(Arc::new(data));
                for animation in 0..rig.data.animations.len() {
                    rig.pose(Some(animation), 0.5);
                }
            }
        }
    }
}

#[test]
fn a_model_that_asks_for_too_much_is_refused() {
    let refused = |skeleton: Value| {
        let skeleton = serde_json::from_value(skeleton).unwrap();
        SkeletonData::new(skeleton, AtlasFile::default(), &[], None, None).is_err()
    };
    let with_mesh = |mesh: Value, animations: Value| {
        json!({
            "bones": [{ "name": "root" }], "slots": [{ "name": "s", "bone": "root", "attachment": "x" }],
            "skins": [{ "name": "default", "attachments": { "s": { "x": mesh } } }], "animations": animations
        })
    };
    let mesh = |uvs: usize, triangles: Value, vertices: Value| json!({ "type": "mesh", "uvs": vec![0.5; uvs], "triangles": triangles, "vertices": vertices });
    let plain = json!([0, 0, 9, 0, 0, 9]);
    assert!(!refused(with_mesh(mesh(6, json!([0, 1, 2]), plain.clone()), json!({}))));
    assert!(refused(with_mesh(mesh(6, json!([0, 1, 60000]), plain), json!({}))), "a missing corner");
    assert!(refused(with_mesh(mesh(6, json!([]), json!([1, 70, 0, 0, 1, 1, 0, 9, 0, 1, 1, 0, 0, 9, 1])), json!({}))), "a missing bone");
    let keys = json!({ "a": { "deform": { "default": { "s": { "x": vec![json!({ "time": 0 }); 20_000] } } } } });
    assert!(refused(with_mesh(mesh(8000, json!([]), json!(vec![1.; 8000])), keys)), "deform keys");
    // A chain of bones is as deep as it likes.
    let bones: Vec<_> = (0..100_000).map(|at: u32| json!({ "name": at.to_string(), "parent": at.checked_sub(1).map(|at| at.to_string()) })).collect();
    let chain = json!({ "bones": bones, "ik": [{ "name": "k", "bones": ["1"], "target": "99999" }] });
    let data = SkeletonData::new(serde_json::from_value(chain).unwrap(), AtlasFile::default(), &[], None, None).unwrap();
    Skeleton::new(Arc::new(data)).pose(None, 0.);
}
