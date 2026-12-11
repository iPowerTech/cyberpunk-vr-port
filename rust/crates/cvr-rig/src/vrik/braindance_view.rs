//! The braindance's held view (cvr_camera::braindance) for the sites that compose the head onto the scene's camera,
//! LocateCamera's buffer and PatchCamera's components, so that they agree.
use super::live_reads::input_controls;
use super::remote_camera::cvr_in_braindance;
use super::roomscale_move::now_us;
use super::xinput::InputControls;
use cvr_camera::braindance::{BraindanceView, Stick};
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};

extern "C" {
    static g_bdActive: AtomicI32;
    static g_bdScenePoseValid: AtomicI32;
    static g_bdScenePosFP: [AtomicI32; 3];
    static g_lookStickX: AtomicU32;
    fn cvr_cpp_verbose_log() -> i32;
}
static VIEW: Mutex<BraindanceView> = Mutex::new(BraindanceView::NEW);
fn view() -> MutexGuard<'static, BraindanceView> {
    VIEW.lock().unwrap_or_else(|p| p.into_inner())
}

/// A braindance's recording has the camera: not its editor, where the player flies their own, and not an ordinary
/// scene's camera, which is the comfort filter's.
unsafe fn playing() -> bool {
    cvr_in_braindance() && g_bdActive.load(Ordering::Relaxed) != 0 && g_bdScenePoseValid.load(Ordering::Acquire) != 0
}
unsafe fn say(text: &str) {
    if cvr_cpp_verbose_log() != 0 {
        super::env::log(text);
    }
}
/// At every located camera: past the recording what was held of it is dropped, so the next one takes its own.
pub unsafe fn release_when_over() {
    if !playing() {
        let was = core::mem::replace(&mut *view(), BraindanceView::NEW);
        if was.holds() {
            say("[braindance] the recording gave the camera back: the view is let go\n");
        }
    }
}
/// What the head composes onto instead of `scene`, the recording's orientation now. None: follow the recording.
pub unsafe fn base(scene: &[f32; 4]) -> Option<[f32; 4]> {
    if !playing() {
        return None;
    }
    let mut lc = InputControls::default();
    input_controls(&mut lc);
    let stick = Stick {
        axis: f32::from_bits(g_lookStickX.load(Ordering::Relaxed)),
        snap_deg: if lc.snap_turn != 0 { lc.snap_turn_angle_deg.max(1.0) } else { 0.0 },
    };
    let mut v = view();
    let held = v.holds();
    let (base, snap) = v.base(scene, stick, now_us())?;
    drop(v);
    if !held {
        say("[braindance] the view is held: the head and the right stick turn it\n");
    }
    cvr_host::snap_turn::note(snap); // FSR3 takes the frame that shows it for a cut
    Some(base)
}
/// From the recording's place to the viewpoint held, in the engine's fixed point. An offset: whatever else the camera
/// carries stays.
pub unsafe fn position_offset() -> Option<[i32; 3]> {
    if !playing() {
        return None;
    }
    let scene = [0, 1, 2].map(|i| g_bdScenePosFP[i].load(Ordering::Relaxed));
    let mut v = view();
    let before = v.held_at();
    let held = v.position(scene, cvr_settings::fork_controls::current().bd_hold_radius, now_us())?;
    drop(v);
    if before != Some(held) {
        let at = held.map(|p| p as f32 / 131_072.0);
        let what = if before.is_some() { "the recording went past the radius: the viewpoint steps to" } else { "the viewpoint is held at" };
        say(&format!("[braindance] {what} ({:.2} {:.2} {:.2})\n", at[0], at[1], at[2]));
    }
    Some([0, 1, 2].map(|i| held[i].wrapping_sub(scene[i])))
}
