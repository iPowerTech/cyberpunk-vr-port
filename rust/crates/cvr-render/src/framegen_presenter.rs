//! THE FRAME GENERATOR'S PRESENTER (formerly src/Framegen/Presenter.cpp, with include/Framegen/FramePolicy.hpp's Cadence
//! and CanInterpolate): which picture a display cycle shows -- the newest real capture, a generated midpoint between the
//! previous real capture and it, or the real endpoint a midpoint was shown ahead of -- and the generation itself, through
//! the generator (framegen_generator.rs).
//!
//! A generated midpoint is always followed by its real endpoint: the pending endpoint is never replaced with a newer
//! capture, or motion reverses or skips time. The selected image may be a midpoint or the pending real B while the newest
//! capture is already C: timing and identity follow the selected pixels.
//!
//! The frame each cycle hands it is the frame loop's newest captured pair (formerly OpenXRFrameLoop.cpp's fgFrame,
//! cvr_xr_framegen_select): both eyes' pictures, poses, FOVs and labels, the frame generator's inputs
//! (framegen_inputs.rs' records), and the pair's read lease (ReadLease, the captured pictures' reservations in the
//! capture state, xr_capture_state.rs).
use core::ffi::c_void;
use core::sync::atomic::{AtomicI32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use cvr_gpu::frame_capture::{CaptureEye, EyeCamera};
use cvr_gpu::framegen_core::{self as core_fg, Settings};
use openxr_sys as xr;
use windows::core::Interface as _;
use windows::Win32::Graphics::Direct3D12::{ID3D12Fence, ID3D12Resource};

use crate::framegen_inputs::{cvr_framegen_release_inputs, cvr_framegen_retain_inputs, Inputs};
use crate::ofxr::{BridgeCheck, BridgeStatus};

/// cvr::framegen::Identity: a frame's serial, tracking origin, engine frame, the eyes' pose ids, capture time, and
/// whether it is a stereo pair with matching inputs (and a camera reset).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Identity {
    pub serial: u64,
    pub origin: u64,
    pub native_frame: u32,
    pub pose: [u64; 2],
    pub captured_ms: f64,
    pub stereo: bool,
    pub inputs: bool,
    pub reset: bool,
}
const _: () = assert!(
    core::mem::size_of::<Identity>() == 56
        && core::mem::offset_of!(Identity, pose) == 24
        && core::mem::offset_of!(Identity, captured_ms) == 40
        && core::mem::offset_of!(Identity, stereo) == 48
);

/// FramePolicy.hpp CanInterpolate: two consecutive engine frames of one stereo pair line, inputs matching, no reset, both
/// poses labelled, at most 100 ms apart.
pub fn can_interpolate(a: &Identity, b: &Identity) -> bool {
    let dt = b.captured_ms - a.captured_ms;
    a.serial != 0
        && b.serial > a.serial
        && a.origin == b.origin
        && a.origin != 0
        && b.native_frame.wrapping_sub(a.native_frame) == 1
        && a.stereo
        && b.stereo
        && a.inputs
        && b.inputs
        && !b.reset
        && a.pose[0] != 0
        && a.pose[1] != 0
        && b.pose[0] != 0
        && b.pose[1] != 0
        && dt.is_finite()
        && dt > 0.0
        && dt <= 100.0
}

/// cvr::framegen::Cadence::Next.
#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Next {
    Repeat = 0,
    #[default]
    Real = 1,
    Midpoint = 2,
    PendingReal = 3,
    /// FSR3 extrapolation's frame shown on a cycle that would repeat the real one (main's 5fa0c8b57: counted as a
    /// generated frame, not as a repeat).
    Extrapolated = 4,
}
/// FramePolicy.hpp Cadence.
#[derive(Default)]
struct Cadence {
    pending: u64,
    displayed: u64,
}
impl Cadence {
    fn select(&self, serial: u64, pair_ready: bool, enabled: bool) -> Next {
        if self.pending != 0 {
            return Next::PendingReal;
        }
        if serial == 0 || serial == self.displayed {
            return Next::Repeat;
        }
        if enabled && pair_ready {
            Next::Midpoint
        } else {
            Next::Real
        }
    }
    fn accepted(&mut self, kind: Next, serial: u64) {
        if kind == Next::Midpoint {
            self.pending = serial;
        } else if kind == Next::Real || kind == Next::PendingReal {
            self.displayed = serial;
            self.pending = 0;
        }
    }
    fn reset(&mut self) {
        self.pending = 0;
        self.displayed = 0;
    }
}

/// A reference to the frame generator's inputs record (retained, released when dropped).
pub(crate) struct InputsRef(*const Inputs);
impl InputsRef {
    /// Takes over one reference.
    fn adopt(p: *const Inputs) -> Option<Self> {
        (!p.is_null()).then_some(Self(p))
    }
    pub(crate) fn get(&self) -> &Inputs {
        // SAFETY: a held reference.
        unsafe { &*self.0 }
    }
}
impl Clone for InputsRef {
    fn clone(&self) -> Self {
        // SAFETY: a held reference.
        Self(unsafe { cvr_framegen_retain_inputs(self.0) })
    }
}
impl Drop for InputsRef {
    fn drop(&mut self) {
        // SAFETY: the reference held, released once.
        unsafe { cvr_framegen_release_inputs(self.0) };
    }
}

/// cvr::framegen::ReadLease: a captured pair's read reservation -- each picture pinned in the capture state with a
/// reference of the lease's own, held while a selection, the pending real endpoint or a generation reads it, and released
/// through the capture state (ReleaseCapturedRead) once the GPU passed the fence its last read ends at.
struct ReadLease {
    resources: [*mut c_void; 2],
    fence: AtomicU64,
    /// The submit fence the reads are counted on (a reference of the lease's own).
    submit: Option<ID3D12Fence>,
}
// SAFETY: the pictures' references are the lease's own; the capture state is thread-safe.
unsafe impl Send for ReadLease {}
unsafe impl Sync for ReadLease {}
impl Drop for ReadLease {
    fn drop(&mut self) {
        let fence = self.fence.load(Relaxed);
        for &resource in &self.resources {
            if resource.is_null() {
                continue;
            }
            // SAFETY: the lease's fence reference.
            let completed = self
                .submit
                .as_ref()
                .map_or(u64::MAX, |f| unsafe { f.GetCompletedValue() });
            // SAFETY: the lease's own reference, handed over.
            unsafe {
                crate::xr_capture_state::cvr_xr_capture_release_read(resource, fence, completed)
            };
        }
    }
}
/// A reference to a read lease (shared_ptr<ReadLease>).
#[derive(Clone)]
pub(crate) struct Lease(Arc<ReadLease>);
impl Lease {
    fn raise(&self, value: u64) {
        self.0.fence.fetch_max(value, Relaxed);
    }
}

/// cvr::framegen::Frame.
#[derive(Clone)]
struct Frame {
    identity: Identity,
    color: [usize; 2],
    pose: [xr::Posef; 2],
    fov: [xr::Fovf; 2],
    inputs: [Option<InputsRef>; 2],
    lease: Option<Lease>,
    /// The HUD in its pictures (hud_frame.rs HANDLED | MAIN_SHOWN).
    hud: u32,
}
/// The zeroed pose (the C++ `{}`).
fn zero_pose() -> xr::Posef {
    xr::Posef {
        orientation: xr::Quaternionf {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 0.0,
        },
        position: xr::Vector3f {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
    }
}
impl Default for Frame {
    fn default() -> Self {
        let pose = zero_pose();
        let fov = xr::Fovf {
            angle_left: 0.0,
            angle_right: 0.0,
            angle_up: 0.0,
            angle_down: 0.0,
        };
        Self {
            identity: Identity::default(),
            color: [0; 2],
            pose: [pose; 2],
            fov: [fov; 2],
            inputs: [None, None],
            lease: None,
            hud: 0,
        }
    }
}

/// What the frame loop gets back of the cycle's selection: the pictures it shows and whether they are synthetic.
#[repr(C)]
pub struct SelectedOut {
    pub color: [*mut c_void; 2],
    pub synthetic: bool,
    /// The HUD in the pictures (hud_frame.rs HANDLED | MAIN_SHOWN): none in a generated one.
    pub hud: u32,
}
const _: () = assert!(core::mem::size_of::<SelectedOut>() == 24);

/// The selected frame as the depth layer reads it (depth_layer.rs): synthetic or not, its identity, the eyes' poses and
/// the frame generator's inputs (references of its own).
pub(crate) struct DepthSource {
    pub synthetic: bool,
    pub identity: Identity,
    pub pose: [xr::Posef; 2],
    inputs: [Option<InputsRef>; 2],
}
impl DepthSource {
    pub fn input(&self, eye: usize) -> Option<&Inputs> {
        self.inputs[eye].as_ref().map(InputsRef::get)
    }
}
/// The selection handed out last, for the depth layer (none before a select or after its submission).
pub(crate) fn depth_source() -> Option<DepthSource> {
    let p = presenter();
    p.last.as_ref().map(|s| DepthSource {
        synthetic: s.synthetic,
        identity: s.frame.identity,
        pose: s.frame.pose,
        inputs: s.frame.inputs.clone(),
    })
}

struct Selection {
    frame: Frame,
    kind: Next,
    /// Sources read by generation even when its displayed image is synthetic.
    generated_from: Option<Lease>,
    synthetic: bool,
    /// Display cycle `xrWaitFrame` return time when this selection was built (for consumer-parity pacing).
    cycle_ms: f64,
}

struct Presenter {
    external_bridge: BridgeCheck,
    cadence: Cadence,
    generator: *mut crate::framegen_generator::Generator,
    retire_generator: bool,
    /// Disabled with everything retired (the generator reset, FSR3 released): the polls and releases are skipped.
    idle: bool,
    pending: Frame,
    previous: Frame,
    primed: bool,
    generated_serial: u64,
    sdk_frame: u64,
    /// The selection handed out last: its leases' fences are raised when it is submitted.
    last: Option<Selection>,
    /// The backend the cycles ran with: a change starts over.
    active_backend: i32,
    /// FSR3 extrapolation (the fork's order): the capture to predict from once its own copy has gone out, on that
    /// cycle's device; the one whose prediction waits for a cycle, not before `predict_due_ms`; and the one
    /// predicted from (its pose half a frame ahead).
    predict_make: u64,
    /// FSR3 interpolation: the capture whose generation the frame loop's gate made before the cycle, whether it was made,
    /// and when the GPU was done with it (0 until then).
    prepared: (u64, bool, f64),
    predict_on: usize,
    predict_due_ms: f64,
    predict_next: u64,
    predicted_serial: u64,
    predicted_pose: [xr::Posef; 2],
    /// The fork's FSR3 rules: whether the prediction asked for is shown (a frame made only to measure the generation
    /// again is not), and the captures in a row too short for the generation (every 30th is made all the same).
    predict_show: bool,
    too_fast: u32,
    /// The panel's own period (the shortest predicted: SteamVR predicts two or four of them while it throttles), and when
    /// the GPU finished the last new capture (0 unknown).
    panel_ms: f64,
    done_ms: f64,
    /// FSR3's pair in the game-paced frame loop: the game's interval at the last new capture, and when the second of the
    /// pair (the real endpoint, the extrapolated frame) goes -- half of it after the first (the fork's s_realDueMs).
    interval_ms: f64,
    owed_ms: f64,
}
// SAFETY: the XR thread's own presenter, used under the lock.
unsafe impl Send for Presenter {}
static PRESENTER: LazyLock<Mutex<Presenter>> = LazyLock::new(|| {
    Mutex::new(Presenter {
        external_bridge: BridgeCheck::default(),
        cadence: Cadence::default(),
        generator: crate::framegen_generator::cvr_framegen_generator_new(),
        retire_generator: false,
        idle: false,
        pending: Frame::default(),
        previous: Frame::default(),
        primed: false,
        generated_serial: 0,
        sdk_frame: 0,
        last: None,
        active_backend: 1,
        predict_make: 0,
        prepared: (0, false, 0.0),
        predict_on: 0,
        predict_due_ms: 0.0,
        predict_next: 0,
        predicted_serial: 0,
        predicted_pose: [zero_pose(); 2],
        predict_show: false,
        too_fast: 0,
        panel_ms: 0.0,
        interval_ms: 0.0,
        owed_ms: 0.0,
        done_ms: 0.0,
    })
});
fn presenter() -> MutexGuard<'static, Presenter> {
    PRESENTER.lock().unwrap_or_else(|e| e.into_inner())
}

extern "C" {
    static CyberpunkVR_FramegenCapture: AtomicI32;
}

fn status(text: &core::ffi::CStr, active: bool) {
    // SAFETY: a NUL-terminated text.
    unsafe { core_fg::cvr_framegen_status(text.as_ptr(), active) }
}
pub(crate) fn diagnostics() -> bool {
    extern "C" {
        static CyberpunkVR_RuntimeDiagnostics: i32;
    }
    // SAFETY: an export of the C++ half.
    unsafe { core::ptr::read_volatile(&raw const CyberpunkVR_RuntimeDiagnostics) != 0 }
}

/// THE FORK'S GENERATION REPORT (F10 GENERAL > Diagnostics > "Verbose log", live): once a second, one [fsr3-diag] line
/// -- how many display cycles reached the presenter and what each showed, how many new captures came and, for each that
/// made no generated frame, why (the history not primed, the engine frames not consecutive, the projection changed,
/// the capture interval too short for the display period or the generation's GPU time), and what the runtime accepted.
mod gen_diag {
    use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use windows::Win32::Graphics::Direct3D12::ID3D12Fence;

    pub const CYCLES: usize = 0;
    pub const NO_PAIR: usize = 1;
    pub const OFF: usize = 2;
    pub const RETIRE: usize = 3;
    pub const NO_INPUTS: usize = 4;
    pub const NO_LEASE: usize = 5;
    pub const PENDING: usize = 6;
    pub const FSR3_OFF: usize = 7;
    pub const REPEAT: usize = 8;
    pub const NEW: usize = 9;
    pub const UNPRIMED: usize = 10;
    pub const GAP: usize = 11;
    pub const OTHER: usize = 12;
    pub const PROJECTION: usize = 13;
    pub const SHORT_PERIOD: usize = 14;
    pub const SHORT_GEN: usize = 15;
    pub const MADE: usize = 16;
    pub const FAILED: usize = 17;
    pub const MIDPOINT: usize = 18;
    pub const HIDDEN: usize = 19;
    pub const ACC_REAL: usize = 20;
    pub const ACC_REPEAT: usize = 21;
    pub const ACC_MIDPOINT: usize = 22;
    pub const ACC_PENDING: usize = 23;
    pub const ACC_EXTRA: usize = 24;
    pub const REFUSED: usize = 25;
    pub const BRIDGE: usize = 26;
    pub const GENERIC: usize = 27;
    pub const NO_SLOT: usize = 28;
    pub const MEASURE: usize = 29;
    const N: usize = 30;
    static C: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
    /// The last engine-frame gap that broke a pair, and the consecutive pairs' capture intervals (microseconds).
    pub static LAST_GAP: AtomicU64 = AtomicU64::new(0);
    static INTERVAL_US: AtomicU64 = AtomicU64::new(0);
    static INTERVALS: AtomicU64 = AtomicU64::new(0);
    static AGE_US: AtomicU64 = AtomicU64::new(0);
    static AGES: AtomicU64 = AtomicU64::new(0);
    static NEXT_MS: AtomicU64 = AtomicU64::new(0);

    pub fn add(i: usize) {
        C[i].fetch_add(1, Relaxed);
    }
    pub fn interval(ms: f64) {
        INTERVAL_US.fetch_add((ms * 1000.0) as u64, Relaxed);
        INTERVALS.fetch_add(1, Relaxed);
    }
    /// How long the GPU had finished a new capture when its display cycle began (0 when it finished in the cycle).
    pub fn age(ms: f64) {
        AGE_US.fetch_add((ms.max(0.0) * 1000.0) as u64, Relaxed);
        AGES.fetch_add(1, Relaxed);
    }
    /// The headset copies' wait: for the real and the generated frames apart, how many, the sum and the worst of the
    /// microseconds from the copy's submission to its end on the GPU.
    static COPY: [[AtomicU64; 3]; 2] = [const { [const { AtomicU64::new(0) }; 3] }; 2];
    pub static COPY_GENERATED: AtomicU64 = AtomicU64::new(0);
    type Copy = (ID3D12Fence, u64, f64, usize, Option<(ID3D12Fence, [Mark; 2])>);
    /// A mark on the copy's queue: the queue, the mark fence's value, when it was put there.
    type Mark = (usize, u64, f64);
    /// The marks' fence, its last value, and this cycle's two: where the cycle first uses the queue, and right before the
    /// copy, behind whatever the cycle made the queue wait for.
    static MARKS: std::sync::Mutex<(Option<ID3D12Fence>, u64, [Mark; 2])> = std::sync::Mutex::new((None, 0, [(0, 0, 0.0); 2]));
    /// The copy's time in its three parts, per kind, [sum, worst] in microseconds: the queue's earlier work (the runtime's),
    /// the waits of the cycle's own, the copy itself with the time the GPU gave to others before it.
    static PARTS: [[[AtomicU64; 2]; 3]; 2] = [const { [const { [const { AtomicU64::new(0) }; 2] }; 3] }; 2];
    /// A mark put on `queue` (verbose log; null: none this cycle).
    pub fn mark(queue: *mut core::ffi::c_void, at: usize) {
        use windows::Win32::Graphics::Direct3D12::{ID3D12CommandQueue, ID3D12Device, D3D12_FENCE_FLAG_NONE};
        if !on() {
            return;
        }
        let mut marks = MARKS.lock().unwrap_or_else(|e| e.into_inner());
        marks.2[at] = (0, 0, 0.0);
        // SAFETY: the caller's live queue or null; plain calls on it and on its device.
        unsafe {
            let Some(q) = windows::core::Interface::from_raw_borrowed(&queue) else { return };
            let q: &ID3D12CommandQueue = q;
            if marks.0.is_none() {
                let mut device: Option<ID3D12Device> = None;
                marks.0 = q.GetDevice(&mut device).ok().and(device).and_then(|d| d.CreateFence(0, D3D12_FENCE_FLAG_NONE).ok());
            }
            marks.1 += 1;
            let value = marks.1;
            if marks.0.as_ref().is_some_and(|f| q.Signal(f, value).is_ok()) {
                marks.2[at] = (queue as usize, value, cvr_xr::tracking::now_ms());
            }
        }
    }
    static COPIES: std::sync::OnceLock<std::sync::mpsc::Sender<Copy>> = std::sync::OnceLock::new();
    /// The copy just submitted signals `fence` with `value` at its end: a thread of its own waits for it (verbose log).
    pub fn copy(fence: &ID3D12Fence, value: u64) {
        if !on() {
            return;
        }
        let kind = COPY_GENERATED.load(Relaxed) as usize & 1;
        let sender = COPIES.get_or_init(|| {
            let (sender, copies) = std::sync::mpsc::channel::<Copy>();
            let _ = std::thread::Builder::new().name("CVR headset copy times".into()).spawn(move || {
                // SAFETY: a held fence; without an event the call returns once the value is reached.
                let reached = |f: &ID3D12Fence, value| {
                    unsafe { f.SetEventOnCompletion(value, windows::Win32::Foundation::HANDLE::default()) }.is_ok().then(cvr_xr::tracking::now_ms)
                };
                for (fence, value, submitted_ms, kind, marks) in copies {
                    let marked = marks.and_then(|(f, [a, b])| Some((a.2, reached(&f, a.1)?, b.2, reached(&f, b.1)?)));
                    let Some(done_ms) = reached(&fence, value) else { continue };
                    let us = ((done_ms - submitted_ms).max(0.0) * 1000.0) as u64;
                    if let Some((a_put, a, b_put, b)) = marked {
                        for (part, ms) in [a - a_put, b - a.max(b_put), done_ms - b.max(submitted_ms)].into_iter().enumerate() {
                            let us = (ms.max(0.0) * 1000.0) as u64;
                            PARTS[kind][part][0].fetch_add(us, Relaxed);
                            PARTS[kind][part][1].fetch_max(us, Relaxed);
                        }
                    }
                    COPY[kind][0].fetch_add(1, Relaxed);
                    COPY[kind][1].fetch_add(us, Relaxed);
                    COPY[kind][2].fetch_max(us, Relaxed);
                }
            });
            sender
        });
        let marks = {
            let m = MARKS.lock().unwrap_or_else(|e| e.into_inner());
            let [a, b] = m.2;
            m.0.clone().filter(|_| a.0 != 0 && a.0 == b.0 && a.1 < b.1).map(|f| (f, m.2))
        };
        let _ = sender.send((fence.clone(), value, cvr_xr::tracking::now_ms(), kind, marks));
    }
    fn on() -> bool {
        #[allow(non_upper_case_globals)]
        unsafe extern "C" {
            /// volatile int g_verboseLog (src/Core/VrCore.cpp): F10's "Verbose log".
            #[link_name = "?g_verboseLog@@3HC"]
            static g_verboseLog: i32;
        }
        // SAFETY: the C++ half's volatile int.
        unsafe { core::ptr::read_volatile(&raw const g_verboseLog) != 0 }
    }
    /// Once a second: the line (with the verbose log on) and the counters started again either way.
    pub fn report(period_ms: f64) {
        // SAFETY: a plain Win32 call.
        let now = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
        let next = NEXT_MS.load(Relaxed);
        if now < next || NEXT_MS.compare_exchange(next, now + 1000, Relaxed, Relaxed).is_err() {
            return;
        }
        let c: [u64; N] = core::array::from_fn(|i| C[i].swap(0, Relaxed));
        let (us, n) = (INTERVAL_US.swap(0, Relaxed), INTERVALS.swap(0, Relaxed));
        let (age_us, ages) = (AGE_US.swap(0, Relaxed), AGES.swap(0, Relaxed));
        let line = crate::fsr3::take_timeline();
        let copies: [[f64; 3]; 2] = core::array::from_fn(|k| {
            let [n, sum, worst]: [f64; 3] = core::array::from_fn(|i| COPY[k][i].swap(0, Relaxed) as f64);
            [n, sum / n.max(1.0) / 1000.0, worst / 1000.0]
        });
        let parts: [String; 2] = core::array::from_fn(|k| {
            let part = |i: usize| {
                let [sum, worst] = [0, 1].map(|j| PARTS[k][i][j].swap(0, Relaxed) as f64 / 1000.0);
                format!("{:.2}/{worst:.2}", sum / copies[k][0].max(1.0))
            };
            format!("{} {} {}", part(0), part(1), part(2))
        });
        static DROPPED: AtomicU64 = AtomicU64::new(0);
        let dropped = crate::xr_capture_state::CyberpunkVR_XrCaptureDropped.load(Relaxed);
        let dropped = dropped - DROPPED.swap(dropped, Relaxed);
        if next == 0 || !on() {
            return;
        }
        let mean = if n != 0 { us as f64 / n as f64 / 1000.0 } else { 0.0 };
        let age = if ages != 0 { age_us as f64 / ages as f64 / 1000.0 } else { 0.0 };
        cvr_host::log::write(&format!(
            "[fsr3-diag] cycles={} no-pair={} off={} retire={} bridge={} no-inputs={} no-lease={} pending={} \
             | fsr3-off={} repeat={} new={} -> unprimed={} gap={}(last {}) other={} projection={} outrun={} \
             short-gen={} measure={} no-slot={} made={} failed={} midpoint={} hidden={} generic={} | accepted real={} repeat={} midpoint={} \
             pending={} extra={} refused={} | interval {:.2} ms period {:.2} ms gen {:.2} ms age {:.2} ms (of {ages}) game {:.2} ms threaded={} \
             | from its submission the generation began {:.2} ms later (worst {:.2}), was done {:.2} ms later (worst {:.2}), of {} \
             | the headset's copy was done after {:.2} ms (worst {:.2}) for {} real, {:.2} ms (worst {:.2}) for {} generated \
             | of it (mean/worst ms) the queue's earlier work, the cycle's waits, the copy: real {} generated {} \
             | captures never shown {dropped}\n",
            c[CYCLES], c[NO_PAIR], c[OFF], c[RETIRE], c[BRIDGE], c[NO_INPUTS], c[NO_LEASE], c[PENDING],
            c[FSR3_OFF], c[REPEAT], c[NEW], c[UNPRIMED], c[GAP], LAST_GAP.load(Relaxed), c[OTHER], c[PROJECTION],
            c[SHORT_PERIOD], c[SHORT_GEN], c[MEASURE], c[NO_SLOT], c[MADE], c[FAILED], c[MIDPOINT], c[HIDDEN], c[GENERIC], c[ACC_REAL],
            c[ACC_REPEAT], c[ACC_MIDPOINT], c[ACC_PENDING], c[ACC_EXTRA], c[REFUSED], mean, period_ms,
            crate::fsr3::generation_ms(), age, crate::xr_capture_state::capture_interval_ms(), u8::from(crate::xr_manager_loop::cvr_cpp_xr_use_threaded_submit()),
            line.start_ms / f64::from(line.count.max(1)), line.start_max_ms, line.end_ms / f64::from(line.count.max(1)), line.end_max_ms, line.count,
            copies[0][1], copies[0][2], copies[0][0], copies[1][1], copies[1][2], copies[1][0], parts[0], parts[1],
        ));
    }
}

/// The next headset copy is of a generated frame, or of a real one (gen_diag's copy times).
pub(crate) fn copy_of_generated(generated: bool) {
    gen_diag::COPY_GENERATED.store(u64::from(generated), Relaxed);
}
/// This cycle's mark `at` (0 where it first uses the headset's queue, 1 right before its copy) put on `queue`; null: none.
pub(crate) fn mark_copy_queue(queue: *mut c_void, at: usize) {
    gen_diag::mark(queue, at);
}
/// The headset's copy was submitted, its end signalled on `fence`.
///
/// # Safety
/// `fence` is a live ID3D12Fence or null.
pub(crate) unsafe fn copy_submitted(fence: *mut c_void, value: u64) {
    // SAFETY: as the caller vouches.
    if let Some(fence) = unsafe { ID3D12Fence::from_raw_borrowed(&fence) } {
        gen_diag::copy(fence, value);
    }
}

/// The pose half way between two (positions averaged, orientations by the shorter arc, normalised).
fn middle(a: &xr::Posef, b: &xr::Posef) -> xr::Posef {
    let (x, y) = (&a.orientation, &b.orientation);
    let sign = if x.x * y.x + x.y * y.y + x.z * y.z + x.w * y.w < 0.0 {
        -1.0
    } else {
        1.0
    };
    let mut q = xr::Quaternionf {
        x: x.x + sign * y.x,
        y: x.y + sign * y.y,
        z: x.z + sign * y.z,
        w: x.w + sign * y.w,
    };
    let norm = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    if norm > 0.0 {
        q = xr::Quaternionf {
            x: q.x / norm,
            y: q.y / norm,
            z: q.z / norm,
            w: q.w / norm,
        };
    } else {
        q = xr::Quaternionf {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 1.0,
        };
    }
    xr::Posef {
        orientation: q,
        position: xr::Vector3f {
            x: (a.position.x + b.position.x) * 0.5,
            y: (a.position.y + b.position.y) * 0.5,
            z: (a.position.z + b.position.z) * 0.5,
        },
    }
}
fn multiply(p: &xr::Quaternionf, q: &xr::Quaternionf) -> xr::Quaternionf {
    xr::Quaternionf {
        x: p.w * q.x + p.x * q.w + p.y * q.z - p.z * q.y,
        y: p.w * q.y - p.x * q.z + p.y * q.w + p.z * q.x,
        z: p.w * q.z + p.x * q.y - p.y * q.x + p.z * q.w,
        w: p.w * q.w - p.x * q.x - p.y * q.y - p.z * q.z,
    }
}
/// `b` moved on past it by `f` of the step from `a` to `b`: position b + f(b - a), and the rotation from a to b applied
/// again, f of it, on top of b (FSR3 extrapolation's pose).
fn ahead(a: &xr::Posef, b: &xr::Posef, f: f32) -> xr::Posef {
    let (p, q) = (&a.position, &b.position);
    let position = xr::Vector3f {
        x: q.x + (q.x - p.x) * f,
        y: q.y + (q.y - p.y) * f,
        z: q.z + (q.z - p.z) * f,
    };
    let bo = &b.orientation;
    let mut from = a.orientation;
    if from.x * bo.x + from.y * bo.y + from.z * bo.z + from.w * bo.w < 0.0 {
        from = xr::Quaternionf {
            x: -from.x,
            y: -from.y,
            z: -from.z,
            w: -from.w,
        };
    }
    // b = step * a
    let mut step = multiply(
        bo,
        &xr::Quaternionf {
            x: -from.x,
            y: -from.y,
            z: -from.z,
            w: from.w,
        },
    );
    if step.w < 0.0 {
        step = xr::Quaternionf {
            x: -step.x,
            y: -step.y,
            z: -step.z,
            w: -step.w,
        };
    }
    let s = (1.0 - step.w * step.w).max(0.0).sqrt();
    let mut orientation = *bo;
    if s > 1e-6 {
        let half = step.w.min(1.0).acos() * f;
        let k = half.sin() / s;
        let q = multiply(
            &xr::Quaternionf {
                x: step.x * k,
                y: step.y * k,
                z: step.z * k,
                w: half.cos(),
            },
            bo,
        );
        let norm = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
        orientation = if norm > 0.0 {
            xr::Quaternionf {
                x: q.x / norm,
                y: q.y / norm,
                z: q.z / norm,
                w: q.w / norm,
            }
        } else {
            *bo
        };
    }
    xr::Posef { orientation, position }
}
fn camera(pose: &xr::Posef, fov: &xr::Fovf) -> EyeCamera {
    let q = &pose.orientation;
    EyeCamera {
        orientation: [q.x, q.y, q.z, q.w],
        fov: [
            fov.angle_left,
            fov.angle_right,
            fov.angle_up,
            fov.angle_down,
        ],
    }
}
fn same_projection(a: &Frame, b: &Frame) -> bool {
    for eye in 0..2 {
        let (x, y) = (&a.fov[eye], &b.fov[eye]);
        if (x.angle_left - y.angle_left).abs() > 0.001
            || (x.angle_right - y.angle_right).abs() > 0.001
            || (x.angle_up - y.angle_up).abs() > 0.001
            || (x.angle_down - y.angle_down).abs() > 0.001
        {
            return false;
        }
        let (q, r) = (&a.pose[eye].orientation, &b.pose[eye].orientation);
        if (q.x * r.x + q.y * r.y + q.z * r.z + q.w * r.w).abs() < 0.95 {
            return false;
        }
    }
    true
}
/// FrameCapture.cpp CaptureFrame: the frame's pictures, inputs and cameras to the capture tool, while it is armed.
fn capture_frame(
    device: *mut c_void,
    queue: *mut c_void,
    f: &Frame,
    cameras: &[[EyeCamera; 2]; 2],
) {
    // SAFETY: the C++ half's export.
    if unsafe { CyberpunkVR_FramegenCapture.load(Relaxed) } != 1 {
        return;
    }
    let (Some(a), Some(b)) = (&f.inputs[0], &f.inputs[1]) else {
        return;
    };
    let eye = |i: &Inputs, e: usize| CaptureEye {
        depth: i
            .depth
            .as_ref()
            .map_or(core::ptr::null_mut(), windows::core::Interface::as_raw),
        motion: i
            .motion
            .as_ref()
            .map_or(core::ptr::null_mut(), windows::core::Interface::as_raw),
        camera: &i.camera,
        eye: &cameras[e][1],
        pose_id: i.pose_id,
        frame_id: i.frame_id,
        has_motion: i.has_motion,
    };
    let eyes = [eye(a.get(), 0), eye(b.get(), 1)];
    let colors = [f.color[0] as *mut c_void, f.color[1] as *mut c_void];
    // SAFETY: the C++ half's export, live objects.
    unsafe {
        cvr_gpu::frame_capture::cvr_gpu_framegen_capture_frame(
            &raw const CyberpunkVR_FramegenCapture as *mut AtomicI32,
            device,
            queue,
            colors.as_ptr(),
            eyes.as_ptr(),
        )
    };
}

impl Presenter {
    /// Throw away both endpoints. The next valid pair primes the backend with the reset flag.
    fn reset_history(&mut self, why: &str, kept: bool) {
        if self.primed {
            // rate-limited: the first eight, then every 500th (a GPU-bound frame generator resets on each refused cycle)
            static RESETS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
            let n = RESETS.fetch_add(1, Relaxed);
            if n < 8 || n % 500 == 0 {
                let action = if kept { "history reset, resources retained" } else { "generation reset" };
                cvr_host::log::write(&format!("[framegen] {action} ({}): {why}\n", n + 1));
            }
        }
        self.predict_make = 0;
        self.predict_next = 0;
        self.predicted_serial = 0;
        self.done_ms = 0.0;
        core_fg::cvr_framegen_pacing_ready(false);
        self.cadence.reset();
        self.pending = Frame::default();
        self.previous = Frame::default();
        self.primed = false;
        self.generated_serial = 0;
    }

    fn reset(&mut self, why: &str) {
        self.reset_history(why, false);
        // AS THE FORK (its Fsr3.cpp keeps everything it made): FSR3's contexts, queue, lists and pictures stay, in a menu
        // and while it is off too; only another backend and the shutdown retire them, or a new size (fsr3.rs generate).
        if crate::fsr3::is_backend(self.active_backend) {
            crate::fsr3::reset_history();
        }
        self.retire_generator = true;
        self.poll_retirement();
    }

    fn poll_retirement(&mut self) {
        // SAFETY: the presenter's generator; the backend waits for all its fences before dropping buffers.
        if self.retire_generator && unsafe { crate::framegen_generator::cvr_framegen_generator_reset(self.generator) } {
            self.retire_generator = false;
            if !core_fg::cvr_framegen_depth_capture_enabled() {
                crate::framegen_inputs::cvr_framegen_release_all_inputs();
            }
            if core_fg::cvr_framegen_metrics_enabled() {
                core_fg::cvr_framegen_set_vram(crate::framegen_inputs::cvr_framegen_input_vram());
            }
        }
    }

    /// Generation paused. A transient pause in gameplay -- a frame not accepted, a cycle without a stereo pair, the
    /// tracking origin moved -- and any pause of a resident ANR feature reset the history only: the backend keeps its
    /// resources and the next valid pair primes it with the reset flag. Retiring them there (every backend, since PR
    /// #310) rebuilt NVIDIA's optical flow on each such cycle -- its library loaded again, its context and textures made
    /// -- with generation held until the GPU let go: under a headset's runtime (Virtual Desktop) a freeze every few
    /// seconds; before, a busy generator was simply kept. A menu, an untracked view and generation off still retire it.
    fn pause(&mut self, why: &str, settings: &Settings, transient: bool) {
        use crate::framegen_generator::{has_resident, ANR};
        // SAFETY: the presenter's generator, under its lock.
        let fsr3_active = crate::fsr3::is_backend(self.active_backend);
        let resident = settings.enabled && !self.retire_generator && unsafe { has_resident(self.generator) };
        // Retain resident GPU contexts across transient pauses (recenter, focus/visibility dips, menus) while the
        // session is running so recentering never tears down & rebuilds NVOF/DLSS-G contexts mid-frame. The fork's FSR3
        // keeps its own through every reset (below).
        if resident && (transient || settings.backend == ANR || (!fsr3_active && cvr_xr::events::session_running())) {
            self.reset_history(why, true);
            if fsr3_active {
                crate::fsr3::reset_history();
            }
        } else {
            self.reset(why);
        }
    }

    fn select(
        &mut self,
        device: *mut c_void,
        queue: *mut c_void,
        current: Frame,
        gameplay: bool,
        display_period_ms: f64,
    ) -> Selection {
        gen_diag::add(gen_diag::CYCLES);
        let mut settings = Settings::default();
        core_fg::cvr_framegen_get_settings(&mut settings);
        let idle = self.idle && !settings.enabled && settings.backend == self.active_backend && !self.retire_generator;
        if !idle {
            // SAFETY (whole body): the presenter's generator and the caller's live objects.
            unsafe { crate::framegen_generator::cvr_framegen_generator_poll(self.generator) };
            self.poll_retirement();
            crate::fsr3::poll();
            crate::fsr3::sync(&settings);
        }
        if settings.backend != self.active_backend {
            // FSR3's two modes share their resources, and the fork changes mode with the history alone (its SetSettings).
            // Retired and made again at the change, with the game drawing, they were the last thing done before the GPU
            // hung on 2026-12-07 (extrapolation to interpolation, DLSS5-NR on).
            if crate::fsr3::is_backend(settings.backend) && crate::fsr3::is_backend(self.active_backend) {
                self.reset_history("the FSR3 mode changed", true);
                crate::fsr3::reset_history();
            } else {
                self.reset("the backend changed");
            }
            self.active_backend = settings.backend;
        }
        let fsr3 = crate::fsr3::is_backend(self.active_backend) && settings.enabled;
        cvr_xr::xr_trace::WATCH_CAPTURES.store(fsr3, Relaxed);
        // The fork keeps FSR3's resources while FSR3 is the backend, on or off (0724d733): only another backend
        // releases them, so the idle skip (0.2.9) comes only with a backend other than FSR3.
        let mut fsr3_released = idle;
        if !idle && !crate::fsr3::is_backend(self.active_backend) {
            fsr3_released = crate::fsr3::release_resources();
        }
        let (c, p) = (&current.identity, &self.previous.identity);
        let gap = c.native_frame.wrapping_sub(p.native_frame);
        let pair_gap = self.primed
            && self.cadence.pending == 0
            && c.inputs
            && !c.reset
            && c.origin == p.origin
            && c.serial > p.serial
            && gap > 1
            && gap <= 4
            && c.captured_ms - p.captured_ms <= 100.0
            && same_projection(&self.previous, &current);
        core_fg::cvr_framegen_on_presentation_cycle(pair_gap);
        if !settings.enabled {
            if idle {
                // reset() without the generator and FSR3: both are retired already.
                self.reset_history("generation disabled", false);
                if !core_fg::cvr_framegen_depth_capture_enabled() {
                    crate::framegen_inputs::cvr_framegen_release_all_inputs();
                }
                if core_fg::cvr_framegen_metrics_enabled() {
                    core_fg::cvr_framegen_set_vram(crate::framegen_inputs::cvr_framegen_input_vram());
                }
            } else {
                self.reset("generation disabled");
            }
        } else if !gameplay || (self.pending.identity.serial != 0 && self.pending.identity.origin != current.identity.origin) {
            self.pause(if gameplay { "the tracking origin changed" } else { "not gameplay (a menu or an untracked view)" }, &settings, gameplay);
        }
        self.idle = !settings.enabled && !self.retire_generator && fsr3_released;
        let cycle_ms = core_fg::display_cycle_ms();
        if self.cadence.pending != 0 {
            gen_diag::add(gen_diag::PENDING);
            return Selection {
                frame: self.pending.clone(),
                kind: Next::PendingReal,
                generated_from: None,
                synthetic: false,
                cycle_ms,
            };
        }
        // a cycle without a new capture given the extrapolated frame (pending_endpoint): shown as it is
        if self.predict_next != 0
            && current.identity.serial == self.predict_next
            && current.color[0] == crate::fsr3::output(0, self.predict_next) as usize
        {
            self.predict_next = 0;
            let mut frame = current;
            frame.identity.native_frame = self.previous.identity.native_frame;
            return Selection { frame, kind: Next::Extrapolated, generated_from: None, synthetic: true, cycle_ms };
        }
        let kind = self.cadence.select(current.identity.serial, false, false);
        let mut result = Selection {
            frame: current.clone(),
            kind,
            generated_from: None,
            synthetic: false,
            cycle_ms,
        };
        if !settings.enabled
            && gameplay
            && current.identity.stereo
            && current.color[0] != 0
            && current.color[1] != 0
            && current
                .inputs
                .iter()
                .all(|i| i.as_ref().is_some_and(|i| i.get().has_depth))
            && current.inputs[0].as_ref().map(|i| i.get().frame_id)
                == current.inputs[1].as_ref().map(|i| i.get().frame_id)
        {
            let cams = [
                [
                    camera(&current.pose[0], &current.fov[0]),
                    camera(&current.pose[0], &current.fov[0]),
                ],
                [
                    camera(&current.pose[1], &current.fov[1]),
                    camera(&current.pose[1], &current.fov[1]),
                ],
            ];
            capture_frame(device, queue, &current, &cams);
        }
        if !settings.enabled || !gameplay {
            gen_diag::add(gen_diag::OFF);
            status(
                if settings.enabled {
                    c"Paused in menus or untracked views"
                } else {
                    c"Disabled"
                },
                false,
            );
            return result;
        }
        if self.retire_generator {
            gen_diag::add(gen_diag::RETIRE);
            status(c"Waiting for previous frame generation resources", false);
            return result;
        }
        match self.external_bridge.status() {
            BridgeStatus::Absent => {}
            BridgeStatus::Loaded => {
                gen_diag::add(gen_diag::BRIDGE);
                self.reset("the external OFXR bridge is loaded");
                status(
                    c"External OFXR is loaded: disarm its tray and restart before native generation",
                    false,
                );
                return result;
            }
            BridgeStatus::Unverified => {
                gen_diag::add(gen_diag::BRIDGE);
                status(
                    c"Could not verify external OFXR. Restart the game before using native frame generation",
                    false,
                );
                return result;
            }
        }
        if !current.identity.inputs || !current.identity.stereo || current.lease.is_none() {
            gen_diag::add(if current.lease.is_some() { gen_diag::NO_INPUTS } else { gen_diag::NO_LEASE });
            self.primed = false;
            self.predict_next = 0;
            self.predicted_serial = 0;
            core_fg::cvr_framegen_pacing_ready(false);
            status(
                c"Waiting for matching depth and motion vectors in both eyes",
                false,
            );
            return result;
        }
        if crate::fsr3::is_backend(self.active_backend) {
            return self.select_fsr3(device, current, self.active_backend, display_period_ms);
        }
        if current.identity.serial == self.generated_serial {
            return result;
        }
        let projection = same_projection(&self.previous, &current);
        let interpolate = self.primed
            && can_interpolate(&self.previous.identity, &current.identity)
            && projection;
        if self.primed && !interpolate && diagnostics() {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            // SAFETY: a plain Win32 call.
            let now = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
            if now >= NEXT.load(Relaxed) {
                NEXT.store(now + 1000, Relaxed);
                cvr_host::log::write(&format!(
                    "[framegen-pair] prev={}/{} now={}/{} dt={:.3} reset={} projection={}\n",
                    self.previous.identity.serial,
                    self.previous.identity.native_frame,
                    current.identity.serial,
                    current.identity.native_frame,
                    current.identity.captured_ms - self.previous.identity.captured_ms,
                    i32::from(current.identity.reset),
                    i32::from(projection)
                ));
            }
        }
        let milliseconds = if interpolate {
            current.identity.captured_ms - self.previous.identity.captured_ms
        } else {
            1000.0 / 45.0
        };
        let mut generated = false;
        let cams = [
            [
                camera(&self.previous.pose[0], &self.previous.fov[0]),
                camera(&current.pose[0], &current.fov[0]),
            ],
            [
                camera(&self.previous.pose[1], &self.previous.fov[1]),
                camera(&current.pose[1], &current.fov[1]),
            ],
        ];
        let colors = [
            current.color[0] as *mut c_void,
            current.color[1] as *mut c_void,
        ];
        let inputs = [
            current.inputs[0]
                .as_ref()
                .map_or(core::ptr::null(), |i| i.0),
            current.inputs[1]
                .as_ref()
                .map_or(core::ptr::null(), |i| i.0),
        ];
        self.sdk_frame += 1;
        // SAFETY: the presenter's generator, the caller's objects, the frame's held inputs.
        let ok = unsafe {
            crate::framegen_generator::generate_with_lease(
                self.generator,
                device,
                queue,
                colors.as_ptr(),
                inputs.as_ptr(),
                &cams,
                &settings,
                milliseconds,
                !interpolate,
                self.sdk_frame,
                &mut generated,
                current.lease.clone(),
            )
        };
        if !ok {
            self.primed = false;
            core_fg::cvr_framegen_on_skip();
            return result;
        }
        self.generated_serial = current.identity.serial;
        core_fg::cvr_framegen_pacing_ready(settings.auto_pace);
        if interpolate && generated {
            gen_diag::add(gen_diag::GENERIC);
            result.kind = Next::Midpoint;
            result.synthetic = true;
            result.generated_from = current.lease.clone();
            result.frame.identity.captured_ms =
                (self.previous.identity.captured_ms + current.identity.captured_ms) * 0.5;
            for eye in 0..2 {
                // SAFETY: the presenter's generator.
                result.frame.color[eye] = unsafe {
                    crate::framegen_generator::cvr_framegen_generator_output(
                        self.generator,
                        eye as u32,
                    )
                } as usize;
                result.frame.pose[eye] = middle(&self.previous.pose[eye], &current.pose[eye]);
                // Synthetic pixels have a blended pose, not B's receipt.
                result.frame.identity.pose[eye] = 0;
            }
            self.pending = current.clone();
            status(c"Generating with engine motion vectors and depth", true);
        } else {
            result.generated_from = current.lease.clone();
            status(c"Priming frame history", false);
        }
        let mut previous = current;
        previous.lease = None;
        previous.inputs = [None, None];
        previous.color = [0, 0];
        self.previous = previous;
        self.primed = true;
        result
    }

    /// Whether this capture follows the one before, and then the capture interval (else 0) and whether the game is faster
    /// than the display.
    fn follows(&self, current: &Frame, display_period_ms: f64) -> (bool, f64, bool) {
        let consecutive = self.primed
            && can_interpolate(&self.previous.identity, &current.identity)
            && same_projection(&self.previous, current);
        let interval = if consecutive {
            current.identity.captured_ms - self.previous.identity.captured_ms
        } else {
            0.0
        };
        let game_ms = crate::xr_capture_state::capture_interval_ms();
        (consecutive, interval, display_period_ms > 0.0 && game_ms > 0.0 && game_ms < display_period_ms)
    }

    /// The frame loop's gate has a finished capture for the next cycle: where the selection would have FSR3 interpolate
    /// to it, that is started now, so that the cycle runs with a finished frame (xr_submit.rs prepare_generation).
    fn prepare(&mut self, device: *mut c_void, current: &Frame) {
        let serial = current.identity.serial;
        if self.prepared.0 == serial {
            if self.prepared.2 == 0.0 {
                self.prepared.2 = cvr_xr::tracking::now_ms();
            }
            return;
        }
        let (consecutive, interval, outrun) = self.follows(current, self.panel_ms);
        if serial == self.generated_serial
            || self.cadence.pending != 0
            || self.retire_generator
            || !current.identity.inputs
            || !current.identity.stereo
            || current.lease.is_none()
            || !consecutive
            || outrun
            || interval <= 2.0 * crate::fsr3::generation_ms()
        {
            return;
        }
        let made = crate::fsr3::generate(device, current.color, &current.inputs, serial, interval, current.lease.clone());
        self.prepared = (serial, made, 0.0);
    }

    /// Presenter::SelectFsr3 (main's 2e123a4a3, 5fa0c8b57). INTERPOLATION: a capture that follows the previous one and
    /// leaves the time for it (longer apart than a display period, and than twice the generation's GPU time) gets the
    /// frame between them first, its real endpoint pending after; any other only primes the history. EXTRAPOLATION: the
    /// real capture is shown at once; a display cycle that would repeat it shows it half a frame ahead instead, its pose
    /// moved as far.
    fn select_fsr3(
        &mut self,
        device: *mut c_void,
        current: Frame,
        backend: i32,
        display_period_ms: f64,
    ) -> Selection {
        let serial = current.identity.serial;
        let cycle_ms = core_fg::display_cycle_ms();
        let kind = self.cadence.select(serial, false, false);
        let mut result = Selection {
            frame: current.clone(),
            kind,
            generated_from: None,
            synthetic: false,
            cycle_ms,
        };
        core_fg::cvr_framegen_publish_active_backend(backend);
        if !crate::fsr3::enabled() {
            gen_diag::add(gen_diag::FSR3_OFF);
            status(crate::fsr3::status().text, false);
            core_fg::cvr_framegen_pacing_ready(false);
            return result;
        }
        if serial == self.generated_serial {
            gen_diag::add(gen_diag::REPEAT);
            if backend != crate::fsr3::EXTRAPOLATION || result.kind != Next::Repeat {
                return result;
            }
            // the prediction made after this capture's copy: from half a game frame on, until the next capture
            if self.predicted_serial == serial
                && crate::fsr3::show_generated()
                && (self.predict_next == 0 || self.prediction_due())
            {
                if self.predict_next == serial {
                    self.predict_next = 0;
                    result.kind = Next::Extrapolated;
                }
                for eye in 0..2 {
                    result.frame.color[eye] = crate::fsr3::output(eye, serial) as usize;
                    result.frame.pose[eye] = self.predicted_pose[eye];
                    result.frame.identity.pose[eye] = 0;
                }
                result.synthetic = true;
                // as the fork: no depth layer for it (the midpoint's is moved back along the motion, not ahead)
                result.frame.inputs = [None, None];
            }
            return result;
        }
        self.predict_make = 0;
        self.predict_next = 0;
        self.predicted_serial = 0;
        // THE FORK'S RULES (its OpenXRFrameLoop.cpp, fork70-112, tested in the headset). The game runs free -- no lock at
        // half the refresh, no pacing to two display periods (cvr-gpu target_game_hz, pace_rendered_frame) -- so a
        // capture gets a generated frame only where the display has a period for it:
        // - THE GAME FASTER THAN THE DISPLAY (gameOutrunsDisplay, its mean interval: one alone jitters around the
        //   period): more captures than display periods, none is made.
        let (consecutive, interval, outrun) = self.follows(&current, display_period_ms);
        let prepared = backend == crate::fsr3::INTERPOLATION && consecutive && self.prepared.0 == serial;
        // - THE ONE RULE: a game frame shorter than twice the generation's GPU time gets none (it would not be in time);
        //   every 30th is made all the same to measure that time again, and not shown.
        let fits = prepared || (consecutive && !outrun && interval > 2.0 * crate::fsr3::generation_ms());
        self.too_fast = if fits || !consecutive || outrun { 0 } else { self.too_fast.wrapping_add(1) };
        let measure = consecutive && !outrun && !fits && self.too_fast % 30 == 0;
        self.interval_ms = interval.clamp(0.0, 100.0);
        // - AND THE DISPLAY'S OWN LIMIT: the generated frame takes this cycle and its real one, half a game frame later, the
        //   next period (or a later one when that half reaches more than half a period past it); it goes only if the
        //   game's next capture is done after that, or it and every one after it would go a period late. DONE ON THE
        //   GPU, one game interval after this one was: a capture is queued (captured_ms) up to a whole frame before --
        //   with that time, at 29 ms a frame, one generated frame in 776 was shown.
        let cycle_ms = core_fg::display_cycle_ms();
        let done_ms = cvr_xr::xr_trace::capture_done_ms(serial);
        let next_done_ms = if done_ms > 0.0 {
            done_ms + if consecutive && self.done_ms > 0.0 { done_ms - self.done_ms } else { interval }
        } else if cvr_xr::runtime_info::RUNTIME.steamvr.load(Relaxed) {
            cvr_xr::tracking::now_ms() + interval // only finished captures are taken there: this one just was
        } else {
            current.identity.captured_ms + interval
        };
        // this cycle waited for its generated frame since the capture was done, and the next one's will as long
        let next_done_ms = if prepared && done_ms > 0.0 {
            next_done_ms + (self.prepared.2 - done_ms).clamp(0.0, interval)
        } else {
            next_done_ms
        };
        let newer_done = cvr_xr::xr_trace::capture_done_ms(serial + 1) > 0.0;
        let real_after_ms = cvr_xr::tracking::now_ms() + interval * 0.5 - cycle_ms;
        let periods = ((real_after_ms - display_period_ms * 0.5) / display_period_ms).ceil().max(1.0);
        let slot = fits && !newer_done && next_done_ms > cycle_ms + periods * display_period_ms;
        if done_ms > 0.0 {
            gen_diag::age(cycle_ms - done_ms);
        }
        self.done_ms = done_ms;
        gen_diag::add(gen_diag::NEW);
        if !self.primed {
            gen_diag::add(gen_diag::UNPRIMED);
        } else if !can_interpolate(&self.previous.identity, &current.identity) {
            let gap = current.identity.native_frame.wrapping_sub(self.previous.identity.native_frame);
            if gap != 1 {
                gen_diag::LAST_GAP.store(u64::from(gap), Relaxed);
                gen_diag::add(gen_diag::GAP);
            } else {
                gen_diag::add(gen_diag::OTHER);
            }
        } else if !consecutive {
            gen_diag::add(gen_diag::PROJECTION);
        } else {
            gen_diag::interval(interval);
            if outrun {
                gen_diag::add(gen_diag::SHORT_PERIOD);
            } else if !fits {
                gen_diag::add(if measure { gen_diag::MEASURE } else { gen_diag::SHORT_GEN });
            } else if !slot {
                gen_diag::add(gen_diag::NO_SLOT);
            }
        }
        if backend == crate::fsr3::INTERPOLATION {
            // A new history starts with a real frame. The matching endpoint stays pinned until xrEndFrame accepts it.
            if !consecutive {
                crate::fsr3::reset_history();
            }
            if !consecutive || fits || measure {
                let made = if prepared {
                    self.prepared.1 && !crate::fsr3::output(0, serial).is_null() && !crate::fsr3::output(1, serial).is_null()
                } else {
                    crate::fsr3::generate(device, current.color, &current.inputs, serial, interval, current.lease.clone())
                };
                gen_diag::add(if made { gen_diag::MADE } else { gen_diag::FAILED });
                if made && slot && !crate::fsr3::show_generated() {
                    gen_diag::add(gen_diag::HIDDEN);
                }
                if made && slot && crate::fsr3::show_generated() {
                    gen_diag::add(gen_diag::MIDPOINT);
                    result.kind = Next::Midpoint;
                    result.synthetic = true;
                    result.frame.identity.captured_ms =
                        (self.previous.identity.captured_ms + current.identity.captured_ms) * 0.5;
                    for eye in 0..2 {
                        result.frame.color[eye] = crate::fsr3::output(eye, serial) as usize;
                        result.frame.pose[eye] =
                            middle(&self.previous.pose[eye], &current.pose[eye]);
                        result.frame.identity.pose[eye] = 0;
                    }
                    // as the fork (StereoDepthPolicy.hpp, Reject::Synthetic): no depth layer for it, and no pass for one in
                    // the headset's copy
                    result.frame.inputs = [None, None];
                    self.pending = current.clone();
                }
            }
        } else if (fits || measure) && crate::fsr3::show_generated() {
            // The real capture now; its prediction is made once its copy has gone out (submitted) and shown on the cycle
            // nearest to half a game frame later, if no newer capture is done by then (one made to measure is not shown).
            for eye in 0..2 {
                self.predicted_pose[eye] = ahead(&self.previous.pose[eye], &current.pose[eye], 0.5);
            }
            self.predict_make = serial;
            self.predict_on = device as usize;
            self.predict_show = fits;
            self.predict_due_ms = cycle_ms + (interval - display_period_ms) * 0.5;
        }
        self.primed = true;
        self.generated_serial = serial;
        self.previous.identity = current.identity;
        self.previous.pose = current.pose;
        self.previous.fov = current.fov;
        let st = crate::fsr3::status();
        core_fg::cvr_framegen_pacing_ready(
            st.ready || (backend == crate::fsr3::EXTRAPOLATION && fits),
        );
        status(st.text, st.ready && !st.faulted);
        result
    }

    /// The display cycle running is the one nearest to half a game frame after the real frame's, or a later one.
    fn prediction_due(&self) -> bool {
        core_fg::display_cycle_ms() >= self.predict_due_ms
    }

    fn submitted(&mut self, fence: *mut c_void, value: u64, accepted: bool, retain_endpoint: bool) {
        if let Some(result) = &self.last {
            if let Some(lease) = &result.frame.lease {
                lease.raise(value);
            }
            if let Some(lease) = &result.generated_from {
                lease.raise(value);
            }
        }
        // SAFETY: the presenter's generator and the submit fence.
        unsafe {
            crate::framegen_generator::cvr_framegen_generator_consumer_fence(
                self.generator,
                fence,
                value,
            )
        };
        if crate::fsr3::is_backend(self.active_backend) {
            crate::fsr3::consumer_fence(fence, value);
        }
        let Some(result) = self.last.take() else {
            return;
        };
        // A transient swapchain/submit failure must not discard B after its midpoint was accepted: the pinned endpoint is
        // kept for the next cycle; a recenter, a menu transition or an explicit reset still invalidates it (main's 0.2.4).
        gen_diag::add(match (accepted, result.kind) {
            (false, _) => gen_diag::REFUSED,
            (true, Next::Real) => gen_diag::ACC_REAL,
            (true, Next::Repeat) => gen_diag::ACC_REPEAT,
            (true, Next::Midpoint) => gen_diag::ACC_MIDPOINT,
            (true, Next::PendingReal) => gen_diag::ACC_PENDING,
            (true, Next::Extrapolated) => gen_diag::ACC_EXTRA,
        });
        if !accepted {
            if !retain_endpoint || result.kind != Next::PendingReal {
                let mut settings = Settings::default();
                core_fg::cvr_framegen_get_settings(&mut settings);
                self.pause(if retain_endpoint { "a frame not accepted (not a pending real one)" } else { "a frame not accepted" }, &settings, true);
            }
            return;
        }
        self.cadence
            .accepted(result.kind, result.frame.identity.serial);
        if result.kind == Next::Midpoint
            || (self.active_backend == crate::fsr3::EXTRAPOLATION && result.kind == Next::Real)
        {
            core_fg::on_consumer_cycle(result.cycle_ms);
        }
        if core_fg::cvr_framegen_metrics_enabled() {
            core_fg::cvr_framegen_on_submitted(
                result.frame.identity.serial,
                result.synthetic,
                result.kind == Next::Repeat,
                core_fg::cvr_framegen_now_ms(),
            );
        }
        if result.kind == Next::PendingReal {
            self.pending = Frame::default();
        }
        if matches!(result.kind, Next::Midpoint | Next::Real) {
            self.owed_ms = cvr_xr::tracking::now_ms() + self.interval_ms * 0.5;
        }
        // FSR3 EXTRAPOLATION: the real frame's copy has gone out and waits for nothing of ours; only now, on FSR3's
        // compute queue behind that copy, it is moved half a game frame ahead.
        let serial = result.frame.identity.serial;
        if result.kind == Next::Real && self.predict_make != 0 && self.predict_make == serial {
            self.predict_make = 0;
            let f = &result.frame;
            let made = crate::fsr3::generate(self.predict_on as *mut c_void, f.color, &f.inputs, serial, 0.0, f.lease.clone());
            gen_diag::add(if made { gen_diag::MADE } else { gen_diag::FAILED });
            if made && self.predict_show {
                self.predicted_serial = serial;
                self.predict_next = serial;
            }
        }
    }

    /// The extrapolated frame for a cycle without a new capture, once it is due. With the GPU behind, the capture before
    /// the running one is already shown and is not taken again: such a cycle never reaches the selection on its own.
    fn prediction(&self, origin: u64) -> Option<Owed> {
        let serial = self.predict_next;
        if serial == 0 || self.previous.identity.origin != origin || !crate::fsr3::show_generated() || !self.prediction_due() {
            return None;
        }
        let color = [0, 1].map(|eye| crate::fsr3::output(eye, serial));
        if color[0].is_null() || color[1].is_null() {
            return None;
        }
        for c in color {
            // FSR3's own picture, which no capture writes: the read is counted only for the caller's release
            crate::xr_capture_state::cvr_xr_capture_pin(c);
            retain(c as usize);
        }
        Some(Owed {
            color,
            serial,
            captured_ms: self.previous.identity.captured_ms,
            poses: self.predicted_pose,
            fovs: self.previous.fov,
            pose_ids: [0; 2],
            inputs: [core::ptr::null(); 2],
        })
    }
}

/// The frame loop's newest captured pair for the presenter (formerly OpenXRFrameLoop.cpp's fgFrame): the main eye's
/// picture and the second eye's, the eyes' poses, FOVs and labels, the serial and capture time (written back with the
/// selected frame's), and the frame generator's inputs.
#[repr(C)]
pub struct CapturedSelectIn {
    pub device: *mut c_void,
    pub queue: *mut c_void,
    /// The submit fence (ID3D12Fence) the reads are counted on.
    pub submit_fence: *mut c_void,
    /// The main eye's picture and the second eye's (the frame loop's pinned references).
    pub color: *mut c_void,
    pub second: *mut c_void,
    pub poses: *mut [xr::Posef; 2],
    pub fovs: *mut [xr::Fovf; 2],
    pub pose_ids: *mut [u64; 2],
    pub serial: *mut u64,
    pub captured_ms: *mut f64,
    /// The inputs references, handed over (null when none).
    pub inputs: [*const Inputs; 2],
    /// The tracking origin's serial.
    pub origin: u64,
    pub view_count: u32,
    pub main_eye: u32,
    pub gameplay: bool,
    /// The HUD in the captured pictures (hud_frame.rs HANDLED | MAIN_SHOWN).
    pub hud: u32,
}
const _: () = assert!(
    core::mem::size_of::<CapturedSelectIn>() == 120
        && core::mem::offset_of!(CapturedSelectIn, inputs) == 80
        && core::mem::offset_of!(CapturedSelectIn, gameplay) == 112
);

/// One more reference to a live picture.
fn retain(resource: usize) {
    let p = resource as *mut c_void;
    // SAFETY: a live picture of the caller's.
    if let Some(r) = unsafe { ID3D12Resource::from_raw_borrowed(&p) } {
        core::mem::forget(r.clone());
    }
}

/// THE CYCLE'S SELECTION (formerly OpenXRFrameLoop.cpp's fgFrame and Presenter::Select): with both eyes' pictures of a
/// two-view frame, the frame built -- its identity's inputs those of one engine frame with depth and motion, each eye's
/// labelled with its pose and the tracking origin, a camera reset carried --, with generation on and such inputs the
/// pair's read lease taken (both pictures pinned, or none), and the presenter's choice made: the poses, FOVs, labels,
/// serial and capture time written back with the selected frame's, `out` its pictures -> true. Without a pair, the presenter reset -> false. The inputs references are taken over either way.
///
/// # Safety
/// `input` and `out` are valid with their pointers; the device, queue, fence and pictures live.
#[no_mangle]
pub unsafe extern "C" fn cvr_xr_framegen_select(
    input: *const CapturedSelectIn,
    out: *mut SelectedOut,
) -> bool {
    // SAFETY: the caller's records.
    let (Some(i), Some(out)) = (unsafe { input.as_ref() }, unsafe { out.as_mut() }) else {
        return false;
    };
    let inputs = [InputsRef::adopt(i.inputs[0]), InputsRef::adopt(i.inputs[1])];
    gen_diag::report(cvr_xr::submit_state::SUBMIT.predicted_display_period_ns.load(Relaxed) as f64 * 1e-6);
    if i.color.is_null() || i.second.is_null() || i.view_count != 2 {
        gen_diag::add(gen_diag::NO_PAIR);
        // Under SteamVR a pending endpoint outlives a cycle without a pair (main's 0.2.4); a menu or a stopped session
        // resets it there too.
        if !cvr_xr::runtime_info::RUNTIME.steamvr.load(Relaxed) || !i.gameplay {
            let mut p = presenter();
            p.last = None;
            let mut settings = Settings::default();
            core_fg::cvr_framegen_get_settings(&mut settings);
            p.pause(if i.gameplay { "a cycle without a stereo pair" } else { "a cycle without a pair outside gameplay" }, &settings, i.gameplay);
        }
        drop(inputs);
        return false;
    }
    // SAFETY: the caller's locals.
    let (poses, fovs, ids, serial, captured_ms) = unsafe {
        (
            &mut *i.poses,
            &mut *i.fovs,
            &mut *i.pose_ids,
            &mut *i.serial,
            &mut *i.captured_ms,
        )
    };
    let frame = captured_frame(i, inputs, poses, fovs, ids, *serial, *captured_ms);
    let mut p = presenter();
    // the headset's display period, as the frame loop's last xrWaitFrame predicted it
    let display_period_ms =
        cvr_xr::submit_state::SUBMIT.predicted_display_period_ns.load(Relaxed) as f64 * 1e-6;
    if display_period_ms > 0.0 && (p.panel_ms == 0.0 || display_period_ms < p.panel_ms) {
        p.panel_ms = display_period_ms;
    }
    let panel_ms = p.panel_ms;
    let selection = p.select(i.device, i.queue, frame, i.gameplay, panel_ms);
    for eye in 0..2 {
        poses[eye] = selection.frame.pose[eye];
        fovs[eye] = selection.frame.fov[eye];
        ids[eye] = selection.frame.identity.pose[eye];
    }
    // The selected image may be a midpoint or the pending real B while the newest capture is already C: timing and
    // identity follow the selected pixels too.
    *serial = selection.frame.identity.serial;
    *captured_ms = selection.frame.identity.captured_ms;
    *out = SelectedOut {
        color: [
            selection.frame.color[0] as *mut c_void,
            selection.frame.color[1] as *mut c_void,
        ],
        synthetic: selection.synthetic,
        hud: if selection.synthetic { 0 } else { selection.frame.hud },
    };
    p.last = Some(selection);
    true
}

/// The taken pair as the presenter's frame: its identity, its poses and FOVs, the generator's inputs and, while it can be
/// generated from, its read lease.
fn captured_frame(
    i: &CapturedSelectIn,
    inputs: [Option<InputsRef>; 2],
    poses: &[xr::Posef; 2],
    fovs: &[xr::Fovf; 2],
    ids: &[u64; 2],
    serial: u64,
    captured_ms: f64,
) -> Frame {
    let main = (i.main_eye & 1) as usize;
    let mut frame = Frame::default();
    frame.color[main] = i.color as usize;
    frame.color[main ^ 1] = i.second as usize;
    let id = &mut frame.identity;
    id.serial = serial;
    id.origin = i.origin;
    id.captured_ms = captured_ms;
    id.stereo = true;
    id.inputs = match (&inputs[0], &inputs[1]) {
        (Some(a), Some(b)) => a.get().frame_id == b.get().frame_id,
        _ => false,
    };
    for eye in 0..2 {
        frame.pose[eye] = poses[eye];
        frame.fov[eye] = fovs[eye];
        let id = &mut frame.identity;
        id.pose[eye] = ids[eye];
        if let Some(r) = &inputs[eye] {
            let r = r.get();
            id.native_frame = r.frame_id;
            id.inputs = id.inputs
                && r.has_depth
                && r.has_motion
                && r.pose_id == ids[eye]
                && r.origin == id.origin;
            id.reset = id.reset || r.camera.reset;
        }
    }
    frame.inputs = inputs;
    frame.hud = i.hud;
    if core_fg::cvr_framegen_enabled() && frame.identity.inputs {
        let fence = i.submit_fence;
        let mut lease = ReadLease {
            resources: [core::ptr::null_mut(); 2],
            fence: AtomicU64::new(0),
            // SAFETY: the caller's live fence.
            submit: unsafe { ID3D12Fence::from_raw_borrowed(&fence) }.cloned(),
        };
        for eye in 0..2 {
            if crate::xr_capture_state::cvr_xr_capture_pin(frame.color[eye] as *mut c_void) {
                retain(frame.color[eye]);
                lease.resources[eye] = frame.color[eye] as *mut c_void;
            }
        }
        if !lease.resources[0].is_null() && !lease.resources[1].is_null() {
            frame.lease = Some(Lease(Arc::new(lease)));
        }
    }
    frame
}

/// Whether FSR3's interpolation runs: what the gate may start before the cycle.
pub(crate) fn interpolating() -> bool {
    let mut settings = Settings::default();
    core_fg::cvr_framegen_get_settings(&mut settings);
    settings.enabled
        && settings.backend == crate::fsr3::INTERPOLATION
        && presenter().active_backend == settings.backend
        && crate::fsr3::enabled()
}

/// The next cycle's capture, given to the generator before it (Presenter::prepare).
///
/// # Safety
/// As cvr_xr_framegen_select; the inputs' references are handed over.
pub(crate) unsafe fn prepare(i: &CapturedSelectIn) {
    let inputs = [InputsRef::adopt(i.inputs[0]), InputsRef::adopt(i.inputs[1])];
    if i.color.is_null() || i.second.is_null() || !i.gameplay {
        return;
    }
    // SAFETY: the caller's locals.
    let frame = unsafe { captured_frame(i, inputs, &*i.poses, &*i.fovs, &*i.pose_ids, *i.serial, *i.captured_ms) };
    presenter().prepare(i.device, &frame);
}
/// Presenter::Submitted for the selection handed out last: its leases' fences raised to `value`, the generator told the
/// consumer's fence; accepted, the cadence moves on, else everything resets.
///
/// # Safety
/// `fence` is the submit's ID3D12Fence or null.
#[no_mangle]
pub unsafe extern "C" fn cvr_framegen_presenter_submitted(
    fence: *mut c_void,
    value: u64,
    accepted: bool,
) {
    presenter().submitted(fence, value, accepted, false);
}
/// Presenter::Submitted with retainEndpoint: a refused cycle under SteamVR keeps the real endpoint a midpoint led to.
///
/// # Safety
/// As cvr_framegen_presenter_submitted.
pub unsafe fn submitted_retaining(fence: *mut c_void, value: u64, accepted: bool, retain_endpoint: bool) {
    presenter().submitted(fence, value, accepted, retain_endpoint);
}

/// The real endpoint a midpoint already accepted by the runtime owns (Presenter::PendingFrame), for a cycle whose new
/// capture is not ready or lacks its pair: both pictures pinned and referenced (the caller's, ReleaseCapturedRead ends
/// them), its inputs retained (handed to the selection).
pub struct Owed {
    pub color: [*mut c_void; 2],
    pub serial: u64,
    pub captured_ms: f64,
    pub poses: [xr::Posef; 2],
    pub fovs: [xr::Fovf; 2],
    pub pose_ids: [u64; 2],
    pub inputs: [*const Inputs; 2],
}
/// The owed endpoint of the current tracking origin, or FSR3's extrapolated frame when that is due, or None.
pub fn pending_endpoint(origin: u64) -> Option<Owed> {
    let p = presenter();
    if p.cadence.pending == 0 {
        return p.prediction(origin);
    }
    let owed = &p.pending;
    if owed.identity.origin != origin || owed.lease.is_none() || owed.color[0] == 0 || owed.color[1] == 0 {
        return None;
    }
    let mut color = [core::ptr::null_mut(); 2];
    for eye in 0..2 {
        let c = owed.color[eye] as *mut c_void;
        if crate::xr_capture_state::cvr_xr_capture_pin(c) {
            retain(owed.color[eye]);
            color[eye] = c;
        }
    }
    if color[0].is_null() || color[1].is_null() {
        for c in color {
            if !c.is_null() {
                // SAFETY: pin + retain just acquired above, no GPU read submitted yet.
                unsafe { crate::xr_capture_state::cvr_xr_capture_release_read(c, 0, u64::MAX) };
            }
        }
        return None;
    }
    let inputs = [0, 1].map(|eye| {
        owed.inputs[eye].as_ref().map_or(core::ptr::null(), |r| {
            // SAFETY: a held reference, one more taken for the caller.
            unsafe { cvr_framegen_retain_inputs(r.0) }
        })
    });
    Some(Owed {
        color,
        serial: owed.identity.serial,
        captured_ms: owed.identity.captured_ms,
        poses: owed.pose,
        fovs: owed.fov,
        pose_ids: owed.identity.pose,
        inputs,
    })
}
/// What is left to show of the pair begun, for the game-paced frame loop: in how many ms it goes, and whether it is the
/// real endpoint after a midpoint (nothing goes before it) or the extrapolated frame (a newer capture goes instead).
pub fn owed() -> Option<(f64, bool)> {
    let p = presenter();
    let real = p.cadence.pending != 0;
    (real || p.predict_next != 0).then(|| (p.owed_ms - cvr_xr::tracking::now_ms(), real))
}
/// Presenter::Reset.
#[no_mangle]
pub extern "C" fn cvr_framegen_presenter_reset() {
    presenter_reset("an explicit reset (Presenter::Reset)");
}
fn presenter_reset(why: &str) {
    let mut p = presenter();
    p.last = None;
    p.reset(why);
    crate::fsr3::release_resources();
}
/// The cycle trace's view of the selection handed out last: its cadence kind and native frame ((-1, 0) without one).
pub fn last_selection_trace() -> (f64, f64) {
    let p = presenter();
    p.last.as_ref().map_or((-1.0, 0.0), |s| (s.kind as i32 as f64, s.frame.identity.native_frame as f64))
}
/// Presenter::Pending: a real endpoint waits after a midpoint.
#[no_mangle]
pub extern "C" fn cvr_framegen_presenter_pending() -> bool {
    presenter().cadence.pending != 0
}
/// Order `queue` behind the generator's async compute queue when active (no-op on shared queues).
pub(crate) fn queue_wait_for_generator(queue: *mut c_void) {
    let p = presenter();
    // SAFETY: the presenter's live generator and the caller's queue.
    unsafe {
        crate::framegen_generator::queue_wait_for_last(p.generator, queue);
    }
}
/// Presenter::WantsFsr3Cycle: FSR3 has a frame for one more display cycle -- the real endpoint after an interpolated
/// frame, or the extrapolated frame after the real one (the inline frame loop runs a second cycle for it).
pub fn wants_fsr3_cycle() -> bool {
    let p = presenter();
    (p.active_backend == crate::fsr3::INTERPOLATION && p.cadence.pending != 0) || p.predict_next != 0
}
