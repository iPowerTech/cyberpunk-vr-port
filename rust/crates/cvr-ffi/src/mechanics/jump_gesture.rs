//! THE JUMP GESTURE (xr_jump_gesture): both hands flicked up press the game's Jump (cvr_input::jump_gesture decides, the
//! XInput merge presses), from the solved palms and the view -- the poses its numbers were measured with.
use super::lobby_spawn::native;
use crate::script_call::Value;
use cvr_input::jump_gesture::{JumpGesture, Sample};
use std::sync::Mutex;
use std::time::Instant;

unsafe extern "C" {
    fn cvr_cpp_xr_get_shared_slot(slot: i32) -> f32;
    static g_hasWeaponEquipped: bool;
}
/// A vehicle, or a grip held: not the one of the hand with the gun, which xr_weapon_grip_hold keeps closed.
fn busy() -> bool {
    // SAFETY: reads of the shared block (0 when it is not there) and of plain state.
    unsafe {
        let held = |slot: i32| cvr_cpp_xr_get_shared_slot(slot) > 0.5;
        let gun = core::ptr::read_volatile(&raw const g_hasWeaponEquipped).then(|| cvr_rig::vrik::weapon_arm::cvr_anim_weapon_in_left_hand());
        held(31) || (held(49) && gun != Some(false)) || (held(155) && gun != Some(true))
    }
}

fn sample() -> Option<Sample> {
    let place = |name: &str, args: &[Value]| native::<[f32; 4]>(name, args).filter(|v| v[3] > 0.5);
    let eyes = place("VRViewWorldPos", &[])?;
    let right = place("VRPalmWorldPos", &[Value::Int32(1)])?;
    let left = place("VRPalmWorldPos", &[Value::Int32(0)])?;
    Some(Sample {
        right: f64::from(right[2] - eyes[2]),
        left: f64::from(left[2] - eyes[2]),
        gap: f64::from((right[0] - left[0]).hypot(right[1] - left[1])),
    })
}

pub(super) fn tick() {
    static STATE: Mutex<Option<(JumpGesture, Instant)>> = Mutex::new(None);
    let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
    let (gesture, epoch) = state.get_or_insert_with(|| (JumpGesture::default(), Instant::now()));
    let fork = cvr_settings::fork_controls::current();
    let sample = if fork.jump_gesture == 0 || busy() { None } else { sample() };
    let Some(s) = sample else {
        gesture.reset();
        return;
    };
    let now = epoch.elapsed().as_secs_f64();
    let Some(climb) = gesture.step(s, now, f64::from(fork.jump_gesture_height), f64::from(fork.jump_gesture_speed)) else { return };
    if climb.jump {
        cvr_rig::vrik::xinput::press_jump();
    }
    // a jump and what came near one, to set the height and the speed by
    if climb.jump || climb.rise > 0.09 {
        cvr_host::vlog!(
            "[jump] {}: rise {:.2} m in {:.0} ms, {:.2} m/s, hands at {:.2} and {:.2} m over the eyes\n",
            if climb.jump { "JUMP" } else { climb.why },
            climb.rise,
            climb.seconds * 1000.0,
            climb.speed,
            s.right,
            s.left
        );
    }
}
