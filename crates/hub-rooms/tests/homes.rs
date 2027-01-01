//! Builds made-up homes: a cottage with rooms under its roof, and a flat with one room and a slanted corner.

use anyhow::Result;
use glam::Vec3;
use hub_rooms::{Care, FaceKind, Home, Model, PieceKind};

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
