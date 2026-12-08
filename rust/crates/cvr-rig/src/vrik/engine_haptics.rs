//! THE ENGINE IN THE HAND ON THE WHEEL (the fork's xr_vehicle_engine_haptics, off by default): the mounted vehicle's revs as
//! the driving mechanic last read them, for the haptics' tick (cvr_input::engine_beats makes the beats).
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

static LOAD: AtomicU32 = AtomicU32::new(0);
/// When the revs were last published (GetTickCount64, 0: never).
static STAMP_MS: AtomicU64 = AtomicU64::new(0);

/// The mounted vehicle's revs, now.
pub fn publish(rpm: f32, rpm_max: f32) {
    LOAD.store(cvr_input::engine_beats::load(rpm, rpm_max).to_bits(), Relaxed);
    STAMP_MS.store(super::physhands::tick_ms(), Relaxed);
}
pub(super) fn load() -> f32 {
    f32::from_bits(LOAD.load(Relaxed))
}
pub(super) fn fresh(driving: bool, now_ms: u64) -> bool {
    cvr_settings::haptic_route::vehicle_fresh(driving, now_ms, STAMP_MS.load(Relaxed))
}
pub(super) fn clear() {
    LOAD.store(0, Relaxed);
    STAMP_MS.store(0, Relaxed);
}
