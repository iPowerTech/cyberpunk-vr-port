//! THE FORK'S OWN SETTINGS, in one place: the keys of vrport.ini the fork adds to the port's, their defaults, ranges, text
//! and current values. The ini poll's values and the overlay's snapshot each carry them whole, as their last field.
use crate::crt::{ptr, scan};
use crate::wheel_range::{bike_throttle_full_degrees, BIKE_THROTTLE_FULL_DEFAULT};
use core::ffi::{c_char, c_void, CStr};
use std::ffi::CString;
use std::sync::RwLock;

/// xr_swap_x_a: the buttons as they are / always swapped / swapped only while the game shows something to take.
pub const SWAP_XA_OFF: i32 = 0;
pub const SWAP_XA_ALWAYS: i32 = 1;
pub const SWAP_XA_TO_TAKE: i32 = 2;
/// xr_scanner_button: what opens the scanner with the hand at the ear.
pub const SCANNER_GRIP: i32 = 0;
pub const SCANNER_STICK: i32 = 1;
/// xr_sprint_mode: the left stick held forward, its click, the right stick pushed forward.
pub const SPRINT_STICK_CLICK: i32 = 1;
pub const SPRINT_RIGHT_STICK: i32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForkControls {
    pub swap_x_a: i32,
    pub scanner_button: i32,
    /// Both hands flicked up jump; the height they must reach (metres over the eyes, negative below) and their speed (m/s).
    pub jump_gesture: i32,
    pub jump_gesture_height: f32,
    pub jump_gesture_speed: f32,
    /// A motorcycle's right grip rolled back opens the throttle, full at this many degrees.
    pub bike_twist_throttle: i32,
    pub bike_throttle_full_deg: f32,
    /// The engine's revs in a hand on the wheel or the bars: its strength, 0 off.
    pub engine_haptics: f32,
    /// The controller taps when a hand's body is stopped by this much or more (m/s): 0 never.
    pub contact_haptic_speed: f32,
    /// What a free hand points at is what the game offers, and a hand laid on a device presses it.
    pub hand_interact: i32,
    /// A braindance's viewpoint stays put until the recording is this far from it (metres): 0 follows the recording.
    pub bd_hold_radius: f32,
    /// A dialogue's answers on the left wrist (mechanics/dialog_wrist.rs); 0 the game's list in front.
    pub dialog_wrist: i32,
    /// DFR, foveated NR: DLSS 5 Neural Rendering only on a region of each eye (cvr-render dfr.rs), its
    /// width and height in percent of the eye and its edge blend in percent of the way from its border to its centre.
    pub dfr_nr: i32,
    pub dfr_nr_width: f32,
    pub dfr_nr_height: f32,
    pub dfr_nr_feather: f32,
    /// The region follows the gaze (eye tracking); 0, or no gaze, keeps it on the lens axis.
    pub dfr_nr_gaze: i32,
    /// The region's own easing of the gaze (cvr-render eye_gaze.rs `DfrSmooth`): still while the eye rests on a
    /// point, gliding when it moves on; its strength in percent, 0 follows every small movement of the eye.
    pub dfr_nr_gaze_smooth: i32,
    pub dfr_nr_gaze_smoothing: f32,
    /// The ULTIMATE page.
    pub ultimate: crate::ultimate::Ultimate,
}

pub const BD_HOLD_MAX: f32 = 20.0;
pub const DFR_NR_SIZE_MIN: f32 = 20.0;
pub const CONTACT_SPEED_MIN: f32 = 0.05;
pub const JUMP_HEIGHT_MIN: f32 = -0.45;
pub const JUMP_HEIGHT_MAX: f32 = -0.05;
pub const JUMP_SPEED_MIN: f32 = 0.5;
pub const JUMP_SPEED_MAX: f32 = 4.0;

fn within(v: f32, lo: f32, hi: f32, default: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        default
    }
}

impl ForkControls {
    pub const DEFAULT: ForkControls = ForkControls {
        swap_x_a: SWAP_XA_TO_TAKE,
        scanner_button: SCANNER_GRIP,
        jump_gesture: 1,
        jump_gesture_height: -0.30,
        jump_gesture_speed: 1.5,
        bike_twist_throttle: 1,
        bike_throttle_full_deg: BIKE_THROTTLE_FULL_DEFAULT,
        engine_haptics: 0.0,
        contact_haptic_speed: CONTACT_SPEED_MIN,
        hand_interact: 1,
        bd_hold_radius: 5.0,
        dialog_wrist: 1,
        dfr_nr: 0,
        dfr_nr_width: 50.0,
        dfr_nr_height: 50.0,
        dfr_nr_feather: 30.0,
        dfr_nr_gaze: 1,
        dfr_nr_gaze_smooth: 1,
        dfr_nr_gaze_smoothing: 50.0,
        ultimate: crate::ultimate::Ultimate::DEFAULT,
    };
    /// One line of vrport.ini: true when it was one of these keys.
    ///
    /// # Safety
    /// `line` is a C string.
    pub unsafe fn parse_line(&mut self, line: *const c_char) -> bool {
        // SAFETY: the caller's line; each field of the type its format converts into.
        let read = |format: &CStr, field: *mut c_void| unsafe { scan(line, format, &[field]) == 1 };
        read(c"xr_swap_x_a = %d", ptr(&mut self.swap_x_a))
            || read(c"xr_scanner_button = %d", ptr(&mut self.scanner_button))
            || read(c"xr_jump_gesture = %d", ptr(&mut self.jump_gesture))
            || read(c"xr_jump_gesture_height = %f", ptr(&mut self.jump_gesture_height))
            || read(c"xr_jump_gesture_speed = %f", ptr(&mut self.jump_gesture_speed))
            || read(c"xr_bike_twist_throttle = %d", ptr(&mut self.bike_twist_throttle))
            || read(c"xr_bike_throttle_full_deg = %f", ptr(&mut self.bike_throttle_full_deg))
            || read(c"xr_vehicle_engine_haptics = %f", ptr(&mut self.engine_haptics))
            || read(c"xr_contact_haptic_speed = %f", ptr(&mut self.contact_haptic_speed))
            || read(c"xr_hand_interact = %d", ptr(&mut self.hand_interact))
            || read(c"xr_bd_hold_radius = %f", ptr(&mut self.bd_hold_radius))
            || read(c"xr_dialog_wrist = %d", ptr(&mut self.dialog_wrist))
            || read(c"xr_dfr_nr = %d", ptr(&mut self.dfr_nr))
            || read(c"xr_dfr_nr_width = %f", ptr(&mut self.dfr_nr_width))
            || read(c"xr_dfr_nr_height = %f", ptr(&mut self.dfr_nr_height))
            || read(c"xr_dfr_nr_feather = %f", ptr(&mut self.dfr_nr_feather))
            || read(c"xr_dfr_nr_gaze = %d", ptr(&mut self.dfr_nr_gaze))
            || read(c"xr_dfr_nr_gaze_smooth = %d", ptr(&mut self.dfr_nr_gaze_smooth))
            || read(c"xr_dfr_nr_gaze_smoothing = %f", ptr(&mut self.dfr_nr_gaze_smoothing))
            // SAFETY: the caller's line.
            || unsafe { self.ultimate.parse_line(line) }
    }
    pub fn clamped(self) -> ForkControls {
        let d = Self::DEFAULT;
        ForkControls {
            swap_x_a: if (0..=2).contains(&self.swap_x_a) { self.swap_x_a } else { d.swap_x_a },
            scanner_button: i32::from(self.scanner_button == SCANNER_STICK),
            jump_gesture: i32::from(self.jump_gesture != 0),
            jump_gesture_height: within(self.jump_gesture_height, JUMP_HEIGHT_MIN, JUMP_HEIGHT_MAX, d.jump_gesture_height),
            jump_gesture_speed: within(self.jump_gesture_speed, JUMP_SPEED_MIN, JUMP_SPEED_MAX, d.jump_gesture_speed),
            bike_twist_throttle: i32::from(self.bike_twist_throttle != 0),
            bike_throttle_full_deg: bike_throttle_full_degrees(self.bike_throttle_full_deg),
            engine_haptics: within(self.engine_haptics, 0.0, 2.0, d.engine_haptics),
            contact_haptic_speed: if self.contact_haptic_speed <= 0.0 {
                0.0
            } else {
                within(self.contact_haptic_speed, CONTACT_SPEED_MIN, 1.0, d.contact_haptic_speed)
            },
            hand_interact: i32::from(self.hand_interact != 0),
            bd_hold_radius: within(self.bd_hold_radius, 0.0, BD_HOLD_MAX, d.bd_hold_radius),
            dialog_wrist: i32::from(self.dialog_wrist != 0),
            dfr_nr: i32::from(self.dfr_nr != 0),
            dfr_nr_width: within(self.dfr_nr_width, DFR_NR_SIZE_MIN, 100.0, d.dfr_nr_width),
            dfr_nr_height: within(self.dfr_nr_height, DFR_NR_SIZE_MIN, 100.0, d.dfr_nr_height),
            dfr_nr_feather: within(self.dfr_nr_feather, 0.0, 100.0, d.dfr_nr_feather),
            dfr_nr_gaze: i32::from(self.dfr_nr_gaze != 0),
            dfr_nr_gaze_smooth: i32::from(self.dfr_nr_gaze_smooth != 0),
            dfr_nr_gaze_smoothing: within(self.dfr_nr_gaze_smoothing, 0.0, 100.0, d.dfr_nr_gaze_smoothing),
            ultimate: self.ultimate.clamped(),
        }
    }
    /// Its lines of vrport.ini.
    pub fn ini_text(&self) -> CString {
        let v = self.clamped();
        let text = format!(
            "xr_swap_x_a={}\nxr_scanner_button={}\nxr_jump_gesture={}\nxr_jump_gesture_height={:.2}\nxr_jump_gesture_speed={:.2}\n\
             xr_bike_twist_throttle={}\nxr_bike_throttle_full_deg={:.1}\nxr_vehicle_engine_haptics={:.3}\n\
             xr_contact_haptic_speed={:.3}\nxr_hand_interact={}\nxr_bd_hold_radius={:.2}\nxr_dialog_wrist={}\n\
             xr_dfr_nr={}\nxr_dfr_nr_width={:.1}\nxr_dfr_nr_height={:.1}\nxr_dfr_nr_feather={:.1}\nxr_dfr_nr_gaze={}\n\
             xr_dfr_nr_gaze_smooth={}\nxr_dfr_nr_gaze_smoothing={:.1}\n{}",
            v.swap_x_a,
            v.scanner_button,
            v.jump_gesture,
            v.jump_gesture_height,
            v.jump_gesture_speed,
            v.bike_twist_throttle,
            v.bike_throttle_full_deg,
            v.engine_haptics,
            v.contact_haptic_speed,
            v.hand_interact,
            v.bd_hold_radius,
            v.dialog_wrist,
            v.dfr_nr,
            v.dfr_nr_width,
            v.dfr_nr_height,
            v.dfr_nr_feather,
            v.dfr_nr_gaze,
            v.dfr_nr_gaze_smooth,
            v.dfr_nr_gaze_smoothing,
            v.ultimate.ini_text(),
        );
        CString::new(text).unwrap_or_default()
    }
}

static CURRENT: RwLock<ForkControls> = RwLock::new(ForkControls::DEFAULT);
/// The settings as they are now.
pub fn current() -> ForkControls {
    *CURRENT.read().unwrap_or_else(|p| p.into_inner())
}
pub fn set(v: ForkControls) {
    *CURRENT.write().unwrap_or_else(|p| p.into_inner()) = v.clamped();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(v: &mut ForkControls, text: &str) -> i32 {
        text.lines()
            .filter(|l| {
                let line = CString::new(*l).unwrap();
                // SAFETY: a C string.
                unsafe { v.parse_line(line.as_ptr()) }
            })
            .count() as i32
    }
    #[test]
    fn its_text_reads_back() {
        let v = ForkControls {
            swap_x_a: 1,
            scanner_button: 1,
            jump_gesture: 0,
            jump_gesture_height: -0.25,
            jump_gesture_speed: 2.5,
            bike_twist_throttle: 0,
            bike_throttle_full_deg: 45.0,
            engine_haptics: 1.25,
            contact_haptic_speed: 0.2,
            hand_interact: 0,
            bd_hold_radius: 7.5,
            dialog_wrist: 0,
            dfr_nr: 1,
            dfr_nr_width: 40.0,
            dfr_nr_height: 35.5,
            dfr_nr_feather: 12.5,
            dfr_nr_gaze: 0,
            dfr_nr_gaze_smooth: 0,
            dfr_nr_gaze_smoothing: 72.5,
            ultimate: crate::ultimate::Ultimate { on: 1, saturation: 120.0, ..crate::ultimate::Ultimate::DEFAULT },
        };
        let mut back = ForkControls::DEFAULT;
        assert_eq!(parse(&mut back, v.ini_text().to_str().unwrap()), 19 + v.ultimate.ini_text().lines().count() as i32);
        assert_eq!(back, v);
        assert_eq!(ForkControls::DEFAULT.clamped(), ForkControls::DEFAULT);
    }
    #[test]
    fn one_key_is_not_another_and_the_values_are_kept_in_range() {
        let mut v = ForkControls::DEFAULT;
        assert_eq!(parse(&mut v, "xr_jump_gesture_height = -2\nxr_jump_gesture_speed=99\nxr_swap_x_a=7\nxr_bike_body_lean=1\nxr_hand_interact_axis=0"), 3);
        assert_eq!(v.jump_gesture, 1, "xr_jump_gesture is not read from the longer keys");
        let v = v.clamped();
        assert_eq!((v.jump_gesture_height, v.jump_gesture_speed, v.swap_x_a), (JUMP_HEIGHT_MIN, JUMP_SPEED_MAX, SWAP_XA_TO_TAKE));
        assert_eq!(ForkControls { jump_gesture_speed: f32::NAN, ..v }.clamped().jump_gesture_speed, 1.5);
        let contact = |speed| ForkControls { contact_haptic_speed: speed, ..v }.clamped().contact_haptic_speed;
        assert_eq!([0.0, -1.0, 0.01, 3.0, f32::NAN].map(contact), [0.0, 0.0, 0.05, 1.0, 0.05]);
        let size = |w| ForkControls { dfr_nr_width: w, ..v }.clamped().dfr_nr_width;
        assert_eq!([5.0, 60.0, 150.0, f32::NAN].map(size), [DFR_NR_SIZE_MIN, 60.0, 100.0, 50.0]);
        let mut v = ForkControls::DEFAULT;
        assert_eq!(parse(&mut v, "xr_dfr_nr_width=30\nxr_dfr_nr = 1"), 2);
        assert_eq!((v.dfr_nr, v.dfr_nr_width), (1, 30.0), "xr_dfr_nr is not read from the longer keys");
        assert_eq!(parse(&mut v, "xr_dfr_nr_gaze_smoothing=20\nxr_dfr_nr_gaze_smooth=0\nxr_dfr_nr_gaze = 0"), 3);
        assert_eq!((v.dfr_nr_gaze, v.dfr_nr_gaze_smooth, v.dfr_nr_gaze_smoothing), (0, 0, 20.0));
        let smoothing = |s| ForkControls { dfr_nr_gaze_smoothing: s, ..v }.clamped().dfr_nr_gaze_smoothing;
        assert_eq!([-5.0, 35.0, 250.0, f32::NAN].map(smoothing), [0.0, 35.0, 100.0, 50.0]);
    }
}
