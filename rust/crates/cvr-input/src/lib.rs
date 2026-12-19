//! Stick, keypad and trigger input shared by Pico 4 and Quest 3 (formerly `include/Hooks/AnalogStick.hpp`,
//! `KeypadInput.hpp` and `WeaponTrigger.hpp`).
//!
//! Every function here must give the C++ answer bit for bit: `tools/analog_input_tests` runs both on the same
//! inputs. The C++ standard library's `min`/`clamp` keep a NaN where Rust's `f32::min`/`f32::clamp` would not (or
//! would panic), so the two helpers below spell out MSVC's definitions instead of calling the Rust ones.

#![no_std]
extern crate alloc;

/// MSVC `std::min(a, b)`: `b < a ? b : a`.
#[inline(always)]
pub fn cpp_min(a: f32, b: f32) -> f32 {
    if b < a {
        b
    } else {
        a
    }
}

/// MSVC `std::clamp(v, lo, hi)`: `hi < v ? hi : v < lo ? lo : v`. A NaN `v` passes through, as in C++.
#[inline(always)]
pub fn cpp_clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// THE MODIFIER of the D-pad and of the VR menu's swipe (2026-11-24): on a controller with a thumbrest (Quest 3 and
/// the other Touch controllers) the LEFT thumb resting on its thumbrest for more than 0.2 s; on every other one the
/// left stick held in. The input loop publishes the raw states; the D-pad chord and the menu's swipe read them.
pub mod modifier {
    use core::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::*};
    /// The thumbrests touched now (left, right), and whether this controller has a thumbrest at all (it has reported
    /// a touch).
    pub static THUMBREST: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
    pub static THUMBREST_SEEN: AtomicBool = AtomicBool::new(false);
    /// When the modifier's thumbrest touch began (ms, 0 untouched).
    static THUMBREST_SINCE: AtomicU64 = AtomicU64::new(0);
    /// The left stick held in now.
    pub static LEFT_CLICK: AtomicBool = AtomicBool::new(false);
    /// The menu's swipe was made with the left stick held: its release is no sprint.
    pub static SWIPE_USED_CLICK: AtomicBool = AtomicBool::new(false);
    pub const THUMBREST_HOLD_MS: u64 = 200;
    /// The hand whose thumbrest is the modifier (0 left, 1 right): the left one, the right one when a left-hander's
    /// sticks are traded (xr_left_handed_bindings 2) -- the chord is mirrored with the rest of the controls, its
    /// direction then on the left stick.
    pub static SIDE: AtomicU8 = AtomicU8::new(0);
    /// How the D-pad is reached, for the HUD's hints: 0 the left stick held in, 1 a thumbrest, 2 PSVR2's Triangle touch.
    pub static SCHEME: AtomicU8 = AtomicU8::new(0);
    /// The controllers have the pad's own D-pad and bumpers (Steam Frame): no chord stands in for them.
    pub static NATIVE_PAD: AtomicBool = AtomicBool::new(false);
    pub const SCHEME_CLICK: u8 = 0;
    pub const SCHEME_THUMBREST: u8 = 1;
    pub const SCHEME_TRIANGLE: u8 = 2;
    /// The input loop's frame: the raw thumbrests and the left click, at `now` ms; the modifier's thumbrest is the
    /// left one (`side` 0) or the right one.
    pub fn publish(thumbrest: [bool; 2], left_click: bool, now: u64) {
        publish_side(thumbrest, 0, left_click, now);
    }
    pub fn publish_side(thumbrest: [bool; 2], side: u8, left_click: bool, now: u64) {
        if thumbrest[0] || thumbrest[1] {
            THUMBREST_SEEN.store(true, Relaxed);
        }
        THUMBREST[0].store(thumbrest[0], Relaxed);
        THUMBREST[1].store(thumbrest[1], Relaxed);
        let side = side.min(1);
        if SIDE.swap(side, Relaxed) != side {
            // the other hand's touch never counts as this one's hold
            THUMBREST_SINCE.store(0, Relaxed);
        }
        if thumbrest[side as usize] {
            let _ = THUMBREST_SINCE.compare_exchange(0, now.max(1), Relaxed, Relaxed);
        } else {
            THUMBREST_SINCE.store(0, Relaxed);
        }
        LEFT_CLICK.store(left_click, Relaxed);
        if !left_click {
            SWIPE_USED_CLICK.store(false, Relaxed);
        }
    }
    /// This controller uses the thumbrest scheme.
    pub fn thumbrest_controller() -> bool {
        THUMBREST_SEEN.load(Relaxed)
    }
    /// The modifier's thumbrest held past 0.2 s at `now` ms.
    pub fn thumbrest_held(now: u64) -> bool {
        let since = THUMBREST_SINCE.load(Relaxed);
        since != 0 && now.saturating_sub(since) >= THUMBREST_HOLD_MS
    }
    /// The modifier held: the thumbrest's on a thumbrest controller, else the left stick's.
    pub fn held(now: u64) -> bool {
        if thumbrest_controller() {
            thumbrest_held(now)
        } else {
            LEFT_CLICK.load(Relaxed)
        }
    }
}

pub mod stick {
    use super::cpp_min;

    pub const DEFAULT_DEADZONE: f32 = 0.15;
    pub const DEFAULT_FULL_INPUT: f32 = 0.90;

    /// The centre deadzone a player may choose, 0..0.30; anything else is the default 0.15.
    #[inline]
    pub fn deadzone(value: f32) -> f32 {
        if value.is_finite() && value >= 0.0 && value <= 0.30 {
            value
        } else {
            DEFAULT_DEADZONE
        }
    }

    /// The raw travel that already gives full input, 0.80..1; anything else is the default 0.90.
    #[inline]
    pub fn full_input(value: f32) -> f32 {
        if value.is_finite() && value >= 0.80 && value <= 1.0 {
            value
        } else {
            DEFAULT_FULL_INPUT
        }
    }

    /// TE6-testing-highlight's ApplyStickRange: each axis remapped on its own from the centre deadzone to the chosen
    /// full-travel point, its sign kept.
    #[inline]
    pub fn analog_axis(value: f32, deadzone_setting: f32, full_input_setting: f32) -> f32 {
        if !value.is_finite() {
            return 0.0;
        }
        let deadzone = deadzone(deadzone_setting);
        let full = full_input(full_input_setting);
        let magnitude = value.abs();
        if magnitude <= deadzone {
            return 0.0;
        }
        cpp_min(1.0, (magnitude - deadzone) / (full - deadzone)).copysign(value)
    }

    /// Analog movement is a mode of walking only: mode 1 on foot. Driving keeps the game's own mapping.
    #[inline]
    pub fn use_analog_movement(mode: i32, vehicle: bool) -> bool {
        mode == 1 && !vehicle
    }

    /// The caller supplies raw travel in analog mode and the legacy deadzoned axis in fixed mode. Scanner ownership
    /// can zero that value before it is tested.
    #[inline]
    pub fn at_full_travel(value: f32, analog: bool, full_input_setting: f32, negative: bool) -> bool {
        if !value.is_finite() {
            return false;
        }
        let value = if negative { -value } else { value };
        if analog {
            value >= full_input(full_input_setting)
        } else {
            value > 0.90
        }
    }

    /// ONE PRESS PER PUSH (main's AnalogStick.hpp StickPulse): a stick held at its stop becomes a single short button
    /// press, re-armed only once the stick comes back under half travel in the same direction. The game's ToggleCrouch
    /// reacts to a tap alone (inputContexts.xml gives it no hold timeout), so a level-held R3 did nothing past a quick
    /// flick. A stick still held when a blocking context (the scanner's zoom, a device screen) ends must come back
    /// first, or leaving that context would press by itself.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct StickPulse {
        armed: bool,
        until: u64,
    }
    impl Default for StickPulse {
        fn default() -> Self {
            StickPulse { armed: true, until: 0 }
        }
    }
    impl StickPulse {
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // a NaN travel re-arms, as in C++
        pub fn update(&mut self, at_stop: bool, travel: f32, now_ms: u64, pulse_ms: u32, allowed: bool) -> bool {
            if at_stop {
                if self.armed && allowed {
                    self.until = now_ms + u64::from(pulse_ms);
                }
                self.armed = false;
            } else if !(travel >= 0.5) {
                self.armed = true;
            }
            if !allowed {
                self.until = 0;
            }
            now_ms < self.until
        }
    }
}

pub mod keypad {
    use super::{cpp_clamp, cpp_min, stick};

    /// How long a stick push keeps the numeric keypad claimed after its last report.
    pub const INPUT_TIMEOUT_MS: u64 = 350;

    #[inline]
    pub fn input_fresh(stamp: u64, now: u64) -> bool {
        stamp != 0 && now >= stamp && now - stamp <= INPUT_TIMEOUT_MS
    }

    /// UI_MoveCursor* reads the raw left axes, not the paired locomotion axes.
    #[inline]
    pub fn cursor_axis(value: f32, deadzone: f32) -> f32 {
        0.5 * stick::analog_axis(value, deadzone, 1.0)
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Point {
        pub x: f32,
        pub y: f32,
    }

    /// The keypad cursor in panel pixels. Same layout as the C++ `cvr::input::KeypadCursor`.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Cursor {
        pub position: Point,
        pub previous_head: Point,
        pub initialized: bool,
        pub had_head: bool,
    }

    impl Cursor {
        /// Head movement stays relative to the native panel hit. The stick works in panel pixels, so a tiny or
        /// distant screen cannot amplify its speed.
        pub fn update(&mut self, head_hit: bool, head: Point, stick: Point, size: Point, dt: f32) -> bool {
            if !size.x.is_finite() || !size.y.is_finite() || size.x < 2.0 || size.y < 2.0 {
                *self = Cursor::default();
                return false;
            }
            let head_hit = head_hit && head.x.is_finite() && head.y.is_finite();
            if !self.initialized {
                if !head_hit {
                    return false;
                }
                self.position = head;
                self.initialized = true;
            } else if head_hit && self.had_head {
                self.position.x += head.x - self.previous_head.x;
                self.position.y += head.y - self.previous_head.y;
            }
            self.had_head = head_hit;
            if head_hit {
                self.previous_head = head;
            }
            let step = if dt.is_finite() { cpp_clamp(dt, 0.0, 0.05) } else { 0.0 };
            let speed = 1.5 * cpp_min(size.x, size.y);
            if stick.x.is_finite() {
                self.position.x += cpp_clamp(stick.x, -0.5, 0.5) * speed * step;
            }
            if stick.y.is_finite() {
                self.position.y -= cpp_clamp(stick.y, -0.5, 0.5) * speed * step;
            }
            self.position.x = cpp_clamp(self.position.x, 1.0, size.x - 1.0);
            self.position.y = cpp_clamp(self.position.y, 1.0, size.y - 1.0);
            true
        }
    }
}

pub mod trigger {
    /// Active VR FCG trigger profile + XR-rate break/reset counters shared lock-free across `cvr-xr`, `cvr-rig`, and `cvr-ffi`.
    use core::sync::atomic::{AtomicU64, Ordering};

    static ACTIVE_PROFILE_BITS: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
    static FINGER_BREAK_SERIAL: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
    static FINGER_RESET_COUNT: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

    pub fn set_active_profile(profile: TriggerProfile) {
        let bits = profile.pack();
        ACTIVE_PROFILE_BITS[0].store(bits, Ordering::Relaxed);
        ACTIVE_PROFILE_BITS[1].store(bits, Ordering::Relaxed);
    }

    pub fn set_active_profile_hand(hand: usize, profile: TriggerProfile) {
        if let Some(slot) = ACTIVE_PROFILE_BITS.get(hand) {
            slot.store(profile.pack(), Ordering::Relaxed);
        }
    }

    pub fn active_profile() -> TriggerProfile {
        TriggerProfile::unpack(ACTIVE_PROFILE_BITS[1].load(Ordering::Relaxed))
    }

    pub fn active_profile_hand(hand: usize) -> TriggerProfile {
        let bits = ACTIVE_PROFILE_BITS.get(hand).map_or(0, |s| s.load(Ordering::Relaxed));
        TriggerProfile::unpack(bits)
    }

    pub fn record_break_serial(hand: usize, serial: u64) {
        if let Some(a) = FINGER_BREAK_SERIAL.get(hand) {
            a.store(serial, Ordering::Release);
        }
    }

    pub fn break_serial(hand: usize) -> u64 {
        FINGER_BREAK_SERIAL.get(hand).map_or(0, |a| a.load(Ordering::Acquire))
    }

    pub fn record_reset(hand: usize) {
        if let Some(a) = FINGER_RESET_COUNT.get(hand) {
            a.fetch_add(1, Ordering::Release);
        }
    }

    pub fn reset_count(hand: usize) -> u64 {
        FINGER_RESET_COUNT.get(hand).map_or(0, |a| a.load(Ordering::Acquire))
    }

    /// Per-archetype VR FCG trigger profile: linear analog remap `[remap_lo, remap_hi] -> [0, 1]` followed by
    /// short-reset break/reset thresholds matching VR `VR` / `FireControlGroup` / `Revolver`.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct TriggerProfile {
        pub remap_lo: f32,
        pub remap_hi: f32,
        pub break_pos: f32,
        pub reset_pos: f32,
    }

    impl TriggerProfile {
        /// Semi-auto striker/SA pistol (Unity, Liberty, Nue, Tamayura, Grit, Silverhand): crisp 24% short reset.
        pub const SEMI_PISTOL: Self = Self { remap_lo: 0.08, remap_hi: 0.94, break_pos: 0.72, reset_pos: 0.48 };
        /// Semi-auto rifle / DMR / shotgun: crisp 2-stage reset.
        pub const SEMI_RIFLE: Self = Self { remap_lo: 0.08, remap_hi: 0.94, break_pos: 0.72, reset_pos: 0.45 };
        /// Full-auto rifle / SMG / LMG: stops immediately at 0.45 for effortless 2-round bursts.
        pub const FULL_AUTO: Self = Self { remap_lo: 0.08, remap_hi: 0.94, break_pos: 0.68, reset_pos: 0.45 };
        /// Burst weapons (Kenshin, Ticon, Masamune, Shingen, Omaha).
        pub const BURST: Self = Self { remap_lo: 0.08, remap_hi: 0.94, break_pos: 0.70, reset_pos: 0.46 };
        /// Charge / Tech weapons (Satara, Nekomata, Burya, Senkoh, Rasetsu).
        pub const CHARGE: Self = Self { remap_lo: 0.08, remap_hi: 0.94, break_pos: 0.65, reset_pos: 0.42 };
        /// Revolver Double-Action (hammer uncocked).
        pub const REVOLVER_DA: Self = Self { remap_lo: 0.10, remap_hi: 0.92, break_pos: 0.82, reset_pos: 0.35 };
        /// Revolver Single-Action (thumb-cocked): exact VR `singleActionTriggerPullLength = 0.20` hair trigger!
        pub const REVOLVER_SA: Self = Self { remap_lo: 0.10, remap_hi: 0.92, break_pos: 0.28, reset_pos: 0.15 };

        #[inline]
        pub fn remap(&self, raw: f32) -> f32 {
            let span = (self.remap_hi - self.remap_lo).max(0.01);
            ((raw - self.remap_lo) / span).clamp(0.0, 1.0)
        }

        pub fn pack(self) -> u64 {
            let q = |v: f32| (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u64;
            q(self.remap_lo) | (q(self.remap_hi) << 16) | (q(self.break_pos) << 32) | (q(self.reset_pos) << 48)
        }

        pub fn unpack(bits: u64) -> Self {
            if bits == 0 {
                return Self::SEMI_PISTOL;
            }
            let u = |shift: u32| ((bits >> shift) & 0xFFFF) as f32 / 65535.0;
            Self { remap_lo: u(0), remap_hi: u(16), break_pos: u(32), reset_pos: u(48) }
        }
    }

    impl Default for TriggerProfile {
        fn default() -> Self {
            Self::SEMI_PISTOL
        }
    }

    /// Mechanical FCG edge events for VR tactile haptics (break wall & disconnector reset click).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum TriggerEvent {
        #[default]
        None,
        Break,
        Reset,
    }

    /// Hysteresis shared by semi-auto, full-auto and charge weapons. A held value stays held; it is never turned
    /// into a repeating pulse train. Same layout as the C++ `cvr::input::WeaponTrigger`.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct WeaponTrigger {
        pub active: bool,
        pub down: bool,
        pub ready: bool,
    }

    impl WeaponTrigger {
        pub const BREAK: f32 = 0.72;
        pub const RESET: f32 = 0.48;

        pub fn update(&mut self, enabled: bool, value: f32) -> bool {
            self.update_with(enabled, value, TriggerProfile::SEMI_PISTOL).0
        }

        pub fn update_with(&mut self, enabled: bool, value: f32, profile: TriggerProfile) -> (bool, TriggerEvent) {
            if !enabled || !value.is_finite() {
                *self = WeaponTrigger::default();
                return (false, TriggerEvent::None);
            }
            let pos = profile.remap(value);
            if !self.active {
                self.active = true;
                self.down = false;
                // VR `triggerInputLockedFromFirstGrab`: if trigger is already past reset on grab, wait for release.
                self.ready = pos <= profile.reset_pos;
            }
            let mut ev = TriggerEvent::None;
            if pos <= profile.reset_pos {
                if self.down {
                    ev = TriggerEvent::Reset;
                }
                self.down = false;
                self.ready = true;
            } else if self.ready && pos >= profile.break_pos {
                self.down = true;
                self.ready = false;
                ev = TriggerEvent::Break;
            }
            (self.down, ev)
        }
    }

    /// The trigger's hysteresis sampled at the XR sync (90-120 Hz): `serial` increments on every physical break,
    /// `last_break_serial` persists across release so fast sub-frame double-taps are never dropped!
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct FingerPull {
        pub trigger: WeaponTrigger,
        pub serial: u64,
        pub last_break_serial: u64,
    }
    impl FingerPull {
        pub fn sample(&mut self, enabled: bool, value: f32) -> u64 {
            self.sample_with(enabled, value, TriggerProfile::SEMI_PISTOL).0
        }
        pub fn sample_with(&mut self, enabled: bool, value: f32, profile: TriggerProfile) -> (u64, TriggerEvent) {
            let held = self.trigger.down;
            let (down, ev) = self.trigger.update_with(enabled, value, profile);
            if !down {
                return (0, ev);
            }
            if !held {
                self.serial = self.serial.wrapping_add(1).max(1);
                self.last_break_serial = self.serial;
            }
            (self.serial, ev)
        }
    }

    /// One press per physical pull as the game polls it (main's FingerButton): a pull already held when the route opens
    /// (or its owner -- the weapon, the hand -- changes) never presses; a reset and re-press between two polls shows
    /// the release first.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct FingerButton {
        pub owner: u64,
        pub previous: u64,
        pub blocked: u64,
        pub active: bool,
        pub down: bool,
    }
    impl FingerButton {
        pub fn poll(&mut self, enabled: bool, source: u64, pull: u64) -> bool {
            if !enabled || !self.active || self.owner != source {
                self.active = enabled;
                self.owner = source;
                self.blocked = pull;
                self.previous = pull;
                self.down = false;
            } else {
                let missed_reset = self.down && pull != self.previous;
                self.down = pull != 0 && pull != self.blocked && !missed_reset;
                self.previous = pull;
            }
            self.down
        }
    }

    /// 1-deep rising-edge pull buffer for crisp VR semi-auto double-taps:
    /// - A brand-new physical trigger break (`break_serial > seen`) while `allowed` is true latches `pending` for 90 ms,
    ///   SURVIVING fast trigger release so rapid 30-60 ms double-taps are NEVER dropped while the slide is cycling.
    /// - Menu, pause, reload, weapon-change, or `SetVRTriggerMode(1)` (`!allowed`) immediately cancels any pending pull
    ///   and blocks any held pull until a brand-new break occurs.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct FingerAction {
        pub seen: u64,
        pub pending: u64,
        pub began: u64,
        pub accepted: bool,
        pub owner: u64,
    }
    impl FingerAction {
        pub const BUFFER_TTL_MS: u64 = 90;

        /// Legacy helper kept for existing unit tests (zeroes when `pull == 0`).
        pub fn sample(&mut self, pull: u64, allowed: bool, now: u64) -> u64 {
            if pull != self.seen {
                self.seen = pull;
                self.began = now;
                self.accepted = allowed && pull != 0;
                self.pending = if self.accepted { pull } else { 0 };
            }
            if !allowed {
                self.accepted = false;
                self.pending = 0;
            }
            if self.accepted && self.pending != 0 && now.wrapping_sub(self.began) <= 100 {
                self.pending
            } else {
                0
            }
        }

        /// VR 1-deep rising-edge buffer: `break_token` is a monotonic non-zero token updated on every XR break
        /// (it does NOT reset to 0 when the finger releases). Fast taps survive release for `BUFFER_TTL_MS` (90 ms).
        pub fn sample_buffered(&mut self, break_token: u64, owner: u64, allowed: bool, now: u64) -> u64 {
            if !allowed || self.owner != owner {
                self.owner = owner;
                self.seen = break_token;
                self.pending = 0;
                self.accepted = false;
                return 0;
            }
            if break_token != 0 && break_token != self.seen {
                self.seen = break_token;
                self.pending = break_token;
                self.began = now;
                self.accepted = true;
            }
            if self.accepted && self.pending != 0 && now.wrapping_sub(self.began) <= Self::BUFFER_TTL_MS {
                self.pending
            } else {
                self.pending = 0;
                self.accepted = false;
                0
            }
        }
    }
}

pub mod scanner {
    /// The scanner request held only while the game confirms it (include/Hooks/ScannerGesture.hpp): an input request
    /// is not proof the game opened the scanner -- a rejected or stale one is released, a game-driven exit respected.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ScannerRequest {
        started: u64,
        pending: bool,
        accepted: bool,
    }
    impl ScannerRequest {
        pub fn update(&mut self, requested: &mut bool, vision: i32, now: u64) {
            if !*requested {
                *self = ScannerRequest::default();
                return;
            }
            if !self.pending {
                self.pending = true;
                self.started = now;
                self.accepted = false;
            }
            if vision == 1 {
                self.accepted = true;
            }
            if (self.accepted && vision == 0) || (vision != 1 && now >= self.started && now - self.started >= 750) {
                *requested = false;
                *self = ScannerRequest::default();
            }
        }
    }

    /// World slow motion belongs to the world, not to tracked hands (main's ScannerHandPhysics): the scanner and the
    /// global time scale are independent reasons, and leaving one must not resume the hands' physics while the other
    /// still holds it. Each transition advances a generation, which invalidates the work begun before it.
    #[derive(Debug, Default)]
    pub struct ScannerHandPhysics {
        /// Low bits: scanner, time scale; the rest: the transition generation.
        state: core::sync::atomic::AtomicU64,
    }
    impl ScannerHandPhysics {
        pub const fn new() -> Self {
            ScannerHandPhysics { state: core::sync::atomic::AtomicU64::new(0) }
        }
        fn reason(&self, mask: u64, active: bool) {
            use core::sync::atomic::Ordering::{AcqRel, Acquire};
            let mut before = self.state.load(Acquire);
            loop {
                let flags = if active { (before & 3) | mask } else { (before & 3) & !mask };
                if flags == before & 3 {
                    return;
                }
                let after = ((before & !3u64).wrapping_add(4)) | flags;
                match self.state.compare_exchange_weak(before, after, AcqRel, Acquire) {
                    Ok(_) => return,
                    Err(now) => before = now,
                }
            }
        }
        pub fn publish(&self, vision: i32) {
            if vision >= 0 {
                self.reason(1, vision == 1);
            }
        }
        pub fn time_scale(&self, scale: f32) {
            if scale.is_finite() && scale >= 0.0 {
                self.reason(2, scale < 0.999);
            }
        }
        pub fn epoch(&self) -> u64 {
            let value = self.state.load(core::sync::atomic::Ordering::Acquire);
            ((value >> 2) << 1) | u64::from(value & 3 != 0)
        }
        pub fn scanner_active(&self) -> bool {
            self.state.load(core::sync::atomic::Ordering::Acquire) & 1 != 0
        }
        pub fn active(&self) -> bool {
            self.epoch() & 1 != 0
        }
        pub fn accepts(&self, completed: u64) -> bool {
            completed & 1 == 0 && self.epoch() == completed
        }
    }
    /// The one the XInput merge publishes the scanner into (main's cvr::input::scannerHandPhysics).
    pub static SCANNER_HAND_PHYSICS: ScannerHandPhysics = ScannerHandPhysics::new();

    /// The left ear's zone around the controller's grip centre (below and outside the ear), the margin added while
    /// armed.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct ScannerEarZone {
        pub x: f32,
        pub y: f32,
        pub z: f32,
        pub radius: f32,
        pub margin: f32,
    }
    impl ScannerEarZone {
        pub fn contains(&self, px: f32, py: f32, pz: f32, armed: bool) -> bool {
            if !px.is_finite() || !py.is_finite() || !pz.is_finite() || px > -0.04 {
                return false;
            }
            let r0 = if self.radius > 0.02 && self.radius <= 0.60 { self.radius } else { 0.22 };
            let extra = if self.margin >= 0.0 && self.margin <= 0.30 { self.margin } else { 0.04 };
            let r = r0 + if armed { extra } else { 0.0 };
            let (dx, dy, dz) = (px - self.x, py - self.y, pz - self.z);
            dx * dx + dy * dy + dz * dz <= r * r
        }
    }
    impl Default for ScannerEarZone {
        fn default() -> Self {
            ScannerEarZone { x: -0.18, y: -0.08, z: 0.08, radius: 0.22, margin: 0.04 }
        }
    }

    /// The grip as the scanner's click (xr_scanner_button=0): pressed past PRESS and let go only under RELEASE, so a grip
    /// held a little lightly is not a new squeeze at each dip.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct GripClick(bool);
    impl GripClick {
        pub const PRESS: f32 = 0.70;
        pub const RELEASE: f32 = 0.35;
        pub fn update(&mut self, grip: f32) -> bool {
            self.0 = grip >= if self.0 { Self::RELEASE } else { Self::PRESS };
            self.0
        }
    }

    /// The scanner's click (main's ScannerClick): the physical LEFT stick sampled before its D-pad and deferred-sprint
    /// conversion. Only a new press inside the settled LEFT ear zone belongs to the scanner; ownership lasts through
    /// the release, even after leaving the zone or opening a menu, so it cannot become a late sprint.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct ScannerClick {
        held: bool,
        primed: bool,
        claimed: bool,
        armed: bool,
        in_ms: f64,
        out_ms: f64,
        presses: u64,
    }
    impl ScannerClick {
        /// True while the click is the scanner's (and on its release).
        #[allow(clippy::too_many_arguments)]
        pub fn update(&mut self, enabled: bool, down: bool, valid: bool, x: f32, y: f32, z: f32, dt_ms: f64, zone: &ScannerEarZone,
            enter_ms: i32, exit_ms: i32) -> bool {
            let was = self.held;
            self.held = down;
            let releasing = self.claimed && !down;
            if !down {
                self.claimed = false;
            }
            if !enabled || dt_ms > 250.0 {
                // A tracking or input pause cannot turn an unobserved press into a fresh one.
                self.armed = false;
                self.primed = false;
                self.in_ms = 0.0;
                self.out_ms = 0.0;
            } else {
                let dt = if !dt_ms.is_finite() || dt_ms < 0.0 { 0.0 } else { dt_ms.min(100.0) };
                let inside = valid && zone.contains(x, y, z, self.armed);
                if inside {
                    self.in_ms += dt;
                    self.out_ms = 0.0;
                } else {
                    self.out_ms += dt;
                    self.in_ms = 0.0;
                }
                if !self.armed && self.in_ms >= f64::from(if enter_ms > 0 { enter_ms } else { 80 }) {
                    self.armed = true;
                }
                if self.armed && self.out_ms >= f64::from(if exit_ms > 0 { exit_ms } else { 250 }) {
                    self.armed = false;
                }
                if !down {
                    self.primed = true;
                }
                if down && !was && self.primed && self.armed && inside {
                    self.claimed = true;
                    self.presses += 1;
                }
            }
            self.claimed || releasing
        }
        pub fn presses(&self) -> u64 {
            self.presses
        }
        pub fn held(&self) -> bool {
            self.held && self.claimed && self.armed
        }
        /// The hand rests in the ear's zone: a fresh press now is the scanner's.
        pub fn at_ear(&self) -> bool {
            self.armed && self.out_ms == 0.0
        }
    }
    /// The left grip's next squeeze is the scanner's (xr_scanner_button=0, the left hand at its ear). The zone reaches into
    /// the one behind the left shoulder where the healing item is taken by the same grip, which begins where this one ends.
    pub static LEFT_GRIP_AT_EAR: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

    /// The raw click's other owner (main's DeferredLeftStickClick): the left stick's click doubles as the D-pad's
    /// modifier, so its L3 is emitted for one frame on the release -- never for a hold another owner (the scanner, a
    /// grenade, the cyberware chord, the overlay's chord, a D-pad direction) used.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct DeferredLeftStickClick {
        held: bool,
        used: bool,
    }
    impl DeferredLeftStickClick {
        pub fn update(&mut self, down: bool, other_owner: bool) -> bool {
            if other_owner {
                self.used = true;
            }
            if down {
                self.held = true;
                return false;
            }
            let emit = self.held && !self.used;
            *self = Self::default();
            emit
        }
    }
}

/// Two guns in hand (main's Hooks/DualWieldRapidFire.hpp and DualWieldWeaponIdentity.hpp).
pub mod dual_wield {
    use core::sync::atomic::{AtomicUsize, Ordering};

    /// Two deliberate trigger breaks per hand within 600 ms request the game's Heywood Hurricane. Holding an automatic
    /// gun, one fast hand, and a pair of simultaneous first shots cannot activate it. The inputs already went through
    /// the trigger's hysteresis.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct DualWieldRapidFire {
        down: [bool; 2],
        first: [u64; 2],
        last: [u64; 2],
        request_until: u64,
        count: [u32; 2],
    }
    impl DualWieldRapidFire {
        pub const WINDOW_MS: u64 = 600;
        pub const REQUEST_MS: u64 = 200;
        pub fn update(&mut self, active: bool, left: bool, right: bool, now: u64) -> bool {
            if !active {
                *self = DualWieldRapidFire::default();
                // No request or partial cadence survives a gameplay-context change.
                self.down = [left, right];
                return false;
            }
            let held = [left, right];
            for side in 0..2 {
                if self.count[side] != 0 && (now < self.first[side] || now - self.first[side] > Self::WINDOW_MS) {
                    if self.count[side] == 2 && now >= self.last[side] && now - self.last[side] <= Self::WINDOW_MS {
                        self.count[side] = 1;
                        self.first[side] = self.last[side];
                    } else {
                        self.count[side] = 0;
                    }
                }
                if held[side] && !self.down[side] {
                    if self.count[side] == 0 {
                        self.first[side] = now;
                    } else if self.count[side] >= 2 {
                        // Only the two most recent breaks from this hand.
                        self.first[side] = self.last[side];
                    }
                    self.last[side] = now;
                    if self.count[side] < 2 {
                        self.count[side] += 1;
                    }
                }
                self.down[side] = held[side];
            }
            if self.count[0] >= 2 && self.count[1] >= 2 {
                self.request_until = now + Self::REQUEST_MS;
                self.count = [0, 0];
            }
            now < self.request_until
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum WeaponSide {
        Unknown = -1,
        Left = 0,
        Right = 1,
    }
    pub static DUAL_WEAPON_LEFT: AtomicUsize = AtomicUsize::new(0);
    pub static DUAL_WEAPON_RIGHT: AtomicUsize = AtomicUsize::new(0);
    pub fn shot_weapon_side_of(shot: usize, left: usize, right: usize) -> WeaponSide {
        if shot == 0 || left == 0 || right == 0 || left == right {
            WeaponSide::Unknown
        } else if shot == left {
            WeaponSide::Left
        } else if shot == right {
            WeaponSide::Right
        } else {
            WeaponSide::Unknown
        }
    }
    /// The published attachment instances are compared only, never dereferenced or held alive: the shot's AttackData
    /// owns its weapon's identity, even once its triggers are released (the Hurricane) or both records name one model.
    pub fn publish_dual_weapons(left: usize, right: usize) {
        DUAL_WEAPON_LEFT.store(left, Ordering::Release);
        DUAL_WEAPON_RIGHT.store(right, Ordering::Release);
    }
    pub fn shot_weapon_side(shot: usize) -> WeaponSide {
        shot_weapon_side_of(shot, DUAL_WEAPON_LEFT.load(Ordering::Acquire), DUAL_WEAPON_RIGHT.load(Ordering::Acquire))
    }
}

/// The pad's B/Exit binding is routed separately (main's Hooks/GameplaySecondary.hpp): a gameplay hold is published
/// only if the controller using logical B has been up since a change of owner.
pub mod secondary {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct GameplaySecondary {
        armed_side: i32,
    }
    impl Default for GameplaySecondary {
        fn default() -> Self {
            GameplaySecondary { armed_side: -1 }
        }
    }
    impl GameplaySecondary {
        pub fn reset(&mut self) {
            self.armed_side = -1;
        }
        pub fn update(&mut self, eligible: bool, down: bool, physical_side: i32) -> bool {
            if !eligible || !down {
                self.armed_side = if eligible { physical_side } else { -1 };
                return false;
            }
            if self.armed_side == physical_side {
                return true;
            }
            self.reset();
            false
        }
    }
}

/// A pin-type belt prop's activation on a stick click (main's Input/GrenadeStick.hpp): the script side selects the
/// physical controller while one is held; that controller's fresh click is the grenade's, not the game's.
pub mod grenade_stick {
    use core::sync::atomic::{AtomicI32, AtomicU32};
    pub static GRENADE_STICK_HAND: AtomicI32 = AtomicI32::new(-1);
    pub static GRENADE_STICK_CLICKS: AtomicU32 = AtomicU32::new(0);
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct GrenadeStick {
        down: [bool; 2],
        claimed: i32,
    }
    impl Default for GrenadeStick {
        fn default() -> Self {
            GrenadeStick { down: [false; 2], claimed: -1 }
        }
    }
    impl GrenadeStick {
        /// The hand whose click is claimed (-1 none).
        pub fn update(&mut self, owner: i32, eligible: bool, left: bool, right: bool) -> i32 {
            let pressed = [left, right];
            if self.claimed >= 0 && !pressed[self.claimed as usize] {
                self.claimed = -1;
            }
            if eligible && (0..2).contains(&owner) && pressed[owner as usize] && !self.down[owner as usize] && !pressed[1 - owner as usize] {
                self.claimed = owner;
                GRENADE_STICK_CLICKS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            }
            self.down = [left, right];
            self.claimed
        }
    }
}

pub mod handedness {
    use alloc::format;
    use alloc::string::{String, ToString};
    /// What each xr_left_handed_bindings choice trades (include/Hooks/Handedness.hpp): the triggers and grips always,
    /// the face buttons from 1, the sticks at 2.
    pub const fn trades_buttons(bindings: i32) -> bool {
        bindings >= 1
    }
    pub const fn trades_sticks(bindings: i32) -> bool {
        bindings >= 2
    }
    /// The controller icon atlas part of the other hand's button (Handedness.hpp MirroredPart): the triggers always,
    /// the face buttons from 1, the sticks (axes and clicks) at 2; the shoulders stay, and a part the atlas has no
    /// mirror of ("y_wide") is unchanged.
    pub fn mirrored_part(part: &str, bindings: i32) -> String {
        let swap = |from: &str, to: &str| format!("{to}{}", &part[from.len()..]);
        let trigger = part.contains("trigger");
        if part.starts_with("left_") && !part.starts_with("left_shoulder") {
            return if trigger || trades_sticks(bindings) { swap("left_", "right_") } else { part.to_string() };
        }
        if part.starts_with("right_") && !part.starts_with("right_shoulder") {
            return if trigger || trades_sticks(bindings) { swap("right_", "left_") } else { part.to_string() };
        }
        if part.starts_with("ls_") {
            return if trades_sticks(bindings) { swap("ls_", "rs_") } else { part.to_string() };
        }
        if part.starts_with("rs_") {
            return if trades_sticks(bindings) { swap("rs_", "ls_") } else { part.to_string() };
        }
        if !trades_buttons(bindings) {
            return part.to_string();
        }
        let (base, rest) = match part.find('_') {
            Some(cut) => (&part[..cut], &part[cut..]),
            None => (part, ""),
        };
        if !rest.is_empty() && rest != "_hold" && rest != "_disabled" {
            return part.to_string();
        }
        let traded = match base {
            "a" => Some("x"),
            "x" => Some("a"),
            "b" => Some("y"),
            "y" => Some("b"),
            _ => None,
        };
        traded.map_or_else(|| part.to_string(), |t| format!("{t}{rest}"))
    }
    /// The pad buttons with A/X and B/Y traded (`faces`) and the stick clicks traded (`sticks`).
    pub const fn mirrored_buttons(buttons: u16, faces: bool, sticks: bool) -> u16 {
        const A: u16 = 0x1000;
        const B: u16 = 0x2000;
        const X: u16 = 0x4000;
        const Y: u16 = 0x8000;
        const LS: u16 = 0x0040;
        const RS: u16 = 0x0080;
        let mut out = buttons;
        if faces {
            out = (out & !(A | B | X | Y))
                | (if buttons & A != 0 { X } else { 0 })
                | (if buttons & X != 0 { A } else { 0 })
                | (if buttons & B != 0 { Y } else { 0 })
                | (if buttons & Y != 0 { B } else { 0 });
        }
        if sticks {
            out = (out & !(LS | RS)) | (if buttons & LS != 0 { RS } else { 0 }) | (if buttons & RS != 0 { LS } else { 0 });
        }
        out
    }
}

pub mod wheel_hold {
    /// THE PORT'S WEAPON WHEEL TAKES THE HOLD OF Y (include/Hooks/WeaponWheelHold.hpp): a press is withheld until
    /// decided -- let go before HOLD_MS and the game gets a tap of TAP_MS; held HOLD_MS it is the wheel's to its end.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct WheelHoldResult {
        pub game_y: bool,
        pub pending: bool,
        pub held: bool,
    }
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct WheelHold {
        since: u64,
        tap_until: u64,
        down: bool,
        held: bool,
        owned: bool,
    }
    impl WheelHold {
        pub const HOLD_MS: u64 = 300;
        pub const TAP_MS: u64 = 90;
        pub fn step(&mut self, y: bool, armed: bool, now: u64) -> WheelHoldResult {
            if !y {
                if self.down && self.owned && !self.held && armed {
                    self.tap_until = now + Self::TAP_MS;
                }
                self.down = false;
                self.held = false;
            } else if !self.down {
                self.down = true;
                self.since = now;
                self.owned = armed;
            } else if self.owned && !self.held && armed && now.wrapping_sub(self.since) >= Self::HOLD_MS {
                self.held = true;
            }
            if self.down && !self.held && !armed {
                self.owned = false;
            }
            WheelHoldResult {
                held: self.held,
                pending: self.down && self.owned && !self.held,
                game_y: now < self.tap_until || (self.down && !self.owned),
            }
        }
    }
}

pub mod psvr2 {
    /// Triangle held: the left stick is the D-pad, the look zeroed for the whole shift (include/Hooks/Psvr2Input.hpp).
    pub fn triangle_dpad(enabled: bool, x: &mut f32, y: &mut f32, buttons: &mut u16) -> bool {
        if !enabled {
            return false;
        }
        let mut dpad = 0u16;
        if *y > 0.5 {
            dpad |= 0x0001;
        }
        if *y < -0.5 {
            dpad |= 0x0002;
        }
        if *x < -0.5 {
            dpad |= 0x0004;
        }
        if *x > 0.5 {
            dpad |= 0x0008;
        }
        *buttons |= dpad;
        *x = 0.0;
        *y = 0.0;
        dpad != 0
    }
    /// The Sense controller's Create button at the game's poll: a tap is Start (0x10), a hold of 500 ms Back (0x20).
    /// Losing focus or the provider cancels the gesture rather than turning it into a tap.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct SenseSystemButton {
        held: bool,
        fired: bool,
        began: u64,
    }
    impl SenseSystemButton {
        pub fn update(&mut self, pressed: bool, now: u64, available: bool) -> u16 {
            if !available {
                self.held = false;
                self.fired = false;
                return 0;
            }
            let mut event = 0u16;
            if pressed {
                if !self.held {
                    self.began = now;
                    self.fired = false;
                } else if !self.fired && now.wrapping_sub(self.began) >= 500 {
                    event = 0x0020;
                    self.fired = true;
                }
            } else if self.held && !self.fired {
                event = if now.wrapping_sub(self.began) >= 500 { 0x0020 } else { 0x0010 };
            }
            self.held = pressed;
            event
        }
    }
}

pub mod prompts {
    //! What the HUD's prompts show for the pad buttons a VR controller reaches another way (cvr-rig's input_prompts).
    use alloc::format;
    use alloc::string::{String, ToString};

    /// A part of the game's pad atlas (icons_durango) that pictures a stick: pushed (left_axis_up ...), turned
    /// (..._updown, ..._all) or clicked (left_thumb, right_thumb).
    pub fn is_stick_part(part: &str) -> bool {
        let base = part.strip_suffix("_hold").unwrap_or(part);
        base.starts_with("right_axis_") || base.starts_with("left_axis_") || matches!(base, "right_thumb" | "left_thumb")
    }
    /// The pad atlas's stick glyph -> the VR controller's joystick of the port's atlas (vrport\ui\vr_hud_hints.inkatlas,
    /// the controls guide's glyphs; tools/controls_icons/make_hud_hints.py), which the HUD's hints show in its place.
    pub fn stick_glyph(part: &str) -> Option<&'static str> {
        let base = part.strip_suffix("_hold").unwrap_or(part);
        let (stick, rest) = if let Some(r) = base.strip_prefix("right_") { ('r', r) } else { ('l', base.strip_prefix("left_")?) };
        Some(match (stick, rest) {
            ('r', "axis_up") => "rs_up",
            ('r', "axis_down") => "rs_down",
            ('r', "axis_left") => "rs_left",
            ('r', "axis_right") => "rs_right",
            ('r', "axis_updown") => "rs_vertical",
            ('r', "axis_leftright") => "rs_horizontal",
            ('r', "axis_all") => "rs",
            ('r', "thumb") => "rs_press",
            ('l', "axis_up") => "ls_up",
            ('l', "axis_down") => "ls_down",
            ('l', "axis_left") => "ls_left",
            ('l', "axis_right") => "ls_right",
            ('l', "axis_updown") => "ls_vertical",
            ('l', "axis_leftright") => "ls_horizontal",
            ('l', "axis_all") => "ls",
            ('l', "thumb") => "ls_press",
            _ => return None,
        })
    }

    /// A glyph shown for the D-pad: the modifier held (cvr_input::modifier) and a stick's direction.
    pub const CHORD_DPAD: u8 = 1;
    /// A glyph shown for RB, the combat gadget: the right grip held and the right stick pressed in (cvr_input::gadget_hold).
    pub const CHORD_GADGET: u8 = 2;
    /// LB / RB in a menu or a braindance: the grips stand in for the shoulders, the icon itself replaced by the port's.
    pub const GRIP_LEFT: u8 = 3;
    pub const GRIP_RIGHT: u8 = 4;
    /// The scanner's zoom: the left trigger held and the right stick pushed.
    pub const CHORD_ZOOM: u8 = 5;
    /// A button that does nothing in VR: its icon is hidden.
    pub const UNREACHABLE: u8 = 6;

    /// Where the player is, as far as the pad's buttons mean something else there.
    #[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
    pub struct Place {
        /// A menu, a braindance or the map: the grips are the shoulders.
        pub menu: bool,
        /// Seated in a vehicle.
        pub mounted: bool,
        /// The sprint is the stick's click (else the left stick pushed to its stop).
        pub click_sprint: bool,
        /// The sprint is the right stick pushed to its stop.
        pub right_sprint: bool,
    }

    /// The glyph of the physical control that gives the pad button `part` names for `action` (the display's input action,
    /// "" when it is not known), and the chord it is half of (0: the control alone). None: the button as it is.
    ///
    ///   the D-pad   a stick's push (the right stick's; the left one's when the thumbrest chord is mirrored for a
    ///               left-hander, `mirrored`); the scanner's zoom is LT + the right stick;
    ///   RB          the right stick's click with the right grip (the combat gadget's chord); alone in the scanner (its
    ///               tabs); the D-pad's left in a car (the radio); the right trigger with a gun out at the wheel (the shot);
    ///   LB / RB     in a menu the grips (the icon replaced);
    ///   R3          in the scanner the right trigger (the tag), on foot; in a vehicle the click, and the tabs are Y;
    ///   B, R3       the dash is the right stick pushed up, the crouch pushed down;
    ///   L3          the sprint is the left stick pushed up (unless it is set to the click, or to the right stick's push);
    ///               in a car the autopilot is the right stick's click.
    ///
    /// The chords are physical controls, never traded again for a left-hander; the controls alone are the merge's roles and
    /// traded with them. The hold variants keep the same glyph (the game draws the hold's own ring).
    pub fn chord_part(part: &str, action: &str, mirrored: bool, at: Place) -> Option<(String, u8)> {
        let base = part.strip_suffix("_hold").unwrap_or(part);
        let dir = match base {
            "dpad_up" => "up",
            "dpad_down" => "down",
            "dpad_left" => "left",
            "dpad_right" => "right",
            "dpad_up_down" => "updown",
            "dpad_left_right" => "leftright",
            _ => "",
        };
        let stick = if mirrored { "left" } else { "right" };
        if !dir.is_empty() {
            if matches!(action, "ZoomIn" | "ZoomOut") && !at.mounted {
                return Some((format!("right_axis_{dir}"), CHORD_ZOOM));
            }
            // a car's D-pad left is the radio: the paint, the lights and the siren on it are out of reach
            if dir == "left" && at.mounted && matches!(action, "VehicleVisualCustomization" | "CycleLights" | "VehicleSiren") {
                return Some((part.to_string(), UNREACHABLE));
            }
            return Some((format!("{stick}_axis_{dir}"), CHORD_DPAD));
        }
        // the phone's tabs (its contacts and messages) out of a menu: the D-pad's left and right switch them too
        if !at.menu && matches!((base, action), ("left_shoulder", "popup_prior") | ("right_shoulder", "popup_next")) {
            let dir = if action == "popup_prior" { "left" } else { "right" };
            return Some((format!("{stick}_axis_{dir}"), CHORD_DPAD));
        }
        match base {
            "right_shoulder" => match action {
                "VehicleInsideWheel" => Some((format!("{stick}_axis_left"), CHORD_DPAD)),
                "ShootPrimary" | "ShootTertiary" | "RangedAttack" | "MeleeAttack" | "UI_FakeRangedAttack" => Some(("right_trigger".into(), 0)),
                "DescriptionChange" | "OpenQuickHackPanel" => Some(((if at.mounted { "y" } else { "right_thumb" }).into(), 0)),
                "UseCombatGadget" => Some(("right_thumb".into(), CHORD_GADGET)),
                _ if at.menu => Some((part.to_string(), GRIP_RIGHT)),
                _ if at.mounted => None,
                _ => Some(("right_thumb".into(), CHORD_GADGET)),
            },
            "left_shoulder" if at.menu => Some((part.to_string(), GRIP_LEFT)),
            "right_thumb" if action == "TagButton" && !at.mounted => Some(("right_trigger".into(), 0)),
            "b" if matches!(action, "Dodge" | "Dodge_Tutorial" | "UI_FakeDodge") && !at.mounted => Some(("right_axis_up".into(), 0)),
            "b" | "right_thumb" if matches!(action, "ToggleCrouch" | "Crouch") && !at.mounted => Some(("right_axis_down".into(), 0)),
            "left_thumb" if matches!(action, "HoldAutodrive" | "ToggleAutodrive" | "VehicleAutodrive") => Some(("right_thumb".into(), 0)),
            "left_thumb" if action == "ToggleSprint" && at.right_sprint => Some(("right_axis_up".into(), 0)),
            "left_thumb" if action == "ToggleSprint" && !at.click_sprint => Some(("left_axis_up".into(), 0)),
            _ => None,
        }
    }
}

pub mod gadget_hold {
    /// THE COMBAT GADGET'S CHORD (the pad's RB, which Touch controllers do not have): the grip held and the same
    /// hand's stick pressed in, held half a second -- RB from then until either lets go (the game aims the gadget while
    /// RB is held and throws it on the release). A click pressed with the grip held is the chord's from its start; let
    /// go before the half second it is the click it was (the slide's release in a physical reload): R3 for the game
    /// then, for TAP_MS. A click pressed without the grip stays the game's until it is released.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct GadgetResult {
        /// The stick's click is the chord's: withheld from the game.
        pub claimed: bool,
        /// RB held for the game.
        pub rb: bool,
        /// The click given back after all (a short press): R3 for the game.
        pub tap: bool,
    }
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct GadgetHold {
        pressed: u64,
        since: u64,
        down: bool,
        claimed: bool,
        firing: bool,
        fired: bool,
        tap_until: u64,
    }
    impl GadgetHold {
        pub const HOLD_MS: u64 = 500;
        /// How long a click given back is R3 (an XInput poll sees it).
        pub const TAP_MS: u64 = 90;
        pub const fn new() -> GadgetHold {
            GadgetHold { pressed: 0, since: 0, down: false, claimed: false, firing: false, fired: false, tap_until: 0 }
        }
        pub fn step(&mut self, click: bool, grip: f32, allowed: bool, now: u64) -> GadgetResult {
            let gripped = grip.is_finite() && if self.claimed { grip > 0.4 } else { grip >= 0.7 };
            if !click {
                let short = now.wrapping_sub(self.pressed) < Self::HOLD_MS;
                let tapped = self.claimed && !self.fired && allowed && short;
                let tap_until = if tapped { now.saturating_add(Self::TAP_MS) } else { self.tap_until };
                *self = GadgetHold { tap_until, ..GadgetHold::new() };
                return GadgetResult { tap: now < tap_until, ..GadgetResult::default() };
            }
            let tap = now < self.tap_until;
            if !self.down {
                self.down = true;
                self.pressed = now;
                if gripped && allowed {
                    self.claimed = true;
                    self.since = now.max(1);
                }
            }
            if !self.claimed {
                return GadgetResult { tap, ..GadgetResult::default() };
            }
            if !gripped || !allowed {
                // the grip let go (or a menu came up): RB ends; the click stays the chord's until it is released
                self.firing = false;
                self.since = 0;
                return GadgetResult { claimed: true, rb: false, tap };
            }
            if self.since != 0 && now.wrapping_sub(self.since) >= Self::HOLD_MS {
                self.firing = true;
                self.fired = true;
            }
            GadgetResult { claimed: true, rb: self.firing, tap }
        }
    }
}

pub mod cyberware_hold {
    /// The arm cyberware's chord, L3 with the grip held 500 ms (include/Hooks/CyberwareChord.hpp CyberwareHold).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ChordResult {
        pub claimed: bool,
        pub fire: bool,
    }
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct CyberwareHold {
        last: u64,
        since: u64,
        grip: bool,
        blocked: bool,
        claimed: bool,
        fired: bool,
    }
    impl CyberwareHold {
        pub const fn new() -> CyberwareHold {
            CyberwareHold { last: 0, since: 0, grip: false, blocked: false, claimed: false, fired: false }
        }
        pub fn step(&mut self, l3: bool, value: f32, r3: bool, allowed: bool, now: u64) -> ChordResult {
            self.grip = value.is_finite() && if self.grip { value > 0.4 } else { value >= 0.7 };
            let interrupted = self.last == 0 || now < self.last || now - self.last > 250;
            self.last = now;
            if !l3 && !self.grip {
                self.since = 0;
                self.blocked = false;
                self.claimed = false;
                self.fired = false;
                return ChordResult::default();
            }
            if !allowed || r3 || interrupted {
                self.since = 0;
                self.blocked = true;
                return ChordResult { claimed: self.claimed, fire: false };
            }
            if !l3 || !self.grip {
                self.since = 0;
                if self.claimed {
                    self.blocked = true;
                }
                return ChordResult { claimed: self.claimed, fire: false };
            }
            if self.blocked {
                return ChordResult { claimed: self.claimed, fire: false };
            }
            self.claimed = true;
            if self.since == 0 {
                self.since = now;
            }
            if !self.fired && now.wrapping_sub(self.since) >= 500 {
                self.fired = true;
                return ChordResult { claimed: true, fire: true };
            }
            ChordResult { claimed: true, fire: false }
        }
    }
}
/// X AND A TRADED (xr_swap_x_a). The game's X is Interact and Reload, on the hand of the movement stick; A is Jump, on the
/// hand that only turns. Only the buttons pressed by a thumb are traded: what the port presses itself stays what it is.
pub mod swap_xa {
    pub const A: u16 = 0x1000;
    pub const X: u16 = 0x4000;
    /// The script side has not said what the game shows for this long: A must not stay a Jump that cannot interact.
    pub const UNHEARD_MS: u64 = 500;

    /// A press made now is traded: always in mode 1; in mode 2 while the game shows something to take (`shown`, said
    /// `age_ms` ago), so that with nothing to take A jumps and X reloads.
    pub fn swaps(mode: i32, shown: bool, age_ms: u64) -> bool {
        mode == 1 || (mode == 2 && (shown || age_ms > UNHEARD_MS))
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct Press {
        held: bool,
        swapped: bool,
    }
    /// EACH PRESS KEEPS THE WAY IT STARTED until it is let go: a held interaction does not turn into a jump when its
    /// prompt goes, nor a jump into an interaction when one appears.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct SwapXa {
        a: Press,
        x: Press,
    }
    impl SwapXa {
        /// The buttons as the game gets them. Out of play (a menu, a vehicle, a braindance) nothing is traded, and a press
        /// made there stays as it is until it is let go.
        pub fn update(&mut self, buttons: u16, in_play: bool, swap_now: bool) -> u16 {
            let mut out = buttons & !(A | X);
            for (press, own, other) in [(&mut self.a, A, X), (&mut self.x, X, A)] {
                let down = buttons & own != 0;
                if !in_play || !down {
                    press.swapped = false;
                } else if !press.held {
                    press.swapped = swap_now;
                }
                press.held = down;
                if down {
                    out |= if press.swapped { other } else { own };
                }
            }
            out
        }
    }
}

/// THE LEFT STICK HELD IN AND THE RIGHT ONE CLICKED IS THE WORLD MAP: the click let go with the left stick still in, the two
/// together for less than MENU_S -- Start held for the game past its 0.4 s hold (a tap of Start is the hub). Held together
/// longer, they are the VR menu's (cvr-body vr_overlay's HoldChord, whose count of the time this reads, so never both).
/// The clicking hand is told what a release would do, as the left one is for the long press: one pulse when it has become
/// the VR menu, three when the hold has opened it.
pub mod both_sticks {
    /// Let go after this long together, the VR menu; held HOLD_S, the VR menu without letting go.
    pub const MENU_S: f64 = 1.0;
    pub const HOLD_S: f64 = 1.5;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct BothResult {
        /// Start held for the game: the map.
        pub map: bool,
        /// A threshold just passed: a pulse on the clicking stick's controller.
        pub pulse: bool,
        /// The clicked stick was half of the two and is not up yet: no R3 of its own.
        pub spent: bool,
    }
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct BothSticks {
        down: bool,
        spent: bool,
        since: u64,
        pulses: u64,
        map_until: u64,
    }
    impl BothSticks {
        pub const PRESS_MS: u64 = 600;
        pub const PULSE_GAP_MS: u64 = 150;
        /// Each frame: the stick held in, the one clicked, how long the two were last held together (seconds, once they are
        /// let go), and whether there is a VR menu to open.
        pub fn step(&mut self, held: bool, clicked: bool, together_s: f64, vr_menu: bool, now: u64) -> BothResult {
            let mut pulse = false;
            if held && clicked {
                if !self.down {
                    self.since = now;
                    self.pulses = 0;
                }
                self.down = true;
                self.spent = true;
                let due = if self.pulses == 0 { (MENU_S * 1000.0) as u64 } else { (HOLD_S * 1000.0) as u64 + (self.pulses - 1) * Self::PULSE_GAP_MS };
                if vr_menu && self.pulses < 4 && now.saturating_sub(self.since) >= due {
                    self.pulses += 1;
                    pulse = true;
                }
            } else if self.down {
                self.down = false;
                if held && together_s < MENU_S {
                    self.map_until = now + Self::PRESS_MS;
                }
            }
            self.spent &= clicked;
            BothResult { map: now < self.map_until, pulse, spent: self.spent }
        }
    }
}

/// THE LEFT STICK'S LONG PRESS IS THE PAUSE MENU: some controllers have no menu button of their own for the game (SteamVR
/// keeps the Index's). The click alone, let go after HOLD_MS and before MAX_MS, is Back for PRESS_MS -- in a menu Start,
/// which is what the menus go on with; longer, it is nothing. Decided on the release: a click still held is the start of
/// a chord.
/// The hand is told what a release would send: one pulse when it becomes the menu, three when it has become nothing.
pub mod menu_press {
    pub const BACK: u16 = 0x0020;
    pub const START: u16 = 0x0010;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct MenuPressResult {
        /// Held past HOLD_MS: its release is no L3.
        pub long: bool,
        /// The button pressed for the game now.
        pub button: u16,
        /// A threshold just passed: a pulse on the left controller.
        pub pulse: bool,
    }
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct MenuPress {
        held: bool,
        used: bool,
        since: u64,
        pulses: u64,
        button: u16,
        until: u64,
    }
    impl MenuPress {
        pub const HOLD_MS: u64 = 500;
        pub const MAX_MS: u64 = 1500;
        /// A press the game cannot miss, not a held button.
        pub const PRESS_MS: u64 = 120;
        pub const PULSE_GAP_MS: u64 = 150;
        /// Each frame: the click, whether something else has made use of it, whether the long press means anything here
        /// (not while the VR UI takes the input), and whether a menu is up.
        pub fn step(&mut self, down: bool, other_owner: bool, allowed: bool, in_menu: bool, now: u64) -> MenuPressResult {
            let mut r = MenuPressResult::default();
            if down && !self.held {
                self.used = false;
                self.since = now;
                self.pulses = 0;
            }
            self.used |= other_owner || !allowed;
            let held_ms = now.saturating_sub(self.since);
            if (down || self.held) && !self.used {
                r.long = held_ms >= Self::HOLD_MS;
                if down {
                    let due = if self.pulses == 0 { Self::HOLD_MS } else { Self::MAX_MS + (self.pulses - 1) * Self::PULSE_GAP_MS };
                    if self.pulses < 4 && held_ms >= due {
                        self.pulses += 1;
                        r.pulse = true;
                    }
                } else if r.long && held_ms < Self::MAX_MS {
                    self.button = if in_menu { START } else { BACK };
                    self.until = now + Self::PRESS_MS;
                }
            }
            self.held = down;
            if !allowed {
                self.until = 0;
            }
            if now < self.until {
                r.button = self.button;
            }
            r
        }
    }
}

/// THE ENGINE AS BEATS: the revolutions the game's own rev counter reads as a train of short beats in the hand on the wheel.
/// They rise with the throttle, drop at a gear change and sit at idle when the car stands, so the hand follows the engine and
/// not the loudness of the sound. The "frequency" is a beat rate, because the controllers render an OpenXR frequency badly:
/// few and faint at idle, denser and stronger on the throttle, the fastest well under the display's rate.
pub mod engine_beats {
    const AMP_IDLE: f32 = 0.06;
    const AMP_FULL: f32 = 0.55;
    const RATE_IDLE: f32 = 8.0;
    const RATE_FULL: f32 = 38.0;
    /// A beat under ~12 ms can fall between two frames.
    const PULSE_MIN_S: f32 = 0.014;
    /// The rev limit when the vehicle gives none: what the game's overheat effect counts to.
    const RPM_MAX: f32 = 7100.0;
    /// How quickly the beats follow the revs: a stepped rev counter must not jump the rhythm.
    const FOLLOW_S: f64 = 0.08;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Beat {
        pub amplitude: f32,
        pub period_s: f32,
        pub pulse_s: f32,
    }
    /// The revs as a fraction of the limit.
    pub fn load(rpm: f32, rpm_max: f32) -> f32 {
        if !rpm.is_finite() || rpm <= 0.0 {
            return 0.0;
        }
        let limit = if rpm_max.is_finite() && rpm_max >= 100.0 { rpm_max } else { RPM_MAX };
        (rpm / limit).min(1.0)
    }
    fn beat(load: f32) -> Beat {
        let period_s = 1.0 / (RATE_IDLE + (RATE_FULL - RATE_IDLE) * load);
        Beat { amplitude: AMP_IDLE + (AMP_FULL - AMP_IDLE) * load, period_s, pulse_s: (0.45 * period_s).max(PULSE_MIN_S) }
    }
    /// The schedule, one for both hands.
    #[derive(Clone, Copy, Debug)]
    pub struct EngineBeats {
        load: f32,
        last: f64,
        next: f64,
    }
    impl EngineBeats {
        pub const NEW: EngineBeats = EngineBeats { load: 0.0, last: 0.0, next: 0.0 };
        /// Each frame: whether the engine is felt, its load, the time in seconds. The beat that is due now.
        pub fn step(&mut self, on: bool, load: f32, now: f64) -> Option<Beat> {
            if !on {
                *self = Self::NEW;
                return None;
            }
            let dt = (now - self.last).max(0.0);
            let follow = if self.last > 0.0 { dt / (dt + FOLLOW_S) } else { 1.0 };
            self.last = now;
            self.load += follow as f32 * (load - self.load);
            if now < self.next {
                return None;
            }
            let beat = beat(self.load);
            self.next = now + f64::from(beat.period_s);
            Some(beat)
        }
    }
}

/// THE STRIKE IS FELT: a hand seen to stop with nothing felt read as something not working. A touch after a tenth of a second
/// with none starts a strike; stopped within its first 80 ms by the setting's speed or more, the controller taps once. Not
/// again while it stays on, slides or flickers on and off the thing. The first step can be a slow one, so it is the strike's
/// most that counts.
pub mod strike {
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Strike {
        touched: u64,
        began: u64,
        most: f32,
        felt: bool,
    }
    impl Strike {
        pub const NONE: Strike = Strike { touched: 0, began: 0, most: 0.0, felt: true };
        /// On it already as the two are first looked at: no strike until it has been off.
        pub fn resting(&mut self, now: u64) {
            *self = Strike { touched: now, began: now, most: 0.0, felt: true };
        }
        /// A step in which the hand's body was stopped by `speed` (m/s); `feel` is the setting, 0 never. True for the tap.
        pub fn step(&mut self, speed: f32, now: u64, feel: f32) -> bool {
            if now.saturating_sub(self.touched) > 100 {
                *self = Strike { touched: now, began: now, most: 0.0, felt: false };
            }
            self.touched = now;
            self.most = self.most.max(speed);
            let tap = !self.felt && now - self.began <= 80 && feel > 0.0 && self.most >= feel;
            self.felt |= tap;
            tap
        }
    }
}

/// WHICH HAND THE GAME LOOKS ALONG. The engine has one look-at ray; it leaves a free hand, and with both free the two take
/// turns until one finds something. That one keeps it while it goes on finding, and through a short miss: a gap between two
/// buttons, a thin edge.
pub mod pointing {
    /// The game answers a ray a frame or two after it is cast: what it says sooner is still the other hand's answer.
    const SETTLE_S: f32 = 0.03;
    const TRY_S: f32 = 0.06;
    const KEEP_S: f32 = 0.35;

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Pointing {
        hand: Option<usize>,
        held: f32,
        missed: f32,
        found: bool,
    }
    impl Pointing {
        fn with(hand: Option<usize>) -> Pointing {
            Pointing { hand, held: 0.0, missed: 0.0, found: false }
        }
        /// Each frame: the hands free to point (0 left, 1 right), whether the game looks at something now. The hand the ray
        /// leaves, the right one first.
        pub fn step(&mut self, free: [bool; 2], found: bool, dt: f32) -> Option<usize> {
            let Some(hand) = self.hand.filter(|&h| free[h]) else {
                *self = Self::with([1, 0].into_iter().find(|&h| free[h]));
                return self.hand;
            };
            self.held += dt;
            if found && self.held >= SETTLE_S {
                self.found = true;
                self.missed = 0.0;
                return self.hand;
            }
            self.missed += dt;
            if free[1 - hand] && self.missed > if self.found { KEEP_S } else { TRY_S } {
                *self = Self::with(Some(1 - hand));
            }
            self.hand
        }
    }
}

/// A HAND LAID ON A DEVICE PRESSES IT, once. The press is held a while, as many of the game's interactions are holds, and is
/// not made again until the hand has been off it: not when the game takes its offer back and makes it again with the hand
/// still there (a door just opened offers to be closed; a braindance ended offers to be played).
pub mod laid_on {
    const HOLD_S: f32 = 1.2;
    /// Off for this long is off: the contact flickers as a hand settles on a surface.
    const OFF_S: f32 = 0.3;
    /// The offer gone for this long is the answer to the press.
    const ANSWER_S: f32 = 0.15;

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct LaidOn {
        on: bool,
        held: f32,
        off: f32,
        gone: f32,
        done: bool,
    }
    impl LaidOn {
        pub const NEW: LaidOn = LaidOn { on: false, held: 0.0, off: 0.0, gone: 0.0, done: false };
        /// A hand is on it, or was a moment ago.
        pub fn on(&self) -> bool {
            self.on
        }
        /// Each frame: whether the game offers a device, whether a hand is on that device. True while the button is down.
        pub fn step(&mut self, offered: bool, contact: bool, dt: f32) -> bool {
            if !offered {
                self.gone += dt;
                self.done |= self.gone > ANSWER_S;
                return self.on && !self.done;
            }
            self.gone = 0.0;
            if contact {
                self.off = 0.0;
                if !self.on {
                    *self = LaidOn { on: true, ..Self::NEW };
                }
            } else {
                self.off += dt;
                if self.off > OFF_S {
                    *self = Self::NEW;
                }
            }
            self.held += dt;
            self.done |= self.held > HOLD_S;
            self.on && !self.done
        }
    }
}

/// A JUMP WITHOUT A THUMB: both hands flicked up together, the way a person mimes a hop. One unbroken climb of both, from
/// below the shoulders to the setting's height, far enough, quick enough and side by side. The numbers are measured (the
/// fork's CyberpunkVRPort_Jump, 2026-10): seated the hands rise 0.22-0.30 m in 132-152 ms, standing 0.36-0.39 m in 212-280.
/// What it must not take for a hop fails one of the tests: a reload brings one hand to the other, the headset taken off is
/// slower (368 ms) and closes the hands, a throw has a grip held (the caller gives no sample then).
/// The heights are over the eyes, never the world's: in a lift the floor moves.
pub mod jump_gesture {
    /// Where the climb may start, and where it is no hop any more.
    const START_BELOW: f64 = -0.22;
    const CAP_ABOVE: f64 = 0.10;
    const MIN_RISE: f64 = 0.18;
    const MAX_S: f64 = 0.32;
    /// How alike the hands' heights are, and how far their distance may open (a hop opens it) or close.
    const PARALLEL: f64 = 0.12;
    const SEP_OPEN_MAX: f64 = 0.25;
    const SEP_CLOSE_MAX: f64 = 0.08;
    /// What a hand may give back in a frame without breaking the climb, and what it must gain to start one.
    const DIP: f64 = 0.025;
    const STIR: f64 = 0.002;
    /// One gesture is one jump.
    const COOLDOWN_S: f64 = 0.60;

    /// Both palms' heights over the eyes (metres, negative below) and their distance seen from above.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Sample {
        pub right: f64,
        pub left: f64,
        pub gap: f64,
    }
    /// A climb that ended: a jump, or what it failed on, with its numbers.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Climb {
        pub jump: bool,
        pub why: &'static str,
        pub rise: f64,
        pub seconds: f64,
        /// The slower hand's peak speed (m/s).
        pub speed: f64,
    }
    #[derive(Clone, Copy, Debug, Default)]
    pub struct JumpGesture {
        last: Option<(Sample, f64)>,
        start: Option<(Sample, f64)>,
        speed: f64,
        peak_speed: f64,
        ready_at: f64,
    }
    impl JumpGesture {
        /// Nothing to measure: no pose, a grip held, a vehicle.
        pub fn reset(&mut self) {
            self.last = None;
            self.start = None;
        }
        /// One frame at `now` (seconds): `height` both hands must reach, `min_speed` the slower one must have had.
        pub fn step(&mut self, s: Sample, now: f64, height: f64, min_speed: f64) -> Option<Climb> {
            let last = self.last.replace((s, now));
            let (was, was_at) = last?;
            let Some((from, at)) = self.start else {
                let up = s.right > was.right + STIR && s.left > was.left + STIR;
                if up && s.right <= START_BELOW && s.left <= START_BELOW && now > self.ready_at {
                    self.start = Some((Sample { gap: s.gap, ..was }, now));
                    self.speed = 0.0;
                    self.peak_speed = 0.0;
                }
                return None;
            };
            let seconds = now - at;
            let rise = (s.right - from.right).min(s.left - from.left);
            let spread = s.gap - from.gap;
            let failed = if s.right.max(s.left) > CAP_ABOVE {
                self.ready_at = now + COOLDOWN_S;
                "above the head"
            } else if (s.right - s.left).max(s.left - s.right) > PARALLEL {
                "the hands were not side by side"
            } else if spread > SEP_OPEN_MAX {
                "the hands flew apart"
            } else if spread < -SEP_CLOSE_MAX {
                "the hands closed on each other"
            } else if s.right < was.right - DIP || s.left < was.left - DIP {
                "the climb broke"
            } else if seconds > MAX_S {
                if rise >= MIN_RISE && s.right >= height && s.left >= height {
                    "too gentle"
                } else {
                    "too slow"
                }
            } else {
                ""
            };
            if !failed.is_empty() {
                self.reset();
                return Some(Climb { jump: false, why: failed, rise, seconds, speed: self.peak_speed });
            }
            let dt = now - was_at;
            if dt > 0.0005 {
                self.speed = self.speed * 0.5 + (s.right - was.right).min(s.left - was.left) / dt * 0.5;
                self.peak_speed = self.peak_speed.max(self.speed);
            }
            if s.right < height || s.left < height || rise < MIN_RISE || self.peak_speed < min_speed {
                return None; // the climb goes on
            }
            self.reset();
            self.ready_at = now + COOLDOWN_S;
            Some(Climb { jump: true, why: "", rise, seconds, speed: self.peak_speed })
        }
    }
}

#[cfg(test)]
mod tests;
