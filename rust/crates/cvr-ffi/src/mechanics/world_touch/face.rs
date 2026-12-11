//! SCREENS DRAWN ON A MESH WHOSE COMPONENT SITS OFF THE GLASS (the fork's). A fast travel terminal draws its screen on its
//! mesh, while the widget component's own frame lies at the pillar's foot, 1.1-1.2 m under the glass, and the glass faces the
//! component's -X, not the -Y the touch gives every screen: the touch never listed it, and the picker's ray, run along -Y,
//! never met it (measured 2026-11-22). For a screen with a mesh binding the game's own mesh picker is asked along each of the
//! component's six axes from each fingertip; the axis whose hit lies closest to a finger three looks running is the glass's,
//! its outward side the eyes', and those hits its centre. Kept in the component's own frame: a moving screen keeps it. A
//! screen the picker meets along its own face keeps that one.
use super::{field, handle_field, V4};
use red4ext_abi::cname::CName;
use red4ext_abi::handle::Handle;
use std::collections::HashMap;

extern "C" {
    fn cvr_cpp_verbose_log() -> i32;
}
type V3 = [f64; 3];
/// The component's axes in the world (X, Y, Z), then its place.
type Matrix = [V4; 4];

/// The eyes to a mesh-bound component's origin: listed and looked at within this.
pub(super) const REACH_SQ: f64 = 2.5 * 2.5;
/// A hit this close to the finger along its axis, this many looks running, ten looks a second.
const NEAR: f64 = 0.15;
const RUNS: u32 = 3;
const EVERY: f64 = 0.1;

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn unit(a: V4, sign: f64) -> Option<V3> {
    let n = dot(&a, &a).sqrt();
    (n > 0.001).then(|| [a[0] * sign / n, a[1] * sign / n, a[2] * sign / n])
}

enum Face {
    /// The picker meets it along its own face.
    Own,
    Glass { axis: usize, sign: f64, centre: V3 },
}
#[derive(Default)]
struct Looks {
    wait: f64,
    axis: usize,
    runs: u32,
    sum: V3,
}
/// By the screen's key.
#[derive(Default)]
pub(super) struct Faces {
    known: HashMap<String, Face>,
    looks: HashMap<String, Looks>,
}

/// The mesh a screen is drawn on.
pub(super) fn binding(component: &Handle) -> Option<String> {
    let binding = handle_field(component, "meshTargetBinding").ok().filter(|b| !b.is_null())?;
    // SAFETY: the binding, held; its CName field.
    let name = unsafe { *(field(&binding, "bindName").ok()? as *const CName) };
    let text = name.text().to_string();
    (name.0 != 0 && !text.is_empty() && text != "None").then_some(text)
}
/// The picker's contact points along a normal, per hand (world_touch::pointer gives a sample and a point for each).
fn picked(component: &Handle, matrix: &Matrix, normal: V3) -> [Option<V3>; 2] {
    let f = |v: f64| v as f32;
    let centre = [f(matrix[3][0]), f(matrix[3][1]), f(matrix[3][2]), 1.0];
    // SAFETY: the component, held.
    let r = unsafe { cvr_rig::vrik::world_touch::pointer(component, centre, [f(normal[0]), f(normal[1]), f(normal[2]), 0.0]) };
    core::array::from_fn(|hand| {
        let p = r.get(hand * 2 + 1)?;
        (p[0] != 0.0 || p[1] != 0.0 || p[2] != 0.0).then(|| [p[0] as f64, p[1] as f64, p[2] as f64])
    })
}

impl Faces {
    pub(super) fn pending(&self, key: &str) -> bool {
        !self.known.contains_key(key)
    }
    /// The glass found off the component: its centre and outward normal in the world, now.
    pub(super) fn glass(&self, key: &str, matrix: &Matrix) -> Option<(V4, V3)> {
        let Face::Glass { axis, sign, centre } = self.known.get(key)? else { return None };
        let mut at = matrix[3];
        for k in 0..3 {
            at[k] += (0..3).map(|a| matrix[a][k] * centre[a]).sum::<f64>();
        }
        Some((at, unit(matrix[*axis], *sign)?))
    }
    /// One look at a screen whose face is not known yet: `own` is the outward normal the touch gives it.
    pub(super) fn look(&mut self, key: &str, mesh: &str, component: &Handle, matrix: &Matrix, view: V4, own: V3, dt: f64) {
        let p = self.looks.entry(key.to_string()).or_default();
        p.wait -= dt;
        if p.wait > 0.0 {
            return;
        }
        p.wait = EVERY;
        // SAFETY: the F10 switch.
        let told = unsafe { cvr_cpp_verbose_log() } != 0;
        if picked(component, matrix, own).iter().any(|p| p.is_some()) {
            if told {
                cvr_host::log!("[world-touch] screen {key}, drawn on mesh {mesh}: the picker meets it along its own face\n");
            }
            self.looks.remove(key);
            self.known.insert(key.to_string(), Face::Own);
            return;
        }
        let fingers: [Option<V3>; 2] = core::array::from_fn(|hand| {
            let mut f = [0.0f32; 3];
            // SAFETY: three floats of ours.
            unsafe { cvr_rig::vrik::vr_menu::cvr_vrmenu_finger_world(hand as i32, f.as_mut_ptr()) }.then(|| f.map(f64::from))
        });
        let mut best: Option<(usize, f64, V3)> = None;
        for axis in 0..3 {
            for sign in [-1.0, 1.0] {
                let Some(normal) = unit(matrix[axis], sign) else { continue };
                for (finger, hit) in fingers.iter().zip(picked(component, matrix, normal)) {
                    if let (Some(finger), Some(hit)) = (finger, hit) {
                        let d = (0..3).map(|k| (finger[k] - hit[k]) * normal[k]).sum::<f64>().abs();
                        if d <= NEAR && best.is_none_or(|(_, b, _)| d < b) {
                            best = Some((axis, d, hit));
                        }
                    }
                }
            }
        }
        let Some((axis, _, hit)) = best else { return };
        if axis != p.axis {
            *p = Looks { wait: p.wait, axis, ..Looks::default() };
        }
        let from = [hit[0] - matrix[3][0], hit[1] - matrix[3][1], hit[2] - matrix[3][2]];
        p.runs += 1;
        for a in 0..3 {
            p.sum[a] += dot(&from, &matrix[a]) / dot(&matrix[a], &matrix[a]).max(1e-6);
        }
        let Some(outward) = unit(matrix[axis], 1.0) else { return };
        let eyes = (0..3).map(|k| (view[k] - hit[k]) * outward[k]).sum::<f64>();
        // the eyes in the glass's plane: no side yet
        if p.runs < RUNS || eyes.abs() < 0.05 {
            return;
        }
        let (sign, centre) = (eyes.signum(), p.sum.map(|s| s / f64::from(p.runs)));
        if told {
            cvr_host::log!(
                "[world-touch] screen {key}, drawn on mesh {mesh}: its glass faces the component's {}{}, centre {:+.0} {:+.0} {:+.0} cm in its frame\n",
                if sign > 0.0 { '+' } else { '-' },
                ['X', 'Y', 'Z'][axis],
                centre[0] * 100.0,
                centre[1] * 100.0,
                centre[2] * 100.0
            );
        }
        self.looks.remove(key);
        self.known.insert(key.to_string(), Face::Glass { axis, sign, centre });
    }
}
