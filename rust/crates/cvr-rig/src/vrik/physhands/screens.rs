//! THE TOUCH SCREENS THE FINGERTIP WORKS (the fork's). The world touch names each one it has listed near the eyes; in front
//! of it a hand's shapes meet no group a static shape of the world has, its fingers bend on nothing and its grip does not
//! hold on: a lift's call panel had an unseen static box (1.96 x 0.88 x 2.97 m, of the walls' group) 19 cm proud of its
//! screen, and the fingertip stopped on it, never within the 7.5 cm the touch reads (2026-11-19).
use super::body::{cvr_cpp_verbose_log, made_centre};
use super::math::{dot, qrot};
use super::px::PxTransform;
use super::seq::Seq;
use super::settings::Settings;
use super::tick_ms;
use super::touch::{touches_world, TOUCH_WORLD};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;

/// The zone: this far round the screen's centre, in front of it and behind it.
const ROUND: f32 = 0.40;
const FRONT: f32 = 0.35;
const BEHIND: f32 = 0.05;
const FRESH_MS: u64 = 300;
/// The world is met again this long after the hand left the zone, whatever it is in.
const BACK_MS: u64 = 1500;
const MOST: usize = 8;

#[derive(Clone, Copy, Debug)]
struct Screen {
    centre: [f32; 3],
    normal: [f32; 3],
    at: u64,
}
const NONE: [Screen; MOST] = [Screen { centre: [0.0; 3], normal: [0.0; 3], at: 0 }; MOST];
/// The script thread's, copied for the physics thread.
static STAGED: Mutex<[Screen; MOST]> = Mutex::new(NONE);
static SCREENS: Seq<[Screen; MOST]> = Seq::new(NONE);
/// The physics thread writes, the worker reads.
static THROUGH: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];

fn away(a: &[f32; 3], b: &[f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
/// The screen's place in the list: where it already is, else the oldest one's.
fn keep(list: &mut [Screen; MOST], new: Screen) {
    let same = list.iter().position(|e| {
        let d = away(&e.centre, &new.centre);
        e.at != 0 && dot(&d, &d) < 0.05 * 0.05
    });
    let slot = same.unwrap_or_else(|| (0..MOST).min_by_key(|&i| list[i].at).unwrap_or(0));
    list[slot] = new;
}
fn in_front(p: &[f32; 3], list: &[Screen; MOST], now: u64) -> bool {
    list.iter().filter(|e| e.at != 0 && now.saturating_sub(e.at) <= FRESH_MS).any(|e| {
        let d = away(p, &e.centre);
        let along = dot(&d, &e.normal);
        (-BEHIND..=FRONT).contains(&along) && dot(&d, &d) - along * along <= ROUND * ROUND
    })
}

/// A screen listed this frame: its centre and outward normal, the game's world (script thread).
pub fn note(centre: [f32; 3], normal: [f32; 3]) {
    let mut staged = STAGED.lock().unwrap_or_else(|p| p.into_inner());
    keep(&mut staged, Screen { centre, normal, at: tick_ms() });
    SCREENS.write(&staged);
}
/// The hand is in front of a screen: it meets nothing static of the world.
pub fn through(side: usize) -> bool {
    THROUGH[side].load(Relaxed)
}
/// Each step (physics thread), the hand's body and where it is sent. The world again once the hand is out of the zone and
/// out of the world's shapes: given them back inside one, PhysX throws it.
pub unsafe fn step(side: usize, to: &PxTransform, body: &PxTransform, origin: &[f32; 3], s: &Settings, tick: u64) {
    static mut LEFT_AT: [u64; 2] = [0; 2];
    let in_zone = SCREENS.read().is_some_and(|list| {
        [to, body].into_iter().any(|x| {
            let r = qrot(&x.q, &made_centre[side]);
            in_front(&core::array::from_fn(|k| x.p[k] + r[k] + origin[k]), &list, tick)
        })
    });
    let was = through(side);
    if in_zone {
        LEFT_AT[side] = 0;
    } else if was && LEFT_AT[side] == 0 {
        LEFT_AT[side] = tick;
    }
    let now = in_zone || (was && tick - LEFT_AT[side] < BACK_MS && touches_world(side, body, s, TOUCH_WORLD, None));
    THROUGH[side].store(now, Relaxed);
    if now != was && cvr_cpp_verbose_log() != 0 {
        cvr_host::log!(
            "[physhands] {} hand {}\n",
            if side == 1 { "right" } else { "left" },
            if now { "in front of a touch screen: it meets nothing static" } else { "away from the touch screen: it meets the world again" }
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_zone_is_before_the_screen() {
        let mut list = NONE;
        keep(&mut list, Screen { centre: [10.0, 0.0, 1.5], normal: [0.0, -1.0, 0.0], at: 1000 });
        let at = |p: [f32; 3], now| in_front(&p, &list, now);
        assert!(at([10.0, -0.2, 1.5], 1100), "20 cm in front");
        assert!(at([10.3, -0.1, 1.3], 1100), "beside its centre");
        assert!(!at([10.0, -0.5, 1.5], 1100) && !at([10.0, 0.1, 1.5], 1100) && !at([10.5, -0.1, 1.5], 1100));
        assert!(!at([10.0, -0.2, 1.5], 1400), "no longer listed");
    }
    #[test]
    fn a_screen_listed_again_is_the_same_one() {
        let mut list = NONE;
        for k in 0..20u64 {
            keep(&mut list, Screen { centre: [1.0, 2.0, 3.0 + 0.001 * k as f32], normal: [1.0, 0.0, 0.0], at: 100 + k });
        }
        assert_eq!(list.iter().filter(|e| e.at != 0).count(), 1);
        for k in 0..MOST {
            keep(&mut list, Screen { centre: [k as f32 * 5.0, 50.0, 0.0], normal: [1.0, 0.0, 0.0], at: 200 + k as u64 });
        }
        assert!(list.iter().all(|e| e.at >= 200), "the oldest gives its place");
    }
}
