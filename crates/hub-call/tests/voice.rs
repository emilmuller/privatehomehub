//! Voices through a network that loses, delays and mixes up packets.

use std::{collections::BTreeMap, f32::consts::TAU};

use hub_call::voice::{Hearing, Listener, Speaker, Way};
use hub_sound::{FRAME, Frame, RATE};

/// Something with the melody of a voice: a tone with overtones that rises, falls and pauses.
fn hum(seconds: usize) -> Vec<Frame> {
    let mut turn = 0_f32;
    let samples = (0..seconds * RATE).map(|n| {
        let time = n as f32 / RATE as f32;
        turn += (140. + 30. * (time * 3.).sin()) / RATE as f32;
        let loudness = (time * TAU * 1.5).sin().max(0.) * 0.1;
        (1..12).map(|over| (turn * over as f32 * TAU).sin() / over as f32).sum::<f32>() * loudness
    });
    let samples: Vec<f32> = samples.collect();
    samples.as_chunks::<FRAME>().0.to_vec()
}

/// Sends ten seconds, and loses that share of the packets, three in a row.
fn send(way: Way) -> (Hearing, f32) {
    let sound = hum(10);
    let (mut speaker, mut listener) = (Speaker::new(way).unwrap(), Listener::new());
    let mut chance = fastrand::Rng::with_seed(7);
    let (mut on_the_way, mut lost, mut heard) = (BTreeMap::new(), 0, Vec::new());
    for (now, piece) in sound.iter().enumerate() {
        if let Some(packet) = speaker.say(piece).unwrap() {
            if lost == 0 && chance.f32() < f32::from(way.loss) / 300. {
                lost = 3;
            }
            if lost > 0 {
                lost -= 1;
            } else {
                on_the_way.insert((now + 2 + chance.usize(0..3), packet.number), packet);
            }
        }
        while let Some(packet) = on_the_way.first_entry().filter(|packet| packet.key().0 <= now) {
            listener.arrived(&packet.remove()).unwrap();
        }
        heard.extend(listener.hear());
    }
    let power = |sound: &[f32]| sound.iter().map(|x| x * x).sum::<f32>() / sound.len() as f32;
    (listener.hearing(), power(&heard) / power(sound.as_flattened()))
}

#[test]
fn a_good_line_adds_little_delay_and_nothing_made_up() {
    let (hearing, loudness) = send(Way::default());
    assert!(hearing.waits <= 60 && hearing.made_up < 0.01, "{hearing:?}");
    assert!((0.8..1.2).contains(&loudness), "{loudness}");
}

#[test]
fn what_gets_lost_comes_back_from_what_follows() {
    let bare = send(Way { loss: 20, ..Way::default() }).0;
    let told_again = send(Way { loss: 20, past: 50, ..Way::default() }).0;
    assert!(told_again.made_up < bare.made_up / 3., "{told_again:?} instead of {bare:?}");
}
