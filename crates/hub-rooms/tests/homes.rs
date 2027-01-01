//! Builds made-up homes: a cottage with rooms under its roof, and a flat with one room and a slanted corner.

use anyhow::Result;
use glam::Vec3;
use hub_rooms::{Care, FaceKind, Home, Material, Model, PieceKind};

fn homes() -> Result<[Home; 2]> {
    let [cottage, flat] = [include_str!("../homes/cottage.json"), include_str!("../homes/flat.json")];
    Ok([serde_json::from_str(cottage)?, serde_json::from_str(flat)?])
}

/// The corners of all triangles of a paint, and which way they look.
fn painted<'a>(model: &'a Model, paint: &'a str) -> impl Iterator<Item = ([Vec3; 3], Vec3)> + 'a {
    let is_it = move |triangle: &&[u32; 3]| {
        let face = &model.faces[model.corners[triangle[0] as usize].face as usize];
        model.paints[usize::from(face.paint)] == paint
    };
    model.triangles.iter().filter(is_it).map(|triangle| {
        let [a, b, c] = triangle.map(|index| model.corners[index as usize].at);
        ([a, b, c], (b - a).cross(c - a) / 2.)
    })
}

#[test]
fn every_paint_is_known_and_every_corner_is_somewhere() -> Result<()> {
    for home in homes()? {
        let model = Model::new(&home);
        for paint in &model.paints {
            assert!(home.paints.contains_key(paint), "there is no paint called {paint:?}");
        }
        assert!(model.corners.iter().all(|corner| corner.at.is_finite()));
        assert!(model.triangles.len() > 500);
        for (index, triangle) in model.triangles.iter().enumerate() {
            let face = &model.faces[model.corners[triangle[0] as usize].face as usize];
            assert_eq!(face.kind == FaceKind::Clear, index >= model.clear_from, "what is clear comes last");
        }
    }
    Ok(())
}

#[test]
fn the_floor_is_as_large_as_the_rooms() -> Result<()> {
    let [cottage, flat] = homes()?;
    let floor = |home: &Home, paint: &str| {
        painted(&Model::new(home), paint).map(|(_, area)| area.z).filter(|area| *area > 0.).sum::<f32>()
    };
    // The bathroom, and the sill of its door as thick as the wall. The base of the kitchen has another paint.
    let bathroom = 2.2 * 2.0;
    assert!((floor(&flat, "tiles") - bathroom).abs() < 0.2, "{}", floor(&flat, "tiles"));
    let oak = floor(&cottage, "oak");
    // The living room and the rooms under the roof, without the hole above the stairs.
    let expected = 8.5 * 3.15 + 1.0 * 3.35 + (3.95 + 4.45) * 5.8 - 3.5 * 1.0;
    assert!((oak - expected).abs() < 1., "{oak} instead of {expected}");
    Ok(())
}

#[test]
fn walls_have_windows_and_end_at_the_roof() -> Result<()> {
    let [cottage, _] = homes()?;
    let model = Model::new(&cottage);
    // The front below the roof: a gate of 0.95 x 2.1 m and a window of 1.6 x 0.95 m are missing.
    let front = painted(&model, "facade")
        .filter(|(corners, area)| area.y < -1e-6 && corners.iter().all(|at| at.y.abs() < 0.01));
    let front = front.map(|(_, area)| -area.y).sum::<f32>();
    let high = 0.4 + 2.65 + 0.475;
    assert!((front - (9. * high - 0.95 * 2.1 - 1.6 * 0.95)).abs() < 0.1, "{front}");
    let highest = painted(&model, "facade").flat_map(|(corners, _)| corners).map(|at| at.z).fold(0., f32::max);
    assert!((highest - 5.75).abs() < 0.02, "the wall below the ridge ends at {highest}");
    let ceiling =
        painted(&model, "ceiling").filter(|(corners, area)| area.z < 0. && corners.iter().all(|at| at.z > 2.7));
    let slanted = ceiling.filter(|(_, area)| area.y.abs() > 0.1).count();
    assert!(slanted >= 4, "the ceiling follows the roof");
    Ok(())
}

#[test]
fn walls_can_be_cut_one_by_one() -> Result<()> {
    let [_, flat] = homes()?;
    let model = Model::new(&flat);
    let outer = model.pieces.iter().filter(|piece| matches!(piece.kind, PieceKind::Outer(_)));
    assert_eq!(outer.count(), 5, "one for each side of the house");
    assert!(model.pieces.iter().any(|piece| piece.kind == PieceKind::Inner && piece.rooms.len() >= 2));
    Ok(())
}

#[test]
fn a_lamp_lights_its_own_room() -> Result<()> {
    let [_, flat] = homes()?;
    let mut model = Model::new(&flat);
    let picture = model.shine(&flat, Care { sky: 12, lamps: 4, again: 6 });
    let lamp = model.lights.iter().position(|light| light.name == "Bathroom").map(|index| index as u8);
    // How bright a lamp is in the middle of a floor.
    let bright = |paint: &str| {
        let is_floor =
            |face: &&hub_rooms::Face| model.paints[usize::from(face.paint)] == paint && face.size.min_element() > 1.;
        let face = model.faces.iter().find(is_floor)?;
        let layer = face.lamps.iter().position(|other| *other == lamp)?;
        let [x, y] = [0, 1].map(|axis| face.spot[axis] + face.points[axis] / 2);
        Some(picture.layers[1 + layer / 3][(y * picture.size[0] + x) as usize][layer % 3])
    };
    assert!(bright("tiles").is_some_and(|bright| bright > 60), "{:?}", bright("tiles"));
    assert!(bright("oak").is_none_or(|bright| bright < 30), "{:?}", bright("oak"));
    Ok(())
}

#[test]
fn what_is_on_something_goes_away_with_it() -> Result<()> {
    let [_, mut flat] = homes()?;
    let paint = flat.paints["oak"].clone();
    for name in ["cupboard", "oven", "beam"] {
        flat.paints.insert(name.into(), paint.clone());
    }
    let middle =
        flat.floors[0].rooms[0].corners.iter().sum::<glam::Vec2>() / flat.floors[0].rooms[0].corners.len() as f32;
    let thing = |paint: &str, at: [f32; 2], size: [f32; 3]| {
        let at = [middle.x, middle.y + at[0], at[1]];
        serde_json::from_value(serde_json::json!({ "is": "box", "at": at, "size": size, "paint": paint }))
    };
    let high = flat.floors[0].height;
    flat.floors[0].things = vec![
        // The order doesn't matter.
        thing("oven", [-0.32, 1.2], [0.5, 0.02, 0.5])?,
        thing("cupboard", [0., 0.], [0.6, 0.6, 2.2])?,
        thing("beam", [1.5, high - 0.3], [2., 0.2, 0.5])?,
    ];
    let model = Model::new(&flat);
    let piece = |paint: &str| {
        let face = model.faces.iter().find(|face| model.paints[usize::from(face.paint)] == paint);
        face.map(|face| (face.piece, model.pieces[usize::from(face.piece)].kind))
    };
    assert!(piece("cupboard").is_some_and(|(_, kind)| kind == PieceKind::High));
    assert_eq!(piece("oven"), piece("cupboard"));
    assert!(piece("beam").is_some_and(|(_, kind)| kind == PieceKind::Hanging));
    Ok(())
}

#[test]
fn a_sink_leaves_a_hole_in_the_worktop() -> Result<()> {
    let [_, mut flat] = homes()?;
    let paint = flat.paints["oak"].clone();
    for name in ["worktop", "sink"] {
        flat.paints.insert(name.into(), paint.clone());
    }
    flat.floors[0].things = serde_json::from_value(serde_json::json!([
        { "is": "basin", "at": [2, 2, 0.9], "size": [0.5, 0.4, 0.2], "round": 0.05, "paint": "sink", "drain": "sink" },
        { "is": "box", "at": [2, 2, 0], "size": [2, 0.6, 0.9], "paint": "worktop" },
    ]))?;
    let model = Model::new(&flat);
    let top = |paint: &str| {
        let up = painted(&model, paint).filter(|(at, area)| area.z > 0. && at.iter().all(|at| at.z > 0.89));
        up.map(|(_, area)| area.z).sum::<f32>()
    };
    let hole = 0.5 * 0.4;
    assert!((top("worktop") - (2. * 0.6 - hole)).abs() < 0.01, "{}", top("worktop"));
    let bottom = painted(&model, "sink").filter(|(at, area)| area.z > 0. && at.iter().all(|at| at.z < 0.75));
    assert!(bottom.map(|(_, area)| area.z).sum::<f32>() > hole * 0.6);
    Ok(())
}

#[test]
fn railings_that_meet_share_a_post() -> Result<()> {
    let [_, mut flat] = homes()?;
    flat.paints.insert("rail".into(), flat.paints["oak"].clone());
    let rail = |along: serde_json::Value| serde_json::json!({ "is": "railing", "at": [0, 0, 0], "along": along, "high": 1, "bars": "upright", "paint": "rail" });
    flat.floors[0].things = serde_json::from_value(serde_json::json!([
        rail(serde_json::json!([[1, 1, 0], [3, 1, 0]])),
        rail(serde_json::json!([[3, 1, 0], [3, 3, 0], [1, 3, 0]])),
    ]))?;
    let model = Model::new(&flat);
    // Each post ends above the handrails, with two triangles.
    let tops = painted(&model, "rail").filter(|(at, _)| at.iter().all(|at| at.z > 1.03)).count();
    assert_eq!(tops, 4 * 2);
    Ok(())
}

#[test]
fn a_column_holds_the_railing_that_ends_at_it() -> Result<()> {
    let [_, mut flat] = homes()?;
    for name in ["rail", "column"] {
        flat.paints.insert(name.into(), flat.paints["oak"].clone());
    }
    flat.floors[0].things = serde_json::from_value(serde_json::json!([
        { "is": "railing", "at": [0, 0, 0], "along": [[1, 1, 0], [3, 1, 0]], "high": 1, "bars": "upright", "paint": "rail" },
        { "is": "box", "at": [1, 1, 0], "size": [0.2, 0.2, 2], "paint": "column" },
    ]))?;
    let model = Model::new(&flat);
    let tops = painted(&model, "rail").filter(|(at, _)| at.iter().all(|at| at.z > 1.03)).count();
    assert_eq!(tops, 2);
    Ok(())
}

#[test]
fn a_door_has_a_handle_on_both_sides() -> Result<()> {
    let [_, mut flat] = homes()?;
    flat.paints.insert("brass".into(), flat.paints["oak"].clone());
    let door = flat.floors[0].openings.iter_mut().find(|opening| opening.leaf.is_some()).expect("a door");
    door.open = None;
    door.grip = Some("brass".into());
    let middle = door.at;
    let model = Model::new(&flat);
    let handles = || painted(&model, "brass").flat_map(|(at, _)| at).filter(|at| (0.95..1.15).contains(&at.z));
    let sides = |far: fn(Vec3, glam::Vec2) -> f32| {
        handles().map(|at| far(at, middle)).fold([0_f32; 2], |[a, b], far| [a.min(far), b.max(far)])
    };
    let thick = [sides(|at, middle| at.x - middle.x), sides(|at, middle| at.y - middle.y)];
    // Across the wall, they come out about as far on both sides.
    assert!(thick.iter().any(|[a, b]| (a + b).abs() < 0.01 && (0.05..0.1).contains(b)), "{thick:?}");
    Ok(())
}

#[test]
fn a_drain_lies_in_the_floor() -> Result<()> {
    let [_, mut flat] = homes()?;
    for name in ["plate", "slot"] {
        flat.paints.insert(name.into(), flat.paints["oak"].clone());
    }
    for smooth in [false, true] {
        flat.floors[0].things = serde_json::from_value(serde_json::json!([
            { "is": "drain", "at": [2, 2, 0], "size": [0.15, 0.15], "paint": "plate", "gap": "slot", "smooth": smooth },
        ]))?;
        let model = Model::new(&flat);
        for paint in ["plate", "slot"] {
            let mut corners = painted(&model, paint).flat_map(|(at, _)| at).peekable();
            assert!(corners.peek().is_some());
            assert!(corners.all(|at| at.z.abs() < 0.015 && (at.truncate() - 2.).abs().max_element() < 0.081));
        }
    }
    Ok(())
}

#[test]
fn nothing_is_above_a_low_wall_beside_stairs() -> Result<()> {
    let room = |x: [f32; 2]| serde_json::json!({ "name": "Room", "corners": [[x[0], 0.3], [x[1], 0.3], [x[1], 3], [x[0], 3]], "floor": "oak", "walls": "oak" });
    let outline = [[0., 0.], [8.3, 0.], [8.3, 3.3], [0., 3.3]];
    let home: Home = serde_json::from_value(serde_json::json!({
        "floors": [
            { "name": "Below", "level": 0, "height": 2.4, "outlines": [outline], "facade": "oak", "rooms": [room([0.3, 4.]), room([4.1, 8.])],
              "openings": [{ "kind": "gap", "at": [4.05, 1.65], "wide": 2.7, "from": 1, "to": 2.4 }] },
            { "name": "Above", "level": 2.7, "height": 2.4, "outlines": [outline], "facade": "oak", "rooms": [room([0.3, 8.])],
              "holes": [[[2, 0.3], [6, 0.3], [6, 3], [2, 3]]] },
        ],
        "paints": { "oak": { "colour": "#a08050" } },
    }))?;
    let model = Model::new(&home);
    let in_the_way = model.triangles.iter().filter(|triangle| {
        let middle = triangle.iter().map(|&index| model.corners[index as usize].at).sum::<Vec3>() / 3.;
        (3.9..4.2).contains(&middle.x) && (0.4..2.9).contains(&middle.y) && (1.05..2.65).contains(&middle.z)
    });
    assert_eq!(in_the_way.count(), 0);
    Ok(())
}

#[test]
fn a_terrace_can_be_lower_than_the_floor() -> Result<()> {
    let [mut cottage, _] = homes()?;
    cottage.floors[0].rooms.iter_mut().filter(|room| room.outside).for_each(|room| room.lower = 0.3);
    let model = Model::new(&cottage);
    let heights = |up: f32| {
        let level = painted(&model, "deck").filter(move |(_, area)| area.z * up > 1e-3);
        level
            .flat_map(|(corners, _)| corners.map(|at| at.z))
            .fold([f32::MAX, f32::MIN], |[low, high], z| [low.min(z), high.max(z)])
    };
    let [top, bottom] = [heights(1.), heights(-1.)];
    assert!(top.iter().all(|z| (z + 0.3).abs() < 1e-3), "{top:?}");
    assert!(bottom.iter().all(|z| (z + 0.45).abs() < 1e-3), "{bottom:?}");
    Ok(())
}

#[test]
fn a_moulding_is_only_below_a_level_ceiling() -> Result<()> {
    let [mut cottage, mut flat] = homes()?;
    for home in [&mut cottage, &mut flat] {
        home.paints.insert("moulding".into(), home.paints["white"].clone());
        home.floors
            .iter_mut()
            .flat_map(|floor| &mut floor.rooms)
            .for_each(|room| room.cornice = Some("moulding".into()));
    }
    let high = flat.floors[0].height;
    let model = Model::new(&flat);
    assert!(painted(&model, "moulding").count() > 20);
    let corners = painted(&model, "moulding").flat_map(|(corners, _)| corners);
    assert!(corners.into_iter().all(|at| at.z > high - 0.05 && at.z < high + 1e-3));
    // The rooms under the roof have slanted walls at the ceiling.
    let model = Model::new(&cottage);
    let level = cottage.floors[1].level;
    assert!(painted(&model, "moulding").all(|(corners, _)| {
        let [low, high] = corners.iter().fold([f32::MAX, f32::MIN], |[low, high], at| [low.min(at.z), high.max(at.z)]);
        high - low < 0.05 && (high < level || low > level + 1.)
    }));
    Ok(())
}

#[test]
fn cupboards_can_have_columns_of_different_widths() -> Result<()> {
    let [_, mut flat] = homes()?;
    flat.paints.insert("front".into(), flat.paints["oak"].clone());
    flat.floors[0].things = serde_json::from_value(serde_json::json!([
        { "is": "cupboards", "at": [3, 2, 0], "size": [1.8, 0.6, 0.9], "paint": "front", "top": null, "columns": [{ "wide": 2, "rows": [1] }, 2] },
    ]))?;
    let model = Model::new(&flat);
    let front = |from: f32, to: f32| {
        let inside = painted(&model, "front").filter(move |(corners, area)| {
            area.y.abs() > area.x.abs().max(area.z.abs()) && corners.iter().all(|at| at.x > from && at.x < to)
        });
        inside
            .flat_map(|(corners, _)| corners)
            .fold([f32::MAX, f32::MIN], |[low, high], at| [low.min(at.x), high.max(at.x)])
    };
    // 1.2 m and 0.6 m, whichever side the first one is on.
    let sides = [front(2.05, 3.35), front(2.65, 3.95)].map(|[from, to]| to - from);
    assert!(sides.iter().any(|wide| (1.1..1.21).contains(wide)), "{sides:?}");
    Ok(())
}

#[test]
fn one_sees_through_a_clear_paint() -> Result<()> {
    let [_, mut flat] = homes()?;
    let mut paint = flat.paints["oak"].clone();
    paint.clear = 0.5;
    flat.paints.insert("screen".into(), paint);
    flat.floors[0].things = serde_json::from_value(serde_json::json!([
        { "is": "box", "at": [3, 2, 0], "size": [1, 0.01, 2], "paint": "screen" },
    ]))?;
    let model = Model::new(&flat);
    let screen = model.faces.iter().filter(|face| model.paints[usize::from(face.paint)] == "screen");
    let kinds = screen.map(|face| face.kind).collect::<Vec<_>>();
    assert!(kinds.contains(&FaceKind::Clear) && !kinds.contains(&FaceKind::Plain), "{kinds:?}");
    Ok(())
}

#[test]
fn the_eaves_go_on_above_a_lower_roof() -> Result<()> {
    let room = |y: [f32; 2]| serde_json::json!({ "name": "Room", "corners": [[0.3, y[0]], [4, y[0]], [4, y[1]], [0.3, y[1]]], "floor": "oak", "walls": "oak" });
    let flat = |y: [f32; 2], z: f32, edge: &str| serde_json::json!({ "corners": [[0, y[0], z], [4.3, y[0], z], [4.3, y[1], z], [0, y[1], z]], "thick": 0.2, "paint": "oak", "edge": edge });
    // A house that ends at 5 m, with a garage behind it that is not as high.
    let home: Home = serde_json::from_value(serde_json::json!({
        "floors": [{ "name": "House", "level": 0, "height": 2.4, "facade": "oak",
            "outlines": [[[0, 0], [4.3, 0], [4.3, 10], [0, 10]]], "rooms": [room([0.3, 4.7]), room([5.3, 9.7])] }],
        "roofs": [flat([0., 5.5], 5., "eaves"), flat([5., 10.], 2.8, "oak")],
        "paints": { "oak": { "colour": "#a08050" }, "eaves": { "colour": "#a08050" } },
    }))?;
    let model = Model::new(&home);
    let below = painted(&model, "eaves").filter(|(_, area)| area.z < -1e-4).map(|(_, area)| -area.z).sum::<f32>();
    assert!((below - 4.3 * 0.5).abs() < 0.05, "{below}");
    Ok(())
}

#[test]
fn walls_end_at_a_roof_that_is_nearly_flat() -> Result<()> {
    let home: Home = serde_json::from_value(serde_json::json!({
        "floors": [{ "name": "Garage", "level": 0, "height": 2.4, "facade": "facade",
            "outlines": [[[0, 0], [4.3, 0], [4.3, 5], [0, 5]]],
            "rooms": [{ "name": "Room", "corners": [[0.3, 0.3], [4, 0.3], [4, 4.7], [0.3, 4.7]], "floor": "oak", "walls": "oak" }] }],
        "roofs": [{ "corners": [[0, 0, 2.7], [4.3, 0, 3], [4.3, 5, 3], [0, 5, 2.7]], "thick": 0.2, "paint": "oak", "edge": "oak" }],
        "paints": { "oak": { "colour": "#a08050" }, "facade": { "colour": "#a08050" } },
    }))?;
    let model = Model::new(&home);
    let top = painted(&model, "facade").flat_map(|(corners, _)| corners).map(|corner| corner.z).fold(0., f32::max);
    assert!((top - 2.8).abs() < 0.01, "{top}");
    Ok(())
}

#[test]
fn a_lamp_that_shines_all_over_has_its_own_paint() -> Result<()> {
    let [_, mut flat] = homes()?;
    flat.paints.insert("feathers".into(), flat.paints["oak"].clone());
    for (kind, own) in [("ball", true), ("shade", false)] {
        flat.floors[0].lamps = serde_json::from_value(serde_json::json!([
            { "name": "Lamp", "kind": kind, "at": [[4, 2, 2]], "size": 0.5, "paint": "feathers" },
        ]))?;
        let model = Model::new(&flat);
        let shines = model.faces.iter().filter(|face| face.shines.is_some());
        let paints = shines.map(|face| model.paints[usize::from(face.paint)].as_str()).collect::<Vec<_>>();
        assert!(!paints.is_empty() && paints.iter().all(|paint| (*paint == "feathers") == own), "{kind}: {paints:?}");
    }
    Ok(())
}

#[test]
fn a_lantern_has_its_bulb_between_its_bars() -> Result<()> {
    let [_, mut flat] = homes()?;
    flat.paints.insert("iron".into(), flat.paints["oak"].clone());
    flat.floors[0].lamps = serde_json::from_value(serde_json::json!([
        { "name": "Lantern", "kind": "lantern", "at": [[4, 2, 1.5]], "size": 0.3, "paint": "iron" },
    ]))?;
    let model = Model::new(&flat);
    let around = |paint: &str| {
        let corners = painted(&model, paint).flat_map(|(corners, _)| corners);
        corners.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), at| (low.min(at), high.max(at)))
    };
    let (box_, bulb) = (around("iron"), around("bulb"));
    assert!(bulb.0.cmpgt(box_.0).all() && bulb.1.cmplt(box_.1).all(), "{bulb:?} isn't in {box_:?}");
    // Only thin bars stand in front of the bulb.
    for (corners, _) in painted(&model, "iron").filter(|(corners, _)| corners.iter().all(|at| at.y < bulb.0.y)) {
        let [low, high] = [Vec3::min, Vec3::max].map(|pick| corners.into_iter().reduce(pick).unwrap_or_default());
        let beside_it = low.z < bulb.1.z && high.z > bulb.0.z;
        assert!(!beside_it || high.x - low.x < 0.01, "{low} to {high} covers the bulb");
    }
    assert_eq!(model.lights.len(), 1);
    Ok(())
}

#[test]
fn stairs_end_at_the_edge_of_the_floor() -> Result<()> {
    let [_, mut flat] = homes()?;
    flat.paints.insert("step".into(), flat.paints["oak"].clone());
    flat.floors[0].things = serde_json::from_value(serde_json::json!([
        { "is": "stairs", "at": [0, 0, 0], "from": [3, 2, 0], "to": [5, 2, 1.6], "wide": 1, "steps": 8, "paint": "step", "open": true },
    ]))?;
    let model = Model::new(&flat);
    let mut tops = painted(&model, "step").filter(|(_, area)| area.z > 0.01).map(|(at, _)| at[0].z).collect::<Vec<_>>();
    tops.sort_by(f32::total_cmp);
    tops.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    // The floor itself is the last of the eight steps.
    let steps = tops.iter().filter(|z| (*z / 0.2 - (*z / 0.2).round()).abs() < 0.06).count();
    assert!(steps >= 7 && tops.iter().all(|z| *z < 1.6 + 0.01), "{tops:?}");
    Ok(())
}

#[test]
fn what_shines_mirrors_its_own_room() -> Result<()> {
    for home in homes()? {
        let model = Model::new(&home);
        let rooms = home.floors.iter().flat_map(|floor| &floor.rooms).filter(|room| !room.outside).count();
        assert_eq!(model.spaces.len(), rooms);
        for space in &model.spaces {
            assert!(space.low.cmplt(space.at).all() && space.at.cmplt(space.high).all(), "{space:?}");
            let [first, many] = space.open.map(usize::from);
            assert!(first > 0 && many > 0 && first + many <= rooms + 1);
            // They all know of each other.
            assert!(model.spaces[first - 1..first - 1 + many].iter().all(|other| other.open == space.open));
        }
        for triangle in &model.triangles {
            let corners = triangle.map(|index| model.corners[index as usize]);
            let face = &model.faces[corners[0].face as usize];
            if face.kind == FaceKind::Ceiling && face.space > 0 {
                let space = &model.spaces[usize::from(face.space) - 1];
                let middle = corners.iter().map(|corner| corner.at).sum::<Vec3>() / 3.;
                assert!((middle - space.low).truncate().min_element() > -0.5, "{middle} is not in {space:?}");
                assert!((space.high - middle).truncate().min_element() > -0.5, "{middle} is not in {space:?}");
            }
        }
        // Somebody who looks out of a window sees the room behind them in it.
        let windows = model.faces.iter().filter(|face| {
            face.kind == FaceKind::Clear && matches!(model.pieces[usize::from(face.piece)].kind, PieceKind::Outer(_))
        });
        assert!(windows.clone().count() > 0 && windows.clone().all(|face| face.space > 0));
    }
    Ok(())
}

#[test]
fn a_material_follows_from_the_pattern_unless_it_is_named() -> Result<()> {
    let mut home = homes()?[1].clone();
    let paint = home.paints.values_mut().find(|paint| paint.material.is_none()).expect("a paint without a material");
    let usual = paint.material();
    let other = if usual == Material::Metal { Material::Oak } else { Material::Metal };
    paint.material = Some(other);
    assert_eq!(paint.material(), other);
    for material in Material::PHOTOGRAPHED {
        assert!(material.looks()[0] > 0., "{material:?} needs a size");
    }
    Ok(())
}
