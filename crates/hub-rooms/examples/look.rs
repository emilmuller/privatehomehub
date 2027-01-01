//! Writes a home as files that a page in a browser can draw: `look home.json folder [good | unlit]`.

use std::{fs, path::Path, time::Instant};

use anyhow::{Context, Result};
use hub_rooms::{Care, FaceKind, Home, Material, Model, Pattern, PieceKind};
use naga::{ShaderStage, back::glsl, proc::BoundsCheckPolicies, valid};
use serde_json::{Value, json};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let home = args.next().context("which home?")?;
    let folder = args.next().context("which folder?")?;
    let care = match args.next().as_deref() {
        Some("good") => Some(Care::GOOD),
        // Only what the light doesn't depend on.
        Some("unlit") => None,
        _ => Some(Care::QUICK),
    };
    let folder = Path::new(&folder);
    fs::create_dir_all(folder)?;
    let home: Home = serde_json::from_str(&fs::read_to_string(home)?)?;
    let start = Instant::now();
    let mut model = Model::new(&home);
    println!(
        "{} triangles, {} faces, {} pieces, light on {:?}",
        model.triangles.len(),
        model.faces.len(),
        model.pieces.len(),
        model.picture
    );
    println!("built after {:.2?}", start.elapsed());
    if let Some(care) = care {
        let picture = model.shine(&home, care);
        println!("lit after {:.2?}", start.elapsed());
        for (layer, name) in picture.layers.iter().zip(["day", "lamps1", "lamps2", "room"]) {
            let [wide, high] = picture.size;
            let image = image::RgbImage::from_raw(wide, high, layer.concat()).context("too few points")?;
            image.save(folder.join(format!("{name}.png")))?;
        }
    }
    fs::write(folder.join("corners.bin"), bytemuck::cast_slice(&model.corners))?;
    fs::write(folder.join("triangles.bin"), bytemuck::cast_slice(&model.triangles))?;
    let mut shader = json!({});
    for (name, stage) in [
        ("point", ShaderStage::Vertex),
        ("shade", ShaderStage::Fragment),
        ("sun_point", ShaderStage::Vertex),
        ("sun_shade", ShaderStage::Fragment),
    ] {
        shader[name] = translate(name, stage)?;
    }
    let about = json!({
        "clear_from": model.clear_from,
        "faces": faces(&model),
        "paints": paints(&model, &home),
        "pieces": model.pieces.iter().map(|piece| {
            let (kind, out) = match piece.kind {
                PieceKind::Rest => ("rest", None),
                PieceKind::Outer(out) => ("outer", Some(out)),
                PieceKind::Inner => ("inner", None),
                PieceKind::High => ("high", None),
                PieceKind::Hanging => ("hanging", None),
                PieceKind::Roof => ("roof", None),
                PieceKind::Ground => ("ground", None),
            };
            json!({ "floor": piece.floor, "kind": kind, "out": out, "rooms": piece.rooms, "at": piece.at })
        }).collect::<Vec<_>>(),
        "lights": model.lights.iter().map(|light| json!({ "floor": light.floor, "name": light.name, "bulbs": light.bulbs, "buttons": light.buttons })).collect::<Vec<_>>(),
        "floors": home.floors.iter().map(|floor| json!({
            "name": floor.name, "level": floor.level, "height": floor.height,
            "rooms": floor.rooms.iter().map(|room| json!({ "name": room.name, "corners": room.corners, "outside": room.outside, "dark": dark(floor, room) })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "ground": home.ground.iter().map(|ground| ground.corners.iter().map(|corner| corner.z).fold(f32::MIN, f32::max)).collect::<Vec<_>>(),
        "north": home.north,
        "names": model.paints,
        "spaces": model.spaces.iter().map(|space| json!([space.low, space.high, space.at, space.open])).collect::<Vec<_>>(),
        "materials": Material::PHOTOGRAPHED,
        "shader": shader,
    });
    fs::write(folder.join("about.json"), serde_json::to_string(&about)?)?;
    Ok(())
}

/// Whether a room has no window, so that one turns on its lamps also during the day.
fn dark(floor: &hub_rooms::Floor, room: &hub_rooms::Room) -> bool {
    let close = |at: glam::Vec2| {
        let next = room.corners.iter().skip(1).chain(room.corners.first());
        room.corners.iter().zip(next).any(|(&a, &b)| {
            let share = ((at - a).dot(b - a) / (b - a).length_squared().max(1e-6)).clamp(0., 1.);
            at.distance(a + (b - a) * share) < 0.4
        })
    };
    !floor.openings.iter().any(|opening| !opening.panes.is_empty() && close(opening.at))
}

fn faces(model: &Model) -> Vec<f32> {
    let lamp = |lamp: Option<u8>| lamp.map_or(-1., f32::from);
    let face = |face: &hub_rooms::Face| {
        let (kind, gap) = match face.kind {
            FaceKind::Plain => (0, [0.; 2]),
            FaceKind::Cap => (1, [0.; 2]),
            FaceKind::Lintel { from, to } => (2, [from, to]),
            FaceKind::Ceiling => (3, [0.; 2]),
            FaceKind::Joint => (4, [0.; 2]),
            FaceKind::Clear => (5, [if face.points[0] > 0 { 1. } else { 0. }, 0.]),
        };
        let mut row = vec![
            f32::from(face.paint),
            f32::from(face.piece),
            kind as f32,
            lamp(face.shines),
            gap[0],
            gap[1],
            f32::from(face.space),
            0.,
        ];
        row.extend(face.lamps.map(lamp));
        row.extend([0.; 2]);
        row
    };
    model.faces.iter().flat_map(face).collect()
}

fn paints(model: &Model, home: &Home) -> Vec<f32> {
    let linear = |hex: &str| {
        let value = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0xff_00_ff);
        [16, 8, 0].map(|shift| {
            let part = ((value >> shift) & 255) as f32 / 255.;
            if part <= 0.04045 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) }
        })
    };
    let paint = |name: &String| {
        let paint = home.paints.get(name).cloned().unwrap_or_else(|| {
            println!("there is no paint called {name:?}");
            hub_rooms::Paint { colour: "#ff00ff".into(), ..Default::default() }
        });
        let pattern = match paint.pattern {
            Pattern::Plain => 0.,
            Pattern::Wood => 1.,
            Pattern::Tiles => 2.,
            Pattern::Boards => 3.,
            Pattern::Panels => 4.,
            Pattern::RoofTiles => 5.,
            Pattern::Concrete => 6.,
            Pattern::Grass => 7.,
            Pattern::Stone => 8.,
            Pattern::Leaves => 9.,
        };
        let mut row = linear(&paint.colour).to_vec();
        row.push(paint.shine);
        row.extend(linear(paint.second.as_deref().unwrap_or(&paint.colour)));
        row.extend([pattern, paint.size.x, paint.size.y, paint.turned.to_radians(), paint.clear]);
        row.extend([paint.from.x, paint.from.y, 0., 0.]);
        let material = paint.material();
        let layer = Material::PHOTOGRAPHED.iter().position(|&one| one == material).map(|layer| layer as f32 + 1.);
        row.push(layer.unwrap_or(if material == Material::Metal { -1. } else { 0. }));
        row.extend(material.looks());
        row
    };
    model.paints.iter().flat_map(paint).collect()
}

/// The same drawing for a browser without WebGPU.
fn translate(name: &str, stage: ShaderStage) -> Result<Value> {
    let source = include_str!("../src/rooms.wgsl");
    let module = naga::front::wgsl::parse_str(source).map_err(|error| anyhow::anyhow!(error.emit_to_string(source)))?;
    let mut validator = valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::all());
    let info = validator.validate(&module).map_err(|error| anyhow::anyhow!(error.emit_to_string(source)))?;
    let options = glsl::Options {
        version: glsl::Version::Embedded { version: 300, is_webgl: true },
        writer_flags: glsl::WriterFlags::empty(),
        ..Default::default()
    };
    let pipeline = glsl::PipelineOptions { shader_stage: stage, entry_point: name.into(), multiview: None };
    let mut text = String::new();
    let mut writer = glsl::Writer::new(&mut text, &module, &info, &options, &pipeline, BoundsCheckPolicies::default())?;
    let known = writer.write()?;
    let textures = known.texture_mapping.iter().map(|(name, map)| {
        (name.clone(), json!(module.global_variables[map.texture].binding.map(|binding| binding.binding)))
    });
    let blocks = known.uniforms.values().cloned().collect::<Vec<_>>();
    Ok(json!({ "text": text, "textures": textures.collect::<serde_json::Map<_, _>>(), "blocks": blocks }))
}
