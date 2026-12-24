//! What `land.wgsl` needs to know.

use hub_themes::{Color, Falling, Land, Powder, Stands, Tree};

use crate::Shot;

/// What the shader calls `Land`: twenty times four numbers.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Numbers([[f32; 4]; 20]);

/// What `powder.wgsl` calls `Powder`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Thrown([[f32; 4]; 7]);

pub(crate) fn thrown(powder: &Powder, shot: &Shot) -> Thrown {
    let light = |color: Color| {
        let [r, g, b] = color.light();
        [r, g, b, 1.]
    };
    let [first, second, third, fourth] = powder.colors.map(light);
    let [frame, way] = frame(shot);
    Thrown([first, second, third, fourth, light(powder.behind), frame, way])
}

/// What every scene is told about the picture and whoever looks at it.
fn frame(shot: &Shot) -> [[f32; 4]; 2] {
    let wide = shot.size.0 as f32 / shot.size.1 as f32;
    // What there is to look at stands beside the words, or above them in a narrow window.
    let focus = if shot.is_wide() { wide * 0.5 } else { 0. };
    [[wide, shot.life, shot.lean[0], shot.lean[1]], [shot.arrived, shot.down, 2. / shot.size.1 as f32, focus]]
}

pub(crate) fn numbers(land: &Land, shot: &Shot) -> Numbers {
    let with = |color: Color, more: f32| {
        let [r, g, b] = color.light();
        [r, g, b, more]
    };
    // From 0 to 1, whatever somebody wrote.
    let part = |amount: f32| if amount.is_finite() { amount.clamp(0., 1.) } else { 0. };
    let place = |at: f32| if at.is_finite() { at.clamp(-1., 1.) } else { 0. };
    let yes = |is: bool| f32::from(u8::from(is));

    let [frame, way] = frame(shot);
    let wide = frame[0];
    let across = |x: f32| if shot.is_wide() { place(x) * wide } else { (place(x) - 0.5) * wide };

    let light = land.light;
    let trees = land.trees;
    let [first, second] = trees.map_or([land.near; 2], |trees| trees.colors);
    let falls = land.falls;
    let [falling, too] = falls.map_or([land.near; 2], |falls| falls.colors);
    let kind = falls.map_or(0., |falls| match falls.kind {
        Falling::Snow => 0.,
        Falling::Petals => 1.,
        Falling::Leaves => 2.,
        Falling::Fireflies => 3.,
    });
    let stands = |what| yes(land.stands == Some(what));
    Numbers([
        with(land.sky[0], part(land.stars)),
        with(land.sky[1], part(land.northern_lights)),
        with(land.sky[2], part(land.clouds)),
        [across(light.x), place(light.y), part(light.size), part(light.glow)],
        with(light.color, part(light.lit)),
        with(land.far, f32::from(land.ridges.clamp(2, 9))),
        with(land.near, part(land.steep)),
        with(land.ground, place(land.horizon).clamp(-0.7, 0.5)),
        with(first, trees.map_or(0., |trees| trees.size.clamp(0., 2.))),
        with(second, yes(trees.is_some_and(|trees| trees.kind == Tree::Round))),
        [part(land.mist), part(land.snow), yes(land.water.is_some()), place(land.water.unwrap_or(-1.)).max(-0.95)],
        with(falling, falls.map_or(0., |falls| part(falls.amount))),
        with(too, kind),
        with(land.lamps, 1.),
        with(land.bright[0], 0.),
        with(land.bright[1], 0.),
        [stands(Stands::Town), stands(Stands::Palace), stands(Stands::DecoratedTree), part(land.fireworks)],
        [yes(land.floating_lamps), yes(land.lanterns), part(land.flowers), f32::from(land.shape)],
        frame,
        way,
    ])
}
