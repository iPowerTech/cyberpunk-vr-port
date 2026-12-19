//! The groups of tools/analog_input_tests/main.cpp, case for case.
extern crate std;

use super::keypad::{self, Cursor, Point};
use super::stick::*;
use super::trigger::WeaponTrigger;

const NAN: f32 = f32::NAN;
const INF: f32 = f32::INFINITY;

fn p(x: f32, y: f32) -> Point {
    Point { x, y }
}

#[test]
fn curve() {
    for sign in [-1.0f32, 1.0] {
        assert_eq!(analog_axis(sign * 0.14, 0.15, 0.9), 0.0, "centre drift escapes deadzone");
        assert_eq!(analog_axis(sign * 0.15, 0.15, 0.9), 0.0, "deadzone boundary moves");
        assert!((analog_axis(sign * 0.525, 0.15, 0.9) - sign * 0.5).abs() < 1e-6, "half usable travel");
        assert_eq!(analog_axis(sign * 0.9, 0.15, 0.9), sign, "outer threshold does not give full input");
        assert_eq!(analog_axis(sign * 1.1, 0.15, 0.9), sign, "overshoot exceeds full input");
    }
}

#[test]
fn ranges() {
    for dead in [0.0f32, 0.05, 0.15, 0.30] {
        for full in [0.8f32, 0.9, 1.0] {
            let mut previous = -1.0f32;
            for i in -1000..=1000 {
                let raw = i as f32 * 0.001;
                let out = analog_axis(raw, dead, full);
                assert!(out.is_finite() && out.abs() <= 1.0, "analog output outside range");
                assert!(out >= previous, "stick speed is not monotonic");
                previous = out;
                assert!((out + analog_axis(-raw, dead, full)).abs() < 1e-6, "asymmetric response");
            }
        }
    }
}

#[test]
fn gestures() {
    for dead in [0.0f32, 0.15, 0.30] {
        for full in [0.8f32, 0.9, 1.0] {
            assert_eq!(analog_axis(full, dead, full), 1.0, "full travel mapping lost");
            assert!(!at_full_travel(full - 0.001, true, full, false), "partial travel activates sprint/dash");
            assert!(at_full_travel(full, true, full, false), "full raw threshold missed");
            assert!(at_full_travel(-full, true, full, true), "crouch threshold differs from forward");
            assert!(!at_full_travel(0.0, true, full, false), "consumed scanner axis activates sprint");
        }
    }
    assert!(!at_full_travel(0.9, false, 0.8, false) && at_full_travel(0.901, false, 1.0, false));
}

#[test]
fn invalid() {
    for value in [NAN, INF, -INF] {
        assert_eq!(analog_axis(value, 0.15, 0.9), 0.0, "invalid axis is not neutral");
        assert!(!at_full_travel(value, true, 0.9, false), "invalid axis activates a gesture");
        assert!(deadzone(value) == 0.15 && full_input(value) == 0.9, "invalid settings lack safe defaults");
    }
    assert!(deadzone(-0.1) == 0.15 && deadzone(0.31) == 0.15, "deadzone bounds not validated");
    assert!(full_input(0.79) == 0.9 && full_input(1.01) == 0.9, "full threshold bounds not validated");
}

#[test]
fn default_mode() {
    assert!(!use_analog_movement(0, false), "fixed default replaced with analog");
    assert!(use_analog_movement(1, false), "analog switch has no effect on foot");
    assert!(!use_analog_movement(1, true), "analog tuning changes driving");
    assert!(!use_analog_movement(-1, false) && !use_analog_movement(2, false), "unknown movement mode accepted");
}

#[test]
fn keypad_curve() {
    let mut previous = 0.0f32;
    for i in 0..=1000 {
        let raw = i as f32 / 1000.0;
        let value = keypad::cursor_axis(raw, 0.15);
        assert!(value >= previous && value <= 0.5, "keypad cursor is not bounded and proportional");
        assert_eq!(keypad::cursor_axis(-raw, 0.15), -value, "keypad cursor direction is asymmetric");
        if raw <= 0.15 {
            assert_eq!(value, 0.0, "keypad centre drifts");
        }
        previous = value;
    }
    let partial = keypad::cursor_axis(0.575, 0.15);
    assert!(partial > 0.249 && partial < 0.251, "partial keypad push became full movement");
    assert_eq!(keypad::cursor_axis(NAN, 0.15), 0.0, "invalid keypad input moves cursor");
    assert!(!keypad::input_fresh(0, 1000) && keypad::input_fresh(1000, 1350) && !keypad::input_fresh(1000, 1351));
    assert!(!keypad::input_fresh(1000, 999), "clock rollback keeps keypad input claimed");
}

#[test]
fn keypad_cursor() {
    let size = p(600.0, 1066.0);
    let centre = p(300.0, 533.0);
    for fps in [30, 45, 60, 90, 120, 144] {
        let mut cursor = Cursor::default();
        assert!(!cursor.update(false, p(0.0, 0.0), p(0.0, 0.0), size, 0.02), "panel without a hit was claimed");
        assert!(cursor.update(true, centre, p(0.0, 0.0), size, 0.0), "initial head hit failed");
        for _ in 0..fps {
            cursor.update(false, p(0.0, 0.0), p(0.1, 0.0), size, 1.0 / fps as f32);
        }
        assert!((cursor.position.x - 390.0).abs() < 0.02, "stick speed depends on FPS or gaze");
        let held = cursor.position;
        cursor.update(false, p(0.0, 0.0), p(0.0, 0.0), size, 0.03);
        assert_eq!(cursor.position.x, held.x, "cursor moves after releasing the stick");
        cursor.update(true, p(50.0, 50.0), p(0.0, 0.0), size, 0.02);
        assert_eq!(cursor.position.x, held.x, "returning gaze teleports the held cursor");
        cursor.update(true, p(55.0, 57.0), p(0.0, 0.0), size, 0.02);
        assert!((cursor.position.x - held.x - 5.0).abs() < 0.001 && (cursor.position.y - held.y - 7.0).abs() < 0.001);
    }
    for axis in [-0.5f32, 0.5] {
        let mut cursor = Cursor::default();
        cursor.update(true, centre, p(0.0, 0.0), size, 0.0);
        for _ in 0..1000 {
            cursor.update(false, p(0.0, 0.0), p(axis, axis), size, 0.02);
        }
        let pos = cursor.position;
        assert!(pos.x >= 1.0 && pos.x <= 599.0 && pos.y >= 1.0 && pos.y <= 1065.0, "cursor escaped panel");
        let edge = cursor.position;
        cursor.update(false, p(0.0, 0.0), p(-axis, -axis), size, 0.02);
        assert!((cursor.position.x - edge.x).abs() > 8.9, "edge overtravel delays reversal");
    }
    let mut cursor = Cursor::default();
    cursor.update(true, centre, p(0.0, 0.0), size, 0.0);
    cursor.update(false, p(0.0, 0.0), p(0.5, 0.0), size, 10.0);
    assert!((cursor.position.x - 322.5).abs() < 0.001, "hitch jumped across keypad");
    let before = cursor.position;
    cursor.update(true, p(NAN, NAN), p(NAN, NAN), size, NAN);
    assert_eq!(cursor.position, before, "invalid pose/input moved cursor");
    assert!(!cursor.update(true, centre, p(0.0, 0.0), p(0.0, 1066.0), 0.01) && !cursor.initialized);
    cursor.update(true, p(75.0, 80.0), p(0.0, 0.0), size, 0.0);
    assert_eq!(cursor.position, p(75.0, 80.0), "next device inherits old cursor");
}

#[test]
fn weapon_trigger() {
    let mut t = WeaponTrigger::default();
    assert!(!t.update(true, 0.0), "rest fired");
    // SEMI_PISTOL: remap (0.08..0.94), break 0.72 (~0.699 raw), reset 0.48 (~0.493 raw).
    for v in [0.2f32, 0.5, 0.69] {
        assert!(!t.update(true, v), "early break");
    }
    assert!(t.update(true, 0.72), "break missed");
    for _ in 0..100 {
        assert!(t.update(true, 1.0), "automatic hold interrupted");
    }
    for v in [0.70f32, 0.55, 0.50, 0.9] {
        assert!(t.update(true, v), "hold reset early");
    }
    assert!(!t.update(true, 0.48), "short reset missed");
    for _ in 0..100 {
        assert!(t.update(true, 0.74), "rapid re-press missed");
        assert!(!t.update(true, 0.46), "rapid reset missed");
    }
    assert!(!t.update(false, 1.0), "inactive fired");
    assert!(!t.update(true, 1.0) && !t.update(true, 0.55), "reentry with held trigger fired");
    assert!(!t.update(true, 0.45) && t.update(true, 0.75), "reentry did not rearm");
    assert!(!t.update(true, NAN), "invalid input fired");
    assert!(!t.update(true, 1.0), "tracking recovery auto-fired");
}

#[test]
fn mirrored_part_follows_the_bindings() {
    use crate::handedness::mirrored_part;
    assert_eq!(mirrored_part("left_trigger", 0), "right_trigger");
    assert_eq!(mirrored_part("left_thumbstick", 1), "left_thumbstick");
    assert_eq!(mirrored_part("left_thumbstick", 2), "right_thumbstick");
    assert_eq!(mirrored_part("left_shoulder", 2), "left_shoulder");
    assert_eq!(mirrored_part("ls_click", 2), "rs_click");
    assert_eq!(mirrored_part("a", 0), "a");
    assert_eq!(mirrored_part("a", 1), "x");
    assert_eq!(mirrored_part("y_hold", 1), "b_hold");
    assert_eq!(mirrored_part("b_disabled", 2), "y_disabled");
    assert_eq!(mirrored_part("y_wide", 2), "y_wide");
    assert_eq!(mirrored_part("menu", 2), "menu");
}

// ---- main's tools/vrik_tests/weapon_controls_test.cpp, analog_input_tests/dual_wield_rapid_test.cpp and
// scanner_input_tests/main.cpp (the input state machines), case for case.

#[test]
fn gameplay_secondary_follows_the_bindings() {
    use crate::handedness::{mirrored_buttons, trades_buttons, trades_sticks};
    use crate::secondary::GameplaySecondary;
    for bindings in 0..3 {
        let mut secondary = GameplaySecondary::default();
        let mirror = trades_buttons(bindings);
        let source = if mirror { 0 } else { 1 };
        let mut press = |secondary: &mut GameplaySecondary, eligible: bool, buttons: u16| {
            let logical = mirrored_buttons(buttons, mirror, trades_sticks(bindings));
            secondary.update(eligible, logical & 0x2000 != 0, source)
        };
        let (b, other) = if mirror { (0x8000u16, 0x2000u16) } else { (0x2000, 0x8000) };
        assert!(!press(&mut secondary, true, b), "equip while held");
        assert!(!press(&mut secondary, true, other) && press(&mut secondary, true, b), "mirrored magazine button");
        assert!(!press(&mut secondary, false, b) && !press(&mut secondary, true, b), "held overlay exit leaked to gameplay");
        assert!(!press(&mut secondary, true, 0) && press(&mut secondary, true, b), "new press after close");
        assert!(!secondary.update(true, true, 1 - source), "held button survived binding swap");
    }
}

#[test]
fn finger_pulls_press_once_per_pull() {
    use crate::trigger::{FingerAction, FingerButton, FingerPull};
    let mut finger = FingerPull::default();
    let mut button = FingerButton::default();
    let mut poll = |finger: &mut FingerPull, button: &mut FingerButton, value: f32, weapon: u64| {
        let pull = finger.sample(true, value);
        button.poll(true, weapon, pull)
    };
    assert!(!poll(&mut finger, &mut button, 0.0, 1), "initial release");
    for _ in 0..12 {
        assert!(poll(&mut finger, &mut button, 0.85, 1) && poll(&mut finger, &mut button, 0.55, 1), "break or hold lost");
        assert!(!poll(&mut finger, &mut button, 0.45, 1), "short reset lost");
    }
    assert!(poll(&mut finger, &mut button, 1.0, 1), "press before asynchronous reset");
    finger.sample(true, 0.40);
    finger.sample(true, 0.85);
    assert!(!poll(&mut finger, &mut button, 0.60, 1) && poll(&mut finger, &mut button, 0.60, 1), "XR reset and re-press coalesced by game polls");
    finger.sample(true, 0.0);
    finger.sample(true, 1.0);
    assert!(!poll(&mut finger, &mut button, 1.0, 1) && !poll(&mut finger, &mut button, 0.0, 1) && !poll(&mut finger, &mut button, 0.0, 1),
        "replayed a pull already released");
    assert!(poll(&mut finger, &mut button, 1.0, 1) && !poll(&mut finger, &mut button, 1.0, 2) && !poll(&mut finger, &mut button, 1.0, 2),
        "equip inherited a held trigger");
    assert!(!poll(&mut finger, &mut button, 0.0, 2) && poll(&mut finger, &mut button, 1.0, 2), "new pull after equip");
    let paused = finger.sample(false, 1.0);
    assert!(!button.poll(false, 2, paused), "pause leaked to gameplay");
    assert!(!poll(&mut finger, &mut button, 1.0, 2) && !poll(&mut finger, &mut button, 1.0, 2), "resume while held");
    assert!(!poll(&mut finger, &mut button, 0.0, 2) && poll(&mut finger, &mut button, 1.0, 2), "new pull after resume");
    for _ in 0..100 {
        assert!(poll(&mut finger, &mut button, 0.60, 2), "continuous hold interrupted");
    }

    let mut action = FingerAction::default();
    assert!(action.sample(4, false, 10) == 0 && action.sample(4, true, 11) == 0, "blocked pull inherited on resume");
    assert!(action.sample(0, false, 12) == 0 && action.sample(5, true, 13) == 5, "first fresh action after resume");
    assert!(action.sample(5, true, 113) == 5 && action.sample(5, true, 114) == 0, "expired action became fresh");
    assert!(action.sample(6, true, 115) == 6 && action.sample(6, false, 116) == 0 && action.sample(6, true, 117) == 0,
        "reload gate repeated an interrupted action");
    assert!(action.sample(0, true, 118) == 0, "released action queued");
}

#[test]
fn short_reset_double_tap_and_revolver_sa() {
    use crate::trigger::{FingerAction, FingerPull, TriggerEvent, TriggerProfile};
    let mut fp = FingerPull::default();
    let mut act = FingerAction::default();
    let prof = TriggerProfile::SEMI_PISTOL;
    // Start with finger off trigger so first_grab_locked arms cleanly.
    assert_eq!(fp.sample_with(true, 0.0, prof), (0, TriggerEvent::None));
    // Double-tap with partial release to 0.44 (never returning to 0.20!) must produce 2 breaks + reset haptic event!
    let (s1, e1) = fp.sample_with(true, 0.78, prof);
    assert!(s1 == 1 && e1 == TriggerEvent::Break);
    let (_, e_rst) = fp.sample_with(true, 0.44, prof);
    assert_eq!(e_rst, TriggerEvent::Reset);
    let (s2, e2) = fp.sample_with(true, 0.78, prof);
    assert!(s2 == 2 && e2 == TriggerEvent::Break);
    // Fast sub-frame tap released immediately must survive in the 90 ms buffer!
    assert_eq!(act.sample_buffered(0, 1, true, 50), 0); // weapon 1 equipped with no prior break
    fp.sample_with(true, 0.0, prof);
    assert_eq!(fp.last_break_serial, 2);
    assert_eq!(act.sample_buffered(fp.last_break_serial, 1, true, 100), 2);
    assert_eq!(act.sample_buffered(fp.last_break_serial, 1, true, 185), 2);
    assert_eq!(act.sample_buffered(fp.last_break_serial, 1, true, 195), 0);
    // Pause/menu/weapon-swap cancels immediately and never fires stale serial on resume!
    assert_eq!(act.sample_buffered(3, 1, true, 200), 3);
    assert_eq!(act.sample_buffered(3, 1, false, 210), 0);
    assert_eq!(act.sample_buffered(3, 1, true, 220), 0);
    // Revolver SA hair-trigger breaks at 0.35 raw (remapped ~0.30 >= 0.28)!
    let mut rev = FingerPull::default();
    assert_eq!(rev.sample_with(true, 0.0, TriggerProfile::REVOLVER_SA).0, 0);
    let (rs, re) = rev.sample_with(true, 0.35, TriggerProfile::REVOLVER_SA);
    assert!(rs == 1 && re == TriggerEvent::Break);
    // Revolver DA does NOT break at 0.35, requires ~0.82 remapped (~0.80 raw)
    let mut rev_da = FingerPull::default();
    assert_eq!(rev_da.sample_with(true, 0.0, TriggerProfile::REVOLVER_DA).0, 0);
    assert_eq!(rev_da.sample_with(true, 0.35, TriggerProfile::REVOLVER_DA).0, 0);
    assert_eq!(rev_da.sample_with(true, 0.88, TriggerProfile::REVOLVER_DA).0, 1);
}

#[test]
fn dual_wield_rapid_cadence() {
    use crate::dual_wield::DualWieldRapidFire;
    let mut g = DualWieldRapidFire::default();
    assert!(!g.update(true, true, false, 100), "one trigger fired hurricane");
    g.update(true, false, false, 120);
    assert!(!g.update(true, false, true, 250), "one pair fired hurricane");
    g.update(true, false, false, 270);
    assert!(!g.update(true, true, false, 400), "missing second right press accepted");
    g.update(true, false, false, 420);
    assert!(g.update(true, false, true, 550), "rapid alternating pulls missed");
    assert!(g.update(true, false, true, 749), "request disappeared before state machine can consume it");
    assert!(!g.update(true, true, true, 750), "held request never expired");
    for t in 751..1800 {
        assert!(!g.update(true, true, true, t), "held automatic triggers repeated hurricane");
    }
    g = DualWieldRapidFire::default();
    let mut t = 0;
    while t < 1000 {
        assert!(!g.update(true, true, false, t), "one fast hand triggered hurricane");
        g.update(true, false, false, t + 30);
        t += 100;
    }
    g = DualWieldRapidFire::default();
    assert!(!g.update(true, true, true, 100), "simultaneous first shot triggered hurricane");
    g.update(true, false, false, 150);
    assert!(g.update(true, true, true, 400), "rapid paired pulls missed");
    assert!(!g.update(false, true, true, 410), "menu did not cancel request");
    assert!(!g.update(true, true, true, 420), "menu exit replayed gesture");
    g = DualWieldRapidFire::default();
    g.update(true, true, true, 100);
    g.update(true, false, false, 150);
    assert!(!g.update(true, true, true, 701), "slow ordinary fire triggered hurricane");
    g.update(true, false, false, 720);
    assert!(g.update(true, true, true, 900), "fresh rapid pair after stale input missed");
}

#[test]
fn scanner_click_owns_its_press_and_release() {
    use crate::scanner::{DeferredLeftStickClick, ScannerClick, ScannerEarZone, ScannerRequest};
    let zone = ScannerEarZone::default();
    assert!(zone.contains(-0.25, -0.10, 0.15, false));
    assert!(zone.contains(-0.20, -0.18, 0.12, false));
    assert!(zone.contains(-0.20, 0.0, -0.05, false));
    assert!(!zone.contains(-0.20, -0.30, -0.40, false)); // ordinary hand rest / weapon position
    assert!(!zone.contains(0.10, -0.03, 0.06, false)); // other side of the head
    let mut click = ScannerClick::default();
    let mut deferred = DeferredLeftStickClick::default();
    let mut sprint_clicks = 0u32;
    let mut tick = |click: &mut ScannerClick, deferred: &mut DeferredLeftStickClick, sprint: &mut u32, down: bool, at_ear: bool, enabled: bool,
                    valid: bool, dt: f64, dpad: bool| {
        let claim = click.update(enabled, down, valid, if at_ear { -0.18 } else { 0.0 }, -0.08, 0.08, dt, &zone, 80, 250);
        if deferred.update(down, claim || dpad) {
            *sprint += 1;
        }
        claim
    };
    macro_rules! t {
        ($down:expr) => { tick(&mut click, &mut deferred, &mut sprint_clicks, $down, true, true, true, 20.0, false) };
        ($down:expr, $ear:expr) => { tick(&mut click, &mut deferred, &mut sprint_clicks, $down, $ear, true, true, 20.0, false) };
        ($down:expr, $ear:expr, $en:expr) => { tick(&mut click, &mut deferred, &mut sprint_clicks, $down, $ear, $en, true, 20.0, false) };
        ($down:expr, $ear:expr, $en:expr, $valid:expr) => { tick(&mut click, &mut deferred, &mut sprint_clicks, $down, $ear, $en, $valid, 20.0, false) };
        ($down:expr, $ear:expr, $en:expr, $valid:expr, $dt:expr, $dpad:expr) => {
            tick(&mut click, &mut deferred, &mut sprint_clicks, $down, $ear, $en, $valid, $dt, $dpad)
        };
    }
    for _ in 0..6 {
        assert!(!t!(true)); // held from startup, even once the zone settles
    }
    assert!(click.presses() == 0 && !click.held());
    assert!(!t!(false)); // release the unclaimed ordinary L3
    assert_eq!(sprint_clicks, 1);
    assert!(t!(true) && click.presses() == 1 && click.held()); // fresh at the ear, immediate
    for _ in 0..20 {
        assert!(t!(true));
    }
    assert_eq!(click.presses(), 1); // holding never toggles twice
    assert!(t!(false));
    assert!(!click.held());
    assert_eq!(sprint_clicks, 1); // the release consumed too
    assert!(t!(true) && click.presses() == 2); // release and re-arm permit closing
    for _ in 0..20 {
        assert!(t!(true, false)); // a consumed hold carried out of the zone
    }
    assert!(!click.held());
    assert!(t!(false, false));
    assert_eq!(sprint_clicks, 1);
    assert!(!t!(false, false));
    assert!(!t!(true, false));
    for _ in 0..10 {
        assert!(!t!(true, true)); // an ordinary L3 carried into the ear never scans
    }
    assert_eq!(click.presses(), 2);
    assert!(!t!(false));
    assert_eq!(sprint_clicks, 2);
    assert!(t!(true) && click.presses() == 3);
    assert!(t!(true, true, false));
    assert!(t!(false, true, false));
    assert_eq!(sprint_clicks, 2);
    // Pressing during a menu or a disabled state cannot turn into a scanner click after resuming.
    assert!(!t!(true, true, false));
    for _ in 0..10 {
        assert!(!t!(true));
    }
    assert_eq!(click.presses(), 3);
    assert!(!t!(false));
    let ordinary = sprint_clicks;
    assert!(t!(true));
    for _ in 0..20 {
        assert!(t!(true, true, true, false)); // invalid tracking cannot repeat
    }
    assert_eq!(click.presses(), 4);
    assert!(t!(false));
    assert_eq!(sprint_clicks, ordinary);
    assert!(!t!(false));
    // No press during the exit grace: the current pose, not just the armed latch, must be inside.
    assert!(!t!(true, false));
    assert_eq!(click.presses(), 4);
    assert!(!t!(false, false));
    // Ordinary D-pad use outside the ear still suppresses its deferred sprint.
    let before_dpad = sprint_clicks;
    assert!(!t!(true, false, true, true, 20.0, true));
    assert!(!t!(false, false));
    assert_eq!(sprint_clicks, before_dpad);
    // Settling after an early press must not manufacture a fresh edge.
    let mut early = ScannerClick::default();
    let mut e = |early: &mut ScannerClick, down: bool, dt: f64| early.update(true, down, true, -0.18, -0.08, 0.08, dt, &zone, 80, 250);
    assert!(!e(&mut early, false, 20.0));
    assert!(!e(&mut early, true, 20.0));
    assert!(!e(&mut early, true, 100.0));
    assert_eq!(early.presses(), 0);
    e(&mut early, false, 20.0);
    assert!(e(&mut early, true, 20.0));
    assert!(e(&mut early, false, 20.0));
    assert!(!e(&mut early, true, 1000.0)); // resume while held: not a fresh edge
    assert!(!e(&mut early, true, 100.0));
    assert_eq!(early.presses(), 1);
    e(&mut early, false, 20.0);
    assert!(e(&mut early, true, 20.0));
    assert_eq!(early.presses(), 2);
    assert!(!zone.contains(f32::NAN, 0.0, 0.0, false));
    let mut request = ScannerRequest::default();
    let mut held = true;
    request.update(&mut held, 0, 1000);
    assert!(held);
    request.update(&mut held, 0, 1749);
    assert!(held);
    request.update(&mut held, 0, 1750);
    assert!(!held); // a rejected opening releases LB
    held = true;
    request.update(&mut held, 0, 2000);
    request.update(&mut held, 1, 2040);
    request.update(&mut held, 1, 10000);
    assert!(held); // an accepted hold can last indefinitely
    request.update(&mut held, 0, 10020);
    assert!(!held); // a game-driven exit releases the latch
}

/// The healing item behind the shoulder is taken only where a squeeze is not the scanner's.
#[test]
fn the_ear_owns_the_grip_only_while_the_hand_is_at_it() {
    use crate::scanner::{ScannerClick, ScannerEarZone};
    let zone = ScannerEarZone::default();
    let mut click = ScannerClick::default();
    let mut tick = |down: bool, behind: f32| {
        let pressed = click.update(true, down, true, -0.18, -0.08, behind, 20.0, &zone, 80, 250);
        (click.at_ear(), pressed)
    };
    assert_eq!(tick(false, 0.08), (false, false)); // only passing through
    for _ in 0..5 {
        tick(false, 0.08);
    }
    assert_eq!(tick(false, 0.08), (true, false));
    // straight on behind the shoulder: at once the grip is nobody's
    assert_eq!(tick(false, 0.40), (false, false));
    assert_eq!(tick(true, 0.40), (false, false));
}

#[test]
fn scanner_hand_physics_generations() {
    use crate::scanner::ScannerHandPhysics;
    let p = ScannerHandPhysics::new();
    let idle = p.epoch();
    assert!(!p.active() && p.accepts(idle));
    p.publish(1);
    assert!(p.active() && p.scanner_active() && !p.accepts(p.epoch()));
    p.time_scale(0.5);
    p.publish(0);
    assert!(p.active() && !p.scanner_active(), "the time scale still holds the hands");
    p.time_scale(1.0);
    let resumed = p.epoch();
    assert!(!p.active() && p.accepts(resumed) && !p.accepts(idle), "work from before the slowdown is stale");
    p.publish(-1);
    assert_eq!(p.epoch(), resumed, "no sample changes nothing");
}

#[test]
fn stick_pulse_taps_once_per_push() {
    let mut pulse = StickPulse::default();
    assert!(pulse.update(true, 1.0, 1000, 100, true));
    assert!(pulse.update(true, 1.0, 1099, 100, true));
    assert!(!pulse.update(true, 1.0, 1100, 100, true), "a held stick is one tap");
    assert!(!pulse.update(false, 0.7, 1200, 100, true) && !pulse.update(true, 1.0, 1210, 100, true), "re-armed above half travel");
    assert!(!pulse.update(false, 0.4, 1300, 100, true) && pulse.update(true, 1.0, 1310, 100, true), "re-armed under half travel");
    let mut blocked = StickPulse::default();
    assert!(!blocked.update(true, 1.0, 0, 100, false), "a blocked context presses");
    assert!(!blocked.update(true, 1.0, 50, 100, true), "leaving the context pressed by itself");
    assert!(!blocked.update(false, 0.0, 60, 100, true) && blocked.update(true, 1.0, 70, 100, true));
}

#[test]
fn grenade_stick_claims_its_hand() {
    use crate::grenade_stick::GrenadeStick;
    let mut g = GrenadeStick::default();
    assert_eq!(g.update(0, true, true, false), 0);
    assert_eq!(g.update(0, true, true, false), 0, "held stays claimed");
    assert_eq!(g.update(0, true, false, false), -1, "released");
    assert_eq!(g.update(1, true, false, true), 1);
    assert_eq!(g.update(1, true, false, false), -1);
    assert_eq!(g.update(1, true, true, true), -1, "both clicks are the overlay's");
    assert_eq!(g.update(1, true, false, false), -1);
    assert_eq!(g.update(0, false, true, false), -1, "not eligible");
    assert_eq!(g.update(0, true, true, false), -1, "a held click never becomes the grenade's");
}

// ---- the D-pad's and the menu swipe's modifier (2026-11-24): the thumbrest held past 0.2 s on a Touch controller, the
// left stick held in elsewhere.
#[test]
fn modifier_by_thumbrest_or_stick() {
    use crate::modifier::*;
    // a controller that never reported a thumbrest: the left stick's click is the modifier
    publish([false, false], true, 1_000);
    assert!(!thumbrest_controller());
    assert!(held(1_000));
    publish([false, false], false, 1_010);
    assert!(!held(1_010));
    // a thumbrest touched: the thumbrest scheme from now on, held only past 0.2 s
    publish([true, false], false, 2_000);
    assert!(thumbrest_controller());
    assert!(!held(2_100));
    publish([true, false], false, 2_150);
    assert!(!held(2_199));
    assert!(held(2_200));
    // the click no longer counts, the release ends the hold at once
    publish([false, false], true, 2_300);
    assert!(!held(2_300));
    // the right thumbrest alone is no modifier
    publish([false, true], false, 3_000);
    assert!(!held(3_500));
    // a left-hander's traded sticks: the right thumbrest is, the left one is not
    publish_side([false, true], 1, false, 4_000);
    assert!(held(4_200));
    publish_side([true, false], 1, false, 4_300);
    assert!(!held(4_600));
    // back to the left: a touch held on the right before does not count
    publish_side([true, true], 0, false, 5_000);
    assert!(!held(5_100));
    assert!(held(5_200));
    publish([false, false], false, 5_300);
}

// ---- the combat gadget's chord (2026-11-24): the grip held and the stick pressed in, half a second, RB until released.
#[test]
fn gadget_chord_holds_rb() {
    use crate::gadget_hold::*;
    let mut g = GadgetHold::new();
    // the click with the grip held: the chord's at once, RB after half a second, until either lets go
    let held = |rb: bool| GadgetResult { claimed: true, rb, tap: false };
    assert_eq!(g.step(true, 1.0, true, 1_000), held(false));
    assert_eq!(g.step(true, 1.0, true, 1_499), held(false));
    assert_eq!(g.step(true, 1.0, true, 1_500), held(true));
    assert_eq!(g.step(true, 0.6, true, 2_000), held(true), "a grip easing a little holds");
    assert_eq!(g.step(false, 1.0, true, 2_100), GadgetResult::default(), "the click's release throws, and is no tap");
    // a short press with the grip held is the click it was: R3 for a moment after the release
    let mut t = GadgetHold::new();
    assert_eq!(t.step(true, 1.0, true, 10_000), held(false));
    assert_eq!(t.step(false, 1.0, true, 10_100), GadgetResult { claimed: false, rb: false, tap: true });
    assert_eq!(t.step(false, 1.0, true, 10_150), GadgetResult { claimed: false, rb: false, tap: true });
    assert_eq!(t.step(false, 1.0, true, 10_300), GadgetResult::default(), "the tap is over");
    // a click without the grip is the game's, and the grip coming later does not take it
    assert_eq!(g.step(true, 0.0, true, 3_000), GadgetResult::default());
    assert_eq!(g.step(true, 1.0, true, 3_600), GadgetResult::default());
    assert_eq!(g.step(false, 1.0, true, 3_700), GadgetResult::default());
    // the grip let go mid-hold: RB released, the click still the chord's (no stray quick melee) until released
    g.step(true, 1.0, true, 4_000);
    assert!(g.step(true, 1.0, true, 4_600).rb);
    assert_eq!(g.step(true, 0.0, true, 4_700), held(false));
    assert_eq!(g.step(true, 1.0, true, 5_400), held(false), "no new hold without a new click");
    assert_eq!(g.step(false, 0.0, true, 5_500), GadgetResult::default(), "the gadget was used: no tap");
    // not allowed (a menu): never claimed
    g.step(false, 0.0, true, 6_000);
    assert_eq!(g.step(true, 1.0, false, 6_100), GadgetResult::default());
}

mod prompts_tests {
    use crate::prompts::*;
    const FOOT: Place = Place { menu: false, mounted: false, click_sprint: false, right_sprint: false };
    const MENU: Place = Place { menu: true, mounted: false, click_sprint: false, right_sprint: false };
    const CAR: Place = Place { menu: false, mounted: true, click_sprint: false, right_sprint: false };
    #[test]
    fn the_dpad_is_a_sticks_push_and_rb_the_sticks_click() {
        assert_eq!(chord_part("dpad_up", "UseConsumable", false, FOOT), Some(("right_axis_up".into(), CHORD_DPAD)));
        assert_eq!(chord_part("dpad_down_hold", "", false, FOOT), Some(("right_axis_down".into(), CHORD_DPAD)));
        assert_eq!(chord_part("dpad_left_right", "", false, MENU), Some(("right_axis_leftright".into(), CHORD_DPAD)));
        assert_eq!(chord_part("dpad_up_down_hold", "", true, FOOT), Some(("left_axis_updown".into(), CHORD_DPAD)));
        assert_eq!(chord_part("right_shoulder_hold", "UseCombatGadget", false, FOOT), Some(("right_thumb".into(), CHORD_GADGET)));
        assert_eq!(chord_part("right_shoulder_hold", "UseCombatGadget", false, MENU), Some(("right_thumb".into(), CHORD_GADGET)));
        assert_eq!(chord_part("left_shoulder", "VisionHold", false, FOOT), None);
        assert_eq!(chord_part("a", "", false, FOOT), None);
    }
    #[test]
    fn the_shoulders_are_the_grips_in_a_menu() {
        assert_eq!(chord_part("right_shoulder", "next_menu", false, MENU), Some(("right_shoulder".into(), GRIP_RIGHT)));
        assert_eq!(chord_part("left_shoulder", "prior_menu", false, MENU), Some(("left_shoulder".into(), GRIP_LEFT)));
    }
    #[test]
    fn the_scanner_has_its_own_controls() {
        assert_eq!(chord_part("dpad_left", "QH_MoveLeft", false, FOOT), Some(("right_axis_left".into(), CHORD_DPAD)));
        assert_eq!(chord_part("dpad_up", "UseConsumable", false, FOOT), Some(("right_axis_up".into(), CHORD_DPAD)));
        assert_eq!(chord_part("dpad_up", "ZoomIn", false, FOOT), Some(("right_axis_up".into(), CHORD_ZOOM)));
        assert_eq!(chord_part("right_shoulder", "DescriptionChange", false, FOOT), Some(("right_thumb".into(), 0)));
        assert_eq!(chord_part("right_thumb", "TagButton", false, FOOT), Some(("right_trigger".into(), 0)));
    }
    #[test]
    fn the_moves_are_the_sticks() {
        assert_eq!(chord_part("b", "UI_FakeDodge", false, FOOT), Some(("right_axis_up".into(), 0)));
        assert_eq!(chord_part("right_thumb", "ToggleCrouch", false, FOOT), Some(("right_axis_down".into(), 0)));
        assert_eq!(chord_part("b_hold", "ToggleCrouch", false, FOOT), Some(("right_axis_down".into(), 0)));
        assert_eq!(chord_part("left_thumb", "ToggleSprint", false, FOOT), Some(("left_axis_up".into(), 0)));
        let click = Place { click_sprint: true, ..FOOT };
        assert_eq!(chord_part("left_thumb", "ToggleSprint", false, click), None);
        assert_eq!(chord_part("b", "Exit", false, CAR), None);
        assert_eq!(chord_part("left_thumb_hold", "HoldAutodrive", false, CAR), Some(("right_thumb".into(), 0)));
        assert_eq!(chord_part("b", "", false, FOOT), None);
    }
    #[test]
    fn a_car_has_its_own_controls() {
        assert_eq!(chord_part("right_shoulder_hold", "VehicleInsideWheel", false, CAR), Some(("right_axis_left".into(), CHORD_DPAD)));
        assert_eq!(chord_part("right_shoulder", "ShootPrimary", false, CAR), Some(("right_trigger".into(), 0)));
        // the phone's tabs: the D-pad's chord, in a car too (both of its D-pad's sides switch the one other tab)
        assert_eq!(chord_part("right_shoulder", "popup_next", false, CAR), Some(("right_axis_right".into(), CHORD_DPAD)));
        assert_eq!(chord_part("left_shoulder", "popup_prior", false, FOOT), Some(("right_axis_left".into(), CHORD_DPAD)));
        assert_eq!(chord_part("left_shoulder", "popup_prior", true, FOOT), Some(("left_axis_left".into(), CHORD_DPAD)));
        assert_eq!(chord_part("dpad_left_hold", "VehicleVisualCustomization", false, CAR), Some(("dpad_left_hold".into(), UNREACHABLE)));
        assert_eq!(chord_part("dpad_left_hold", "PocketRadio", false, FOOT), Some(("right_axis_left".into(), CHORD_DPAD)));
        assert_eq!(chord_part("dpad_up", "UseConsumable", false, CAR), Some(("right_axis_up".into(), CHORD_DPAD)));
    }
}

/// The parts of vrport\ui\vr_hud_hints.inkatlas (tools/controls_icons/make_hud_hints.py) the joysticks are.
const ATLAS_STICKS: &[&str] = &[
    "ls", "ls_up", "ls_down", "ls_vertical", "ls_press", "ls_left", "ls_right", "ls_horizontal", "rs", "rs_up", "rs_down",
    "rs_left", "rs_right", "rs_horizontal", "rs_vertical", "rs_press",
];
#[test]
fn every_stick_glyph_of_the_pad_atlas_is_a_joystick_of_the_ports_atlas() {
    use crate::prompts::{is_stick_part, stick_glyph};
    let mut seen = alloc::vec::Vec::new();
    for stick in ["left", "right"] {
        for rest in ["axis_up", "axis_down", "axis_left", "axis_right", "axis_updown", "axis_leftright", "axis_all", "thumb"] {
            for hold in ["", "_hold"] {
                let part = alloc::format!("{stick}_{rest}{hold}");
                assert!(is_stick_part(&part), "{part}");
                let glyph = stick_glyph(&part).unwrap_or_else(|| panic!("{part} has no joystick"));
                assert!(ATLAS_STICKS.contains(&glyph), "{part} -> {glyph}");
                assert_eq!(glyph.starts_with('l'), stick == "left", "{part} -> {glyph}");
                seen.push(glyph);
            }
        }
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), ATLAS_STICKS.len());
}
#[test]
fn the_other_pad_glyphs_are_no_sticks() {
    use crate::prompts::{is_stick_part, stick_glyph};
    for part in ["dpad_up", "dpad_left_hold", "a", "x_hold", "left_shoulder", "right_trigger", "left_trigger_hold", "back", "kb_f"] {
        assert!(!is_stick_part(part), "{part}");
        assert_eq!(stick_glyph(part), None, "{part}");
    }
}
#[test]
fn every_part_a_chord_shows_for_a_stick_has_a_joystick() {
    use crate::prompts::*;
    // what chord_part gives the D-pad, the zoom, the gadget, the dash, the crouch and the sprint: each a joystick
    let foot = Place { menu: false, mounted: false, click_sprint: false, right_sprint: false };
    let car = Place { menu: false, mounted: true, click_sprint: false, right_sprint: false };
    for (part, action, at) in [
        ("dpad_up", "", foot),
        ("dpad_left_right", "", foot),
        ("dpad_down_hold", "", car),
        ("dpad_up", "ZoomIn", foot),
        ("right_shoulder", "UseCombatGadget", foot),
        ("b", "Dodge", foot),
        ("b", "ToggleCrouch", foot),
        ("left_thumb", "ToggleSprint", foot),
    ] {
        for mirrored in [false, true] {
            let (mapped, _) = chord_part(part, action, mirrored, at).unwrap_or_else(|| panic!("{part} {action}"));
            assert!(is_stick_part(&mapped) && stick_glyph(&mapped).is_some(), "{part} {action} -> {mapped}");
        }
    }
}

#[test]
fn the_sprint_on_the_right_stick_shows_its_push() {
    use crate::prompts::{chord_part, Place};
    let at = Place { right_sprint: true, ..Place::default() };
    assert_eq!(chord_part("left_thumb", "ToggleSprint", false, at), Some(("right_axis_up".into(), 0)));
}
#[test]
fn a_grip_held_lightly_is_one_squeeze() {
    let mut g = crate::scanner::GripClick::default();
    let seen: alloc::vec::Vec<bool> = [0.0, 0.5, 0.71, 0.6, 0.72, 0.36, 0.34, 0.5, NAN].into_iter().map(|v| g.update(v)).collect();
    assert_eq!(seen, [false, false, true, true, true, true, false, false, false]);
}
#[test]
fn a_swapped_press_keeps_its_way() {
    use crate::swap_xa::*;
    const B: u16 = 0x2000;
    let mut s = SwapXa::default();
    assert_eq!(s.update(A | B, true, false), A | B, "nothing to take: A is the jump");
    assert_eq!(s.update(A, true, true), A, "a prompt appeared under a held A");
    assert_eq!(s.update(0, true, true), 0);
    assert_eq!(s.update(A, true, true), X, "something to take: A takes it");
    assert_eq!(s.update(A, true, false), X, "the prompt went: the hold is still the interaction's");
    assert_eq!(s.update(A | X, true, false), X, "both: A still X, X pressed as it is");
    assert_eq!(s.update(0, true, false), 0);
    assert_eq!(s.update(A | X, true, true), A | X, "both traded at once");
    // out of play nothing is traded, and a press made there stays as it is
    assert_eq!(s.update(0, true, true), 0);
    assert_eq!(s.update(A, false, true), A);
    assert_eq!(s.update(A, true, true), A);
    assert_eq!(s.update(0, true, true), 0);
    assert_eq!(s.update(X, true, true), A);
    assert_eq!(s.update(X, false, true), X, "a menu opened under a traded press");
}
#[test]
fn when_a_press_is_swapped() {
    use crate::swap_xa::swaps;
    assert!(!swaps(0, true, 0));
    assert!(swaps(1, false, 0));
    assert!(swaps(2, true, 0) && !swaps(2, false, 0));
    assert!(swaps(2, false, 501), "unheard from, A must still interact");
}
#[test]
fn the_left_sticks_long_press_is_the_pause_menu() {
    use crate::menu_press::*;
    // held for `ms` at 10 ms a frame, then let go; the pulses felt, the release's L3 withheld, the button that followed
    let press = |ms: u64, used: bool, allowed: bool, menu: bool| {
        let mut p = MenuPress::default();
        let (mut now, mut pulses) = (1000u64, 0);
        for _ in 0..ms / 10 {
            pulses += u32::from(p.step(true, used, allowed, menu, now).pulse);
            now += 10;
        }
        let end = p.step(false, false, allowed, menu, now);
        let held = p.step(false, false, allowed, menu, now + MenuPress::PRESS_MS - 10);
        assert_eq!(held.button, end.button);
        assert_eq!(p.step(false, false, allowed, menu, now + MenuPress::PRESS_MS).button, 0, "a press, not a hold");
        (pulses, end.long, end.button)
    };
    assert_eq!(press(300, false, true, false), (0, false, 0), "a click is the L3 it was");
    assert_eq!(press(800, false, true, false), (1, true, BACK));
    assert_eq!(press(800, false, true, true), (1, true, START), "the menus go on with Start");
    assert_eq!(press(2000, false, true, false), (4, true, 0), "held past the limit: nothing, and three pulses said so");
    assert_eq!(press(800, true, true, false), (0, false, 0), "a chord's click is the chord's");
    assert_eq!(press(800, false, false, false), (0, false, 0), "the VR UI takes the input");
}
#[test]
fn the_two_sticks_are_the_map_or_the_vr_menu() {
    use crate::both_sticks::*;
    // the left held, the right clicked `ms` at 10 ms a frame, then let go (the left first when `left_first`): the pulses,
    // the map asked for, and whether an R3 of its own could come out of a right stick still in
    let chord = |ms: u64, vr_menu: bool, left_first: bool| {
        let mut b = BothSticks::default();
        assert_eq!(b.step(true, false, 0.0, vr_menu, 900), BothResult::default());
        let (mut now, mut pulses) = (1000u64, 0);
        for _ in 0..ms / 10 {
            let r = b.step(true, true, 0.0, vr_menu, now);
            assert!(r.spent && !r.map);
            pulses += u32::from(r.pulse);
            now += 10;
        }
        let together = ms as f64 / 1000.0;
        if left_first {
            assert!(b.step(false, true, together, vr_menu, now).spent, "the right stick still in is the chord's");
            now += 10;
            let r = b.step(false, false, together, vr_menu, now);
            assert!(!r.spent);
            return (pulses, r.map);
        }
        let map = b.step(true, false, together, vr_menu, now).map;
        assert_eq!(b.step(false, false, together, vr_menu, now + BothSticks::PRESS_MS - 10).map, map, "held past the game's 0.4 s");
        assert!(!b.step(false, false, together, vr_menu, now + BothSticks::PRESS_MS).map);
        assert!(!b.step(false, true, together, vr_menu, now + 2000).spent, "a click of its own again");
        (pulses, map)
    };
    assert_eq!(chord(300, true, false), (0, true));
    assert_eq!(chord(300, true, true), (0, false), "the left stick let go first: nothing");
    assert_eq!(chord(1200, true, false), (1, false), "the VR menu's");
    assert_eq!(chord(2200, true, false), (4, false));
    assert_eq!(chord(1200, false, false), (0, false), "no VR menu, no pulse for it");
}
mod jump {
    use crate::jump_gesture::*;
    const HEIGHT: f64 = -0.30;
    const SPEED: f64 = 1.5;
    /// Both hands from `from` up by `rise` in `ms` (a swing: slow, fast, slow) at 90 frames a second, `skew` the left's
    /// share of the right's rise, the gap moving by `open`.
    fn climb(g: &mut JumpGesture, t0: f64, from: f64, rise: f64, ms: f64, skew: f64, open: f64) -> Option<Climb> {
        let dt = 1.0 / 90.0;
        let n = (ms / 1000.0 / dt).ceil() as i32;
        let mut end = None;
        for i in -1..=n + 2 {
            let k = (i.max(0) as f64 / n as f64).min(1.0);
            let k = k * k * (3.0 - 2.0 * k);
            let s = Sample { right: from + rise * k, left: from + rise * k * skew, gap: 0.35 + open * k };
            end = end.or(g.step(s, t0 + i as f64 * dt, HEIGHT, SPEED));
        }
        end
    }
    fn jumped(c: Option<Climb>) -> bool {
        c.is_some_and(|c| c.jump)
    }
    #[test]
    fn the_measured_hops_jump_seated_and_standing() {
        assert!(jumped(climb(&mut JumpGesture::default(), 1.0, -0.44, 0.26, 145.0, 1.0, 0.05)));
        assert!(jumped(climb(&mut JumpGesture::default(), 1.0, -0.62, 0.38, 240.0, 0.97, 0.14)));
    }
    #[test]
    fn the_other_gestures_do_not() {
        let no = |from, rise, ms, skew, open| climb(&mut JumpGesture::default(), 1.0, from, rise, ms, skew, open);
        assert!(!jumped(no(-0.45, 0.27, 900.0, 1.0, 0.0)), "the hands only raised");
        assert!(!jumped(no(-0.60, 0.40, 368.0, 1.0, -0.16)), "the headset taken off");
        assert!(!jumped(no(-0.60, 0.40, 220.0, 0.3, 0.0)), "one hand");
        assert!(!jumped(no(-0.60, 0.40, 220.0, 1.0, -0.20)), "one hand brought to the other");
        assert!(!jumped(no(-0.50, 0.12, 120.0, 1.0, 0.0)), "too short a climb");
        assert!(!jumped(no(-0.15, 0.20, 140.0, 1.0, 0.0)), "the hands already up");
    }
    #[test]
    fn one_gesture_is_one_jump() {
        let mut g = JumpGesture::default();
        assert!(jumped(climb(&mut g, 1.0, -0.5, 0.35, 200.0, 1.0, 0.05)));
        g.reset();
        assert!(!jumped(climb(&mut g, 1.4, -0.5, 0.35, 200.0, 1.0, 0.05)), "inside the cooldown");
        g.reset();
        assert!(jumped(climb(&mut g, 2.5, -0.5, 0.35, 200.0, 1.0, 0.05)));
    }
}

#[test]
fn the_engines_load_is_the_share_of_the_rev_limit() {
    use crate::engine_beats::load;
    assert_eq!(load(3550.0, 0.0), 0.5, "no usable limit: the overheat effect's");
    assert_eq!(load(4000.0, 8000.0), 0.5);
    assert_eq!(load(9000.0, 8000.0), 1.0);
    assert_eq!((load(f32::NAN, 8000.0), load(-10.0, 8000.0)), (0.0, 0.0));
}

#[test]
fn the_engines_beats_get_denser_and_stronger_with_the_revs() {
    use crate::engine_beats::EngineBeats;
    let a_second_at_90hz = |load: f32| {
        let mut e = EngineBeats::NEW;
        (1..=90).filter_map(|f| e.step(true, load, f64::from(f) / 90.0)).fold((0, 0.0), |(n, _), b| (n + 1, b.amplitude))
    };
    let (idle, full) = (a_second_at_90hz(0.0), a_second_at_90hz(1.0));
    assert!((7..=9).contains(&idle.0) && (28..=38).contains(&full.0), "{idle:?} {full:?}");
    assert!(idle.1 < 0.1 && full.1 > 0.5);
}

#[test]
fn the_engines_beats_follow_a_gear_change_and_start_again_with_the_hand() {
    use crate::engine_beats::EngineBeats;
    let strength = |e: &mut EngineBeats, load, from: f64| (0..60).find_map(|f| e.step(true, load, from + f64::from(f) / 90.0)).unwrap().amplitude;
    let mut e = EngineBeats::NEW;
    let full = strength(&mut e, 1.0, 10.0);
    let shifting = strength(&mut e, 0.2, 10.01);
    assert!(shifting < full && shifting > 0.16, "on its way down, not there at once: {shifting}");
    assert_eq!(e.step(false, 0.2, 10.5), None);
    assert!(e.step(true, 0.2, 10.51).is_some(), "a hand back on the wheel feels it at once");
}

#[test]
fn a_strike_taps_once() {
    use crate::strike::Strike;
    let mut s = Strike::NONE;
    assert!(!s.step(0.06, 1000, 0.2), "a slow first step");
    assert!(s.step(0.4, 1011, 0.2), "and the stop");
    assert!((1..50).all(|k| !s.step(0.5, 1011 + 11 * k, 0.2)), "nothing more while it stays on");
    let off = 1011 + 11 * 49;
    assert!(!s.step(0.5, off + 90, 0.2), "a flicker is the same touch");
    assert!(s.step(0.5, off + 90 + 101, 0.2), "a tenth of a second off, a new one");
    let mut slow = Strike::NONE;
    assert!(!slow.step(0.1, 1000, 0.2) && !slow.step(0.1, 1060, 0.2) && !slow.step(0.5, 1090, 0.2), "pressed harder later is no strike");
    let mut on_it = Strike::NONE;
    on_it.resting(2000);
    assert!(!on_it.step(1.0, 2010, 0.05) && !on_it.step(1.0, 2100, 0.05), "on it from the start");
    assert!(on_it.step(1.0, 2300, 0.05), "struck after it was off");
    assert!(!Strike::NONE.clone().step(2.0, 1000, 0.0), "off");
}

#[test]
fn the_free_hands_take_turns_until_one_finds_something() {
    use crate::pointing::Pointing;
    const DT: f32 = 1.0 / 90.0;
    let mut p = Pointing::default();
    let both = [true, true];
    assert_eq!(p.step(both, false, DT), Some(1), "the right one first");
    let turns: alloc::vec::Vec<_> = (0..40).map(|_| p.step(both, false, DT)).collect();
    assert!(turns.contains(&Some(0)) && turns.contains(&Some(1)));
    assert!(turns.windows(2).filter(|w| w[0] != w[1]).count() <= 7, "each is tried for a few frames");
    // the game still names what the other hand pointed at as this one takes over
    while p.step(both, false, DT) != Some(0) {}
    assert_eq!(p.step(both, true, DT), Some(0));
    while p.step(both, false, DT) == Some(0) {}
    assert!((0..5).all(|_| p.step(both, false, DT) == Some(1)), "that was no find of the left hand's: it did not keep the ray");
    // a find is kept, through a short miss
    assert!((0..30).all(|_| p.step(both, true, DT) == Some(1)));
    assert!((0..30).all(|_| p.step(both, false, DT) == Some(1)));
    assert!((0..5).any(|_| p.step(both, false, DT) == Some(0)), "and given up after a longer one");
}

#[test]
fn only_a_free_hand_points() {
    use crate::pointing::Pointing;
    let mut p = Pointing::default();
    assert!((0..50).all(|_| p.step([true, false], false, 0.011) == Some(0)), "a gun in the right one");
    assert_eq!(p.step([false, true], true, 0.011), Some(1));
    assert_eq!(p.step([false, false], true, 0.011), None, "two guns, or both hands on one");
}

#[test]
fn a_hand_laid_on_a_device_presses_it_once() {
    use crate::laid_on::LaidOn;
    const DT: f32 = 0.01;
    let mut d = LaidOn::NEW;
    let frames = |d: &mut LaidOn, offered, contact, n: usize| (0..n).filter(|_| d.step(offered, contact, DT)).count();
    assert_eq!(frames(&mut d, true, false, 50), 0, "pointed at");
    let held = frames(&mut d, true, true, 300);
    assert!((115..=125).contains(&held), "held for the holds, then let go with the hand still on it: {held}");
    assert_eq!(frames(&mut d, true, false, 10) + frames(&mut d, true, true, 100), 0, "a flicker is the same touch");
    assert_eq!(frames(&mut d, true, false, 40), 0);
    assert!(frames(&mut d, true, true, 5) == 5, "a new touch");
}

#[test]
fn a_device_that_answered_is_not_pressed_again_under_the_same_hand() {
    use crate::laid_on::LaidOn;
    const DT: f32 = 0.01;
    let mut d = LaidOn::NEW;
    assert!((0..10).all(|_| d.step(true, true, DT)));
    assert!(d.step(false, false, DT), "an offer missing for a frame is no answer");
    assert!(d.step(true, true, DT));
    assert!((0..40).filter(|_| d.step(false, false, DT)).count() <= 16);
    assert!((0..200).all(|_| !d.step(true, true, DT)), "offered again with the hand still there: the door stays open");
    assert!((0..40).all(|_| !d.step(true, false, DT)) && d.step(true, true, DT), "off it and on it again");
}
