//! A BRAINDANCE DOES NOT TURN THE VIEWER, NOR CARRY THEM (the fork's: main's BdLatchedBase and BdHeldPosition).
//!
//! A recording pans, cuts and sways with the one who wore it: let into the view it turns and slides the world under a
//! head that did not move. So its orientation is taken once and the head composes onto that; the right stick turns it
//! about world up, in snaps or smoothly as the Snap turn setting says. The viewpoint is held the same way, and follows
//! in one step only when the recording has gone further than the hold radius. What is given up is the framing: the
//! action can leave the view, and the viewer turns after it.
//!
//! Nothing is held for the first moments: the scene system still reports the camera it is handing over from, and the
//! view follows the recording.
use crate::scene_comfort::{normalize, Quat};
use cvr_body::cmath::{cos, sin};
use cvr_body::policy::{route_turn, SNAP_TURN_STICK_FIRE, SNAP_TURN_STICK_REARM};

const SETTLE_US: u64 = 1_500_000;
/// The smooth turn at full deflection, and the stick's travel before it turns.
const TURN_DEG_PER_SEC: f32 = 90.0;
const TURN_DEADZONE: f32 = 0.15;
/// A pause or a load screen is not a turn.
const TURN_GAP_US: u64 = 200_000;
/// The engine's fixed point, per metre.
const FIXED: f32 = 131_072.0;

/// The right stick now: its travel (right positive) and the snap's angle, 0 for a smooth turn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stick {
    pub axis: f32,
    pub snap_deg: f32,
}

/// One braindance's view, from the recording taking the camera to it giving it back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BraindanceView {
    started_us: Option<u64>,
    base: Option<Quat>,
    yaw_deg: f32,
    armed_direction: i32,
    turned_us: u64,
    position: Option<[i32; 3]>,
}
impl BraindanceView {
    pub const NEW: BraindanceView =
        BraindanceView { started_us: None, base: None, yaw_deg: 0.0, armed_direction: 0, turned_us: 0, position: None };

    /// The viewpoint held now (the engine's fixed point), if any is.
    pub fn held_at(&self) -> Option<[i32; 3]> {
        self.position
    }
    /// The recording's orientation has been taken.
    pub fn holds(&self) -> bool {
        self.base.is_some()
    }
    fn settled(&mut self, now_us: u64) -> bool {
        now_us.saturating_sub(*self.started_us.get_or_insert(now_us)) >= SETTLE_US
    }
    /// What the head composes onto, and the snap turn made by this call (degrees, 0 none). `scene` is the recording's
    /// orientation now. None: not settled yet, follow the recording.
    pub fn base(&mut self, scene: &Quat, stick: Stick, now_us: u64) -> Option<(Quat, f32)> {
        if !self.settled(now_us) {
            return None;
        }
        if self.base.is_none() {
            self.base = normalize(scene);
        }
        let b = self.base?;
        let turn = route_turn(stick.axis, stick.snap_deg > 0.0, &mut self.armed_direction, stick.snap_deg, SNAP_TURN_STICK_FIRE, SNAP_TURN_STICK_REARM);
        // Off the clock, not the calls: the composition sites call several times a frame between them.
        let since = now_us.saturating_sub(self.turned_us);
        self.turned_us = now_us;
        self.yaw_deg += turn.snap_degrees;
        if turn.axis.abs() > TURN_DEADZONE && since < TURN_GAP_US {
            self.yaw_deg -= turn.axis * TURN_DEG_PER_SEC * since as f32 * 1e-6; // stick right turns the view right
        }
        self.yaw_deg %= 360.0;
        // About world up, before the recording's own tilt.
        let half = self.yaw_deg.to_radians() * 0.5;
        let (s, c) = (sin(half), cos(half));
        Some(([c * b[0] - s * b[1], c * b[1] + s * b[0], c * b[2] + s * b[3], c * b[3] - s * b[2]], turn.snap_degrees))
    }
    /// Where the viewpoint is held, for a recording at `scene` (the engine's fixed point). None: not settled yet, or
    /// `radius_m` is 0 -- follow the recording.
    pub fn position(&mut self, scene: [i32; 3], radius_m: f32, now_us: u64) -> Option<[i32; 3]> {
        if !self.settled(now_us) || !(radius_m > 0.0) {
            return None;
        }
        let near = |held: &[i32; 3]| {
            let d = [0, 1, 2].map(|i| (i64::from(scene[i]) - i64::from(held[i])) as f32 / FIXED);
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= radius_m * radius_m
        };
        let held = self.position.filter(near).unwrap_or(scene);
        self.position = Some(held);
        Some(held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene_comfort::angle_deg;

    const STILL: Stick = Stick { axis: 0.0, snap_deg: 30.0 };
    const S: u64 = 1_000_000;
    fn yaw(deg: f32) -> Quat {
        let h = deg.to_radians() * 0.5;
        [0.0, 0.0, h.sin(), h.cos()]
    }
    fn metres(x: f32, y: f32) -> [i32; 3] {
        [(x * FIXED) as i32, (y * FIXED) as i32, 0]
    }
    fn close(a: Option<(Quat, f32)>, b: Quat) {
        let a = a.expect("held").0;
        assert!(angle_deg(&a, &b) < 0.1, "{a:?} {b:?}");
    }

    #[test]
    fn the_recording_is_followed_until_it_has_settled_and_then_does_not_turn_the_view() {
        let mut v = BraindanceView::NEW;
        assert_eq!(v.base(&yaw(10.0), STILL, 5 * S), None);
        assert_eq!(v.position(metres(1.0, 0.0), 5.0, 6 * S), None);
        close(v.base(&yaw(40.0), STILL, 7 * S), yaw(40.0));
        close(v.base(&yaw(120.0), STILL, 8 * S), yaw(40.0));
        // The next braindance takes its own.
        v = BraindanceView::NEW;
        assert_eq!(v.base(&yaw(90.0), STILL, 9 * S), None);
        close(v.base(&yaw(90.0), STILL, 11 * S), yaw(90.0));
    }
    #[test]
    fn a_base_that_is_no_rotation_is_not_taken() {
        let mut v = BraindanceView::NEW;
        v.base(&yaw(0.0), STILL, 0);
        assert_eq!(v.base(&[0.0; 4], STILL, 2 * S), None);
        close(v.base(&yaw(15.0), STILL, 3 * S), yaw(15.0));
    }
    #[test]
    fn the_stick_snaps_once_per_push() {
        let mut v = BraindanceView::NEW;
        v.base(&yaw(0.0), STILL, 0);
        let at = |axis| Stick { axis, ..STILL };
        let (q, snap) = v.base(&yaw(0.0), at(1.0), 2 * S).unwrap();
        assert_eq!(snap, -30.0);
        close(Some((q, snap)), yaw(-30.0));
        // Held, and asked again by the other site in the same frame: no second snap.
        assert_eq!(v.base(&yaw(0.0), at(1.0), 2 * S + 10).unwrap().1, 0.0);
        assert_eq!(v.base(&yaw(0.0), at(0.6), 2 * S + 20).unwrap().1, 0.0);
        assert_eq!(v.base(&yaw(0.0), at(0.0), 2 * S + 30).unwrap().1, 0.0);
        close(v.base(&yaw(0.0), at(-1.0), 2 * S + 40), yaw(0.0));
    }
    #[test]
    fn the_stick_turns_smoothly_by_the_clock_not_by_the_calls() {
        let turned = |calls: u64| {
            let mut v = BraindanceView::NEW;
            v.base(&yaw(0.0), STILL, 0);
            let right = Stick { axis: 1.0, snap_deg: 0.0 };
            v.base(&yaw(0.0), right, 2 * S); // the gap before it is not a turn
            (1..=calls).map(|i| v.base(&yaw(0.0), right, 2 * S + S * i / calls)).last().unwrap()
        };
        close(turned(10), yaw(-90.0));
        close(turned(500), yaw(-90.0));
        // The deadzone.
        let mut v = BraindanceView::NEW;
        let rest = Stick { axis: 0.1, snap_deg: 0.0 };
        v.base(&yaw(0.0), rest, 0);
        v.base(&yaw(0.0), rest, 2 * S);
        close(v.base(&yaw(0.0), rest, 2 * S + 100_000), yaw(0.0));
    }
    #[test]
    fn a_turn_is_about_world_up_and_keeps_the_recordings_tilt() {
        let h = 20f32.to_radians() * 0.5;
        let tilted = [h.sin(), 0.0, 0.0, h.cos()];
        let mut v = BraindanceView::NEW;
        v.base(&tilted, STILL, 0);
        let (q, _) = v.base(&tilted, Stick { axis: -1.0, snap_deg: 90.0 }, 2 * S).unwrap();
        // The forward (+Y) goes a quarter round to -X, as high as it was.
        let forward = [2.0 * (q[0] * q[1] - q[2] * q[3]), 1.0 - 2.0 * (q[0] * q[0] + q[2] * q[2]), 2.0 * (q[1] * q[2] + q[0] * q[3])];
        assert!((forward[0] + 20f32.to_radians().cos()).abs() < 1e-3, "{forward:?}");
        assert!(forward[1].abs() < 1e-3 && (forward[2] - 20f32.to_radians().sin()).abs() < 1e-3, "{forward:?}");
    }
    #[test]
    fn the_viewpoint_is_held_within_the_radius_and_steps_past_it() {
        let mut v = BraindanceView::NEW;
        v.position(metres(0.0, 0.0), 5.0, 0);
        let mut at = |p, r| v.position(p, r, 2 * S);
        assert_eq!(at(metres(1.0, 2.0), 5.0), Some(metres(1.0, 2.0)));
        assert_eq!(at(metres(4.0, 4.0), 5.0), Some(metres(1.0, 2.0)));
        assert_eq!(at(metres(4.0, 7.0), 5.0), Some(metres(4.0, 7.0)));
        assert_eq!(at(metres(1.0, 2.0), 0.0), None);
        // Across the whole range of the fixed point.
        assert_eq!(at([i32::MIN, i32::MAX, 0], 20.0), Some([i32::MIN, i32::MAX, 0]));
        assert_eq!(at([i32::MAX, i32::MIN, 0], 20.0), Some([i32::MAX, i32::MIN, 0]));
    }
}
