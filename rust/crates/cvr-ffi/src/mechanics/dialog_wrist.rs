//! The fork's DIALOGUE ON THE WRIST (the C++ fork's CyberpunkVRPort_Menu/modules/dialog_wrist.lua): a conversation's
//! answers, the game's own list (UIInteractions.DialogChoiceHubs, drawn by the HUD in front of the camera), shown again
//! on a small screen over the LEFT wrist while the game shows them; the player brings the wrist up to read them. The
//! game's list in front is hidden whenever the wrist can show it. F10 > HUD "Dialogue choices on the left wrist"
//! (xr_dialog_wrist) turns it all off. In a car's front seats it stands on the dashboard's centre (dash_frame); on a
//! bike, and while the VR menu is open, the game's list stays in front.
//! LEFT-HANDED CONTROLS (VRLeftHanded) put it on the right wrist.
//!
//! THE RIGHT HAND PICKS (pick), as in the VR menu: its pointer's beam, or its fingertip within HOVER of the panel, over
//! an answer of the active hub moves the game's highlight there a step at a time (ChoiceScrollUp / ChoiceScrollDown,
//! as the stick does); the fingertip pushed into the HIGHLIGHTED answer takes it (ChoiceApply, as A does). The stick
//! and A keep working. With left-handed controls the left hand picks on the right wrist; on the dashboard the right
//! hand either way (the car's centre is on that side). While the answers show the two hands do not meet: the finger
//! pushed the other hand and the panel away (user, 2026-11-22).
//!
//! THE SCREEN is the menu's (vr_menu.ent, 3200 x 1600 px on 1.00 x 0.50 m, alpha blended: what is not drawn is not
//! there), as two components of the player (vrp_wrist_display, vrp_wrist_ui: tools/ent/add_wrist_screen.py), so it is
//! drawn where the player is in the same frame: a spawned vr_menu.ent reached the screen a frame behind a walking player
//! and hopped after it by 50-80 mm a frame (measured 2026-11-22). A player that carries none (a replacer) gets a
//! spawned one. It faces the eyes, upright, its bottom edge LIFT over the wrist, placed every frame.
//!
//! ITS DISPLAY IS SWITCHED ON ONCE, OUT OF SIGHT, AND NEVER OFF: switched on, the engine makes the plane's render proxy
//! anew, an opaque black plane until the texture is bound some frames later. Brought to the wrist from out of sight as
//! a dialogue appeared, it showed black first, every time (user, 2026-11-23). So it warms up behind the head, then
//! stays at the wrist for the session, its content transparent between dialogues.
//!
//! THE GAME'S OWN LIST: dialog.inkwidget's library item "dialog", the one the HUD shows, spawned on this screen through
//! the HUD's interactions hub controller (its library declares dialog.inkwidget). Its own dialogWidgetGameController
//! reads the board and draws it, with the game's colours, captions, timers and highlight (measured 2026-11-22).
//!
//! Verbose log (F10 > GENERAL > Diagnostics "Verbose log (spammy diag)"): "[dialog-wrist]" lines, and every 2 s while
//! the game shows answers the state of the screen, the game's list on it and the list in front.
use super::lobby_ink as ink;
use super::lobby_rtti::{self as rt, Val, A};
use super::lobby_spawn::{self as sp, add, cross, mul, norm, sub, Q, V3};
use super::menu_ink as k;
use super::menu_rt::*;
use crate::script_call::Value;
use red4ext_abi::cname::CName;
use red4ext_abi::handle::Handle;
use std::sync::Mutex;

const ENT: &str = "vrport\\ui\\vr_menu.ent";
const UI: &str = "vrp_menu_ui";
const OWN_UI: &str = "vrp_wrist_ui";
const OWN_DISPLAY: &str = "vrp_wrist_display";
const CW: f64 = 3200.0;
const CH: f64 = 1600.0;
const PX: f64 = 3200.0;
const DIALOG_LIB: &str = "base\\gameplay\\gui\\widgets\\interactions\\dialog.inkwidget";
const MAIN_VERT: &str = "mainVerticalContainer";
/// The game's list's width on the canvas, px; how long its controller may take to spawn its first hub, s.
const GAME_W: f64 = 760.0;
const GAME_WAIT: f64 = 1.5;
/// A list with no size yet keeps the last fit, or before any the fit of the list as measured (1072 x 244, a one-hub
/// answer list, 2026-11-22): drawn at the game's own scale it shrank a moment after, at every line.
const KNOWN_W: f64 = 1072.0;
const KNOWN_H: f64 = 244.0;
/// s after the game's rows are all there; shown anyway past ROWS_MOST.
const ROWS_SETTLE: f64 = 0.05;
const ROWS_MOST: f64 = 1.0;
/// The panel's bottom edge over the wrist, world up, m; seconds between reads of the board.
const LIFT: f64 = 0.05;
/// The panel this far toward the body's middle from the wrist, m: the picking hand reaches it with the finger before its
/// palm comes onto the other hand (user, 2026-12-09: pointing at the panel the right hand pushed the left one).
const INWARD: f64 = 0.10;
const POLL: f64 = 1.0 / 15.0;
/// Out of sight while the display warms up: HEAD_BACK m behind the eyes, for WARM_UP s after the display goes on,
/// MOVE_WAIT s there before it does. Made 5 m under the floor the engine never gave the screen its canvas (2026-11-22).
const HEAD_BACK: f64 = 0.5;
const WARM_UP: f64 = 1.5;
const MOVE_WAIT: f64 = 0.15;
/// The eyes more than this behind the steering wheel's hub, m: a seat behind (the wrist, as on foot).
const FRONT_ROW: f64 = 0.9;
/// Picking, m from the panel (+ in front): the fingertip points within HOVER, arms from ARM, takes past PRESS, and
/// further than THROUGH behind it is no longer on it.
const HOVER: f64 = 0.10;
const ARM: f64 = 0.025;
const PRESS: f64 = 0.010;
const THROUGH: f64 = -0.05;
/// s between highlight steps; a step the game has not answered by STEP_LOST is lost.
const STEP_WAIT: f64 = 0.10;
const STEP_LOST: f64 = 0.40;
/// s: no take within DEAD of the answers appearing or changing, nor twice within COOLDOWN.
const DEAD: f64 = 0.5;
const COOLDOWN: f64 = 0.6;
const HAPTIC_CLICK: i32 = 20;
/// ms the hands are kept apart, asked again every frame the answers show.
const APART_MS: u64 = 300;
/// s a new screen has to come ready; screens made in a row before giving up.
const READY_WAIT: f64 = 3.0;
const TRIES: u32 = 3;

/// What the board says: the hubs with answers (their ids, answer counts, the answers shown unavailable) and the active
/// hub.
struct Hubs {
    rows: Vec<usize>,
    ids: Vec<i64>,
    inactive: Vec<Vec<bool>>,
    active: i64,
    sig: String,
}
/// The hand on the panel: the answer it points at, the step sent and not yet answered (from, at), the last step, the
/// fingertip armed, the last take.
#[derive(Default)]
struct Pick {
    target: Option<i64>,
    pending: Option<(i64, f64)>,
    step_at: Option<f64>,
    armed: bool,
    applied_at: Option<f64>,
}
/// An answer on the wrist: its hub (as Hubs, 0-based), its index, its box in canvas px.
#[derive(Clone, Copy)]
struct Row {
    hub: usize,
    index: usize,
    b: [f64; 4],
}

#[derive(Default)]
struct Screen {
    own: bool,
    /// A spawned screen's entity id.
    id: Option<u64>,
    at: f64,
    entity: Handle,
    comp: Handle,
    disp: Handle,
    root: Handle,
    built: bool,
    gpu: bool,
    display_on: bool,
    hide_at: Option<f64>,
    warm_at: f64,
    checked_at: f64,
    at_wrist: bool,
    /// A pixel drawn until the display is on (the canvas is written to the GPU only with something on it).
    warm: Handle,
    holder: Handle,
    game: Handle,
    cursor: Handle,
    /// Some while its controller has spawned no hub yet: the time waited.
    waited: Option<f64>,
    /// The game's list could not be had on this screen: the list in front stays.
    failed: bool,
    shown: bool,
    last_scale: Option<f64>,
    last_h: Option<f64>,
    size_from: &'static str,
    ready_at: Option<f64>,
    unready: f64,
}

/// The HUD's own list in front of the camera, hidden by opacity while the wrist can show the answers.
#[derive(Default)]
struct Original {
    list: Handle,
    hidden: bool,
    looked_at: Option<f64>,
}

#[derive(Default)]
struct Wrist {
    time: f64,
    screen: Option<Screen>,
    tries: u32,
    own_failed: bool,
    poll_at: Option<f64>,
    data: Option<Hubs>,
    /// The mounted vehicle (null on foot) and whether it is a car.
    vehicle: Handle,
    car: bool,
    spot_told: &'static str,
    sig: Option<String>,
    showing: bool,
    /// When the answers last appeared or changed.
    shown_at: f64,
    pick: Pick,
    on_dash: bool,
    panel_h: f64,
    original: Original,
    status: String,
    status_told: String,
    diag_at: Option<f64>,
    /// The hands' physics while the answers show, as last told: meeting, the right one and the left one meet the body.
    hands_told: Option<[bool; 3]>,
}
// SAFETY: made, read and dropped on the game's main thread, where the mechanics tick.
unsafe impl Send for Wrist {}
static WRIST: Mutex<Option<Wrist>> = Mutex::new(None);

extern "C" {
    fn cvr_cpp_verbose_log() -> i32;
}
/// F10 > GENERAL > Diagnostics "Verbose log (spammy diag)".
fn verbose() -> bool {
    // SAFETY: the C++ half's switch.
    unsafe { cvr_cpp_verbose_log() != 0 }
}
fn note(s: &str) {
    if verbose() {
        cvr_host::log::write(&format!("[dialog-wrist] {s}\n"));
    }
}
fn f3(v: [f32; 4]) -> V3 {
    [f64::from(v[0]), f64::from(v[1]), f64::from(v[2])]
}
fn children(w: &Handle) -> usize {
    rt::num(w, "GetNumChildren", &[]).unwrap_or(0.0).max(0.0) as usize
}
fn child_at(w: &Handle, i: usize) -> Handle {
    rt::obj(w, "GetWidgetByIndex", &[A::N(i as f64)])
}
fn name_of(w: &Handle) -> u64 {
    ink::get::<u64>(w, "GetName", &[]).unwrap_or(0)
}

// ---------------------------------------------------------------- what the game shows
/// The answers on screen: each hub's answer count (hubs without answers left out) and a signature of them.
fn read_hubs() -> Option<Hubs> {
    let dd = super::boards::cached_definition("UIInteractions").ok()?;
    let bb = super::boards::system_board(&dd).ok()?;
    if bb.is_null() {
        return None;
    }
    let f = super::boards::cached_field("UIInteractions", "DialogChoiceHubs").ok()?;
    let v = rt::call(&bb, "GetVariant", &[A::P(f.cast_const())])?;
    let lists = variant_inner(&v)?;
    let mut out = Hubs { rows: Vec::new(), ids: Vec::new(), inactive: Vec::new(), active: board_int("ActiveChoiceHubID")?, sig: String::new() };
    if let Some(hubs) = lists.f("choiceHubs") {
        for hub in items(&hubs) {
            let choices = hub.f("choices").map(|c| items(&c)).unwrap_or_default();
            if choices.is_empty() {
                continue;
            }
            out.sig += &format!("{}|{}\n", fnum(&hub, "id"), ftext(&hub, "title"));
            for c in &choices {
                out.sig += &format!("{}|{}\n", ftext(c, "localizedName"), c.f("type").map_or(0.0, |t| fnum(&t, "properties")));
            }
            out.rows.push(choices.len());
            out.ids.push(fnum(&hub, "id") as i64);
            // gameinteractionsChoiceType bit 2: Inactive
            out.inactive.push(choices.iter().map(|c| (c.f("type").map_or(0.0, |t| fnum(&t, "properties")) as i64) & 4 != 0).collect());
        }
    }
    Some(out)
}
/// An Int of the UIInteractions board (ActiveChoiceHubID, SelectedIndex).
fn board_int(name: &'static str) -> Option<i64> {
    let dd = super::boards::cached_definition("UIInteractions").ok()?;
    let bb = super::boards::system_board(&dd).ok()?;
    if bb.is_null() {
        return None;
    }
    let id = super::boards::cached_field("UIInteractions", name).ok()?;
    rt::call(&bb, "GetInt", &[A::P(id.cast_const())]).and_then(|o| Val::of(&o).num()).map(|v| v as i64)
}
/// The HUD's interactions hub: its library declares dialog.inkwidget.
fn hub_controller() -> Handle {
    let layer = sp::native_handle("VRInkLayer", &[sp::cn("inkHUDLayer")]);
    if layer.is_null() {
        return layer;
    }
    super::hud_panel::game_controllers(&layer)
        .unwrap_or_default()
        .into_iter()
        .find(|c| super::belt::class_name(c) == "gameuiInteractionsHubGameController")
        .unwrap_or_else(Handle::null)
}

// ---------------------------------------------------------------- the screen: the player's own, or a spawned one
fn own_screen(pl: &Handle, time: f64) -> Option<Screen> {
    let comp = sp::find_comp(pl, OWN_UI);
    let disp = sp::find_comp(pl, OWN_DISPLAY);
    if comp.is_null() || disp.is_null() {
        return None;
    }
    let root = ink::child(&comp, "GetWidget", &[]);
    if root.is_null() {
        return None;
    }
    Some(Screen { own: true, at: time, entity: pl.clone(), comp, disp, root, ..Default::default() })
}
fn resolve(h: &mut Screen) -> bool {
    if !h.comp.is_null() && !h.root.is_null() {
        return true;
    }
    if h.own || h.id.is_none() {
        return false;
    }
    h.entity = sp::find_entity(h.id);
    if !h.entity.is_null() {
        h.comp = sp::find_comp(&h.entity, UI);
        h.disp = sp::find_comp(&h.entity, "display");
    }
    if !h.comp.is_null() {
        h.root = ink::child(&h.comp, "GetWidget", &[]);
    }
    !h.comp.is_null() && !h.root.is_null()
}
/// The player's pose for the model <-> world mapping: the engine's (this frame's, the route the wrist is smooth by on
/// foot) while it is the player's; else the script's. In a car the engine's read (0, 0, 0), valid, and 55 degrees off
/// the player's turn (measured 2026-11-23).
fn player_pose(pl: &Handle) -> Option<(V3, Q)> {
    let p = super::belt::m::<[f32; 4]>(pl, "GetWorldPosition", &[]).ok().map(f3)?;
    let q = super::belt::m::<[f32; 4]>(pl, "GetWorldOrientation", &[]).ok()?.map(f64::from);
    let ep = sp::native::<[f32; 4]>("VRPlayerEnginePos", &[]).filter(|e| e[3] > 0.5);
    let eq = sp::native::<[f32; 4]>("VRPlayerEngineRot", &[]).filter(|e| *e != [0.0; 4]);
    if let (Some(ep), Some(eq)) = (ep, eq) {
        let d = sub(f3(ep), p);
        if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < 0.25 {
            return Some((f3(ep), eq.map(f64::from)));
        }
    }
    Some((p, q))
}
/// The screen centred on c, its canvas right along r and up along u (world). The player's own takes it as its display's
/// local transform in the player's model space; a spawned one is placed in the world.
fn place(h: &Screen, pose: Option<(V3, Q)>, (c, r, u): (V3, V3, V3)) {
    if !h.own {
        sp::set_world(&h.entity, c, sp::quad_pose(r, u));
        return;
    }
    let Some((p, q)) = pose else { return };
    let back = super::belt::conj(q);
    let cm = super::belt::qrot(back, sub(c, p));
    let o = sp::quad_pose(super::belt::qrot(back, r), super::belt::qrot(back, u));
    let p4 = [cm[0] as f32, cm[1] as f32, cm[2] as f32, 1.0];
    let q4 = o.map(|v| v as f32);
    ink::call(&h.disp, "SetLocalPosition", &[Value::Ptr(p4.as_ptr().cast())]);
    ink::call(&h.disp, "SetLocalOrientation", &[Value::Ptr(q4.as_ptr().cast())]);
}
/// Shown and hidden by the opacity of what is drawn on it; the display stays on (see the top).
fn display(h: &mut Screen, on: bool) {
    if h.entity.is_null() || h.shown == on {
        return;
    }
    ink::opacity(&h.holder, if on { 1.0 } else { 0.0 });
    h.shown = on;
}
/// The engine glitches a world screen whose owner is neither a Device nor a Vehicle (the player is neither): its
/// value kept at 0.
fn unglitch(comp: &Handle) {
    // SAFETY: the world widget's Float property.
    if let Some(p) = unsafe { crate::script_call::property(comp.instance, "glitchValue") } {
        unsafe {
            if *(p as *const f32) != 0.0 {
                *(p as *mut f32) = 0.0;
            }
        }
    }
}
fn release(s: &mut Wrist) {
    if let Some(h) = s.screen.take() {
        if h.own {
            // the player's screen stays (its display too: switched on again it would start black); what is drawn goes
            ink::remove_all(&h.root);
        } else if let Some(id) = h.id {
            super::reload_core::despawn(id);
        }
    }
    (s.sig, s.showing) = (None, false);
}

// ---------------------------------------------------------------- the game's list on the screen
/// The game's "dialog" item, centred on the canvas, hidden until shown. The status line says what came of it.
fn build_frame(h: &mut Screen, own_failed: bool) -> String {
    ink::remove_all(&h.root);
    h.warm = k::rect(&h.root, 0.0, 0.0, 1.0, 1.0, k::BLACK, 1.0);
    h.holder = ink::canvas(&h.root, 0.0, 0.0, CW, CH);
    ink::opacity(&h.holder, 0.0);
    (h.shown, h.built) = (false, true);
    let ctrl = hub_controller();
    let rr = red4ext_abi::resource::resource_path(DIALOG_LIB);
    let w = if ctrl.is_null() {
        Handle::null()
    } else {
        rt::obj(&ctrl, "SpawnFromExternal", &[A::H(&h.holder), A::P((&rr as *const u64).cast()), A::Name(cname("dialog"))])
    };
    if w.is_null() {
        h.failed = true;
        let why = if ctrl.is_null() { "no interactions hub controller in the HUD" } else { "SpawnFromExternal gave nothing" };
        return format!("the game's dialog item could not be made ({why}): the game's list stays in front");
    }
    if let Some(a) = crate::script_call::enum_value("inkEAnchor", "Centered") {
        ink::call(&w, "SetAnchor", &[Value::U64(a as u64)]);
    }
    ink::v2(&w, "SetAnchorPoint", 0.5, 0.5);
    (h.game, h.waited) = (w, Some(0.0));
    let which = if h.own {
        "the player's own screen"
    } else if own_failed {
        "a spawned screen, the player's did not come ready"
    } else {
        "a spawned screen, the player carries none"
    };
    format!("the game's dialog item is on the wrist ({which}); waiting for its controller")
}
/// The list's laid-out size, and which call gave it: its desired size, the size its parent gives it, its own.
fn measure(w: &Handle) -> Option<([f64; 2], &'static str)> {
    let ok = |s: Option<[f32; 2]>| s.filter(|s| s[0] >= 1.0 && s[1] >= 1.0).map(|s| [f64::from(s[0]), f64::from(s[1])]);
    if let Some(s) = ok(ink::get::<[f32; 2]>(w, "GetDesiredSize", &[])) {
        return Some((s, "desired size"));
    }
    let parent = ink::child(w, "GetParentWidget", &[]);
    if let Some(s) = ok(ink::get::<[f32; 2]>(&parent, "GetChildSize", &[Value::Handle(w)])) {
        return Some((s, "parent's child size"));
    }
    ok(ink::get::<[f32; 2]>(w, "GetSize", &[])).map(|s| (s, "own size"))
}
/// The game's list at GAME_W wide, its height kept for the placement. False while it holds no hub yet.
fn fit_game(h: &mut Screen, panel_h: &mut f64, status: &mut String) -> bool {
    let w = h.game.clone();
    // only its authored selection canvas: no hub spawned yet
    if w.is_null() || children(&w) <= 1 {
        return false;
    }
    let Some((size, from)) = measure(&w) else {
        let sc = h.last_scale.unwrap_or(GAME_W / KNOWN_W);
        ink::v2(&w, "SetScale", sc, sc);
        *panel_h = h.last_h.unwrap_or(KNOWN_H * sc);
        return true;
    };
    let sc = (GAME_W / size[0]).clamp(0.2, 1.5);
    ink::v2(&w, "SetScale", sc, sc);
    *panel_h = size[1] * sc;
    (h.last_scale, h.last_h) = (Some(sc), Some(*panel_h));
    if h.size_from != from {
        h.size_from = from;
        *status = format!("the game's list is {:.0} x {:.0} (its {from}), fitted at {sc:.2}", size[0], size[1]);
    }
    true
}
/// How many answer rows the game's list holds (laid out or not).
fn count_rows(list: &Handle) -> usize {
    let main = CName::hashed(MAIN_VERT).0;
    (0..children(list))
        .map(|i| rt::obj(&child_at(list, i), "GetWidgetByPathName", &[A::Name(main)]))
        // a failed lookup returns the root
        .filter(|v| !v.is_null() && name_of(v) == main)
        .map(|v| children(&v))
        .sum()
}

// ---------------------------------------------------------------- where it hangs
/// The wrist (the arm solver's target) and the eyes in the world: by the engine's route (model space carried by the
/// player's pose), else through the render view.
fn wrist_and_eyes(left: bool, pose: Option<(V3, Q)>) -> Option<(V3, V3)> {
    let side = i32::from(left);
    if let Some((o, q)) = pose {
        let m = sp::native::<[f32; 4]>("VRHandRawModel", &[Value::Int32(side)]).filter(|m| m[3] > 0.5);
        let c = sp::native::<[f32; 4]>("VRCamModelPos", &[]).filter(|c| c[3] > 0.5);
        if let (Some(m), Some(c)) = (m, c) {
            return Some((add(o, super::belt::qrot(q, f3(m))), add(o, super::belt::qrot(q, f3(c)))));
        }
    }
    let w = sp::native::<[f32; 4]>("VRHandRawWorld", &[Value::Int32(side)]).filter(|p| p[3] > 0.5)?;
    Some((f3(w), sp::view_world()?.0))
}
/// Right along r, up along u, facing back along n: None for an n straight up or down.
fn upright(n: V3) -> Option<(V3, V3)> {
    let r = cross([0.0, 0.0, 1.0], n);
    if r[0] * r[0] + r[1] * r[1] + r[2] * r[2] < 1e-12 {
        return None;
    }
    let r = norm(r);
    Some((r, cross(n, r)))
}
/// The panel standing on `base` (its bottom edge), upright, facing the eyes.
fn facing(base: V3, eyes: V3, panel_h: f64) -> Option<(V3, V3, V3)> {
    let (r, u) = upright(norm(sub(eyes, base)))?;
    Some((add(base, mul(u, panel_h / 2.0 / PX)), r, u))
}
/// The panel standing over the wrist, its bottom edge LIFT over it, INWARD toward the body's middle (the viewer's right
/// from the left wrist).
fn frame(left: bool, pose: Option<(V3, Q)>, panel_h: f64) -> Option<(V3, V3, V3)> {
    let (wrist, eyes) = wrist_and_eyes(left, pose)?;
    let base = add(wrist, [0.0, 0.0, LIFT]);
    let (r, _) = upright(norm(sub(eyes, base)))?;
    facing(add(base, mul(r, if left { -INWARD } else { INWARD })), eyes, panel_h)
}
fn eyes(pose: Option<(V3, Q)>) -> Option<V3> {
    if let Some((o, q)) = pose {
        if let Some(c) = sp::native::<[f32; 4]>("VRCamModelPos", &[]).filter(|c| c[3] > 0.5) {
            return Some(add(o, super::belt::qrot(q, f3(c))));
        }
    }
    Some(sp::view_world()?.0)
}
enum Dash {
    At(Option<(V3, V3, V3)>),
    NoSlot,
    Behind,
}
/// IN A CAR'S FRONT SEATS the panel stands on the dashboard's centre, where the radio is, for the right hand (the user's
/// choice, 2026-11-20): on the car's centre line, level with its steering wheel's hub (the car's steering_wheel slot)
/// and as far ahead: 15 cm further on it was out of the hand's reach (user, 2026-11-23). The eyes more than FRONT_ROW
/// behind the hub: a seat behind.
fn dash_frame(vehicle: &Handle, pose: Option<(V3, Q)>, panel_h: f64) -> Dash {
    use super::belt::WorldTransform;
    let slots = sp::find_comp(vehicle, "vehicle_slots");
    let mut wt = WorldTransform([0; 8]);
    let found = !slots.is_null()
        && super::belt::m::<bool>(&slots, "GetSlotTransform", &[sp::cn("steering_wheel"), Value::Out((&mut wt as *mut WorldTransform).cast())]) == Ok(true);
    let vp = super::belt::m::<[f32; 4]>(vehicle, "GetWorldPosition", &[]).ok().map(f3);
    let vq = super::belt::m::<[f32; 4]>(vehicle, "GetWorldOrientation", &[]).ok().map(|q| q.map(f64::from));
    let (true, Some(vp), Some(vq)) = (found, vp, vq) else { return Dash::NoSlot };
    let Some(eyes) = eyes(pose) else { return Dash::At(None) };
    let wp = [0, 1, 2].map(|i| f64::from(wt.0[i] as i32) / 131072.0);
    let back = super::belt::conj(vq);
    let hub = super::belt::qrot(back, sub(wp, vp));
    if super::belt::qrot(back, sub(eyes, vp))[1] < hub[1] - FRONT_ROW {
        return Dash::Behind;
    }
    Dash::At(facing(add(vp, super::belt::qrot(vq, [0.0, hub[1], hub[2]])), eyes, panel_h))
}
/// Where the panel stands now: the dashboard in a car's front seats, else the wrist; told once per change.
fn anchor(s: &mut Wrist, left: bool, pose: Option<(V3, Q)>) -> Option<(V3, V3, V3)> {
    let (at, name) = if s.car {
        match dash_frame(&s.vehicle, pose, s.panel_h) {
            Dash::At(f) => (f, "the car's dashboard"),
            Dash::NoSlot => (None, "none (the car has no wheel slot): the game's list in front"),
            Dash::Behind => (frame(left, pose, s.panel_h), "the wrist (a seat behind)"),
        }
    } else {
        (frame(left, pose, s.panel_h), "the wrist")
    };
    s.on_dash = name == "the car's dashboard";
    if s.spot_told != name {
        s.spot_told = name;
        note(&format!("the panel's place: {name}"));
    }
    at
}
/// HEAD_BACK behind the eyes along the view's heading, facing away from them: no field of view reaches there.
fn behind_head() -> Option<(V3, V3, V3)> {
    let (p, q) = sp::view_world()?;
    let f = super::belt::qrot(q, [0.0, 1.0, 0.0]);
    let (r, u) = upright(mul(f, -1.0))?;
    Some((add(p, mul(f, -HEAD_BACK)), r, u))
}

// ---------------------------------------------------------------- the game's list in front
/// Its root "hubVert" under the interactions hub (the game shows and hides it by its visibility, never its opacity).
fn original_list(o: &mut Original, time: f64) -> Handle {
    if !o.list.is_null() && !ink::child(&o.list, "GetParentWidget", &[]).is_null() {
        return o.list.clone();
    }
    o.list = Handle::null();
    if o.looked_at.is_some_and(|t| time - t < 1.0) {
        return Handle::null();
    }
    o.looked_at = Some(time);
    fn walk(x: &Handle, depth: u32) -> Option<Handle> {
        if x.is_null() || depth > 14 {
            return None;
        }
        if name_of(x) == CName::hashed("hubVert").0 {
            return Some(x.clone());
        }
        if ink::get::<bool>(x, "IsA", &[sp::cn("inkCompoundWidget")]) != Some(true) {
            return None;
        }
        (0..children(x)).find_map(|i| walk(&child_at(x, i), depth + 1))
    }
    let ctrl = hub_controller();
    o.list = walk(&ink::child(&ctrl, "GetRootWidget", &[]), 0).unwrap_or_else(Handle::null);
    o.list.clone()
}
fn hide_original(o: &mut Original, hide: bool, time: f64) {
    if !hide && !o.hidden {
        return;
    }
    let w = original_list(o, time);
    if w.is_null() {
        return;
    }
    let want = if hide { 0.0 } else { 1.0 };
    if (ink::get::<f32>(&w, "GetOpacity", &[]).map_or(1.0, f64::from) - want).abs() > 0.01 {
        ink::opacity(&w, want);
    }
    if hide != o.hidden {
        o.hidden = hide;
        note(if hide { "the game's own list in front: hidden" } else { "the game's own list in front: shown again" });
    }
}

// ---------------------------------------------------------------- picking an answer by hand
/// The hand that picks: 2 right, 1 left. The left one with left-handed controls, but not on the dashboard.
fn pick_hand(left: bool, on_dash: bool) -> usize {
    if left && !on_dash {
        1
    } else {
        2
    }
}
fn action(name: &str) {
    rt::global_call("VRInteractionAction", &[A::Name(cname(name))]);
}
fn click(hand: usize) {
    sp::native::<()>("VRHapticEvent", &[Value::Int32(HAPTIC_CLICK), Value::Int32(hand as i32)]);
    let f = sp::Str::new("CyberpunkVRPort_Menu/sounds/click.wav");
    sp::native::<bool>("VRMenuPlayWav", &[f.v(), Value::Float(super::menu_data::effects_volume() as f32)]);
}
/// A widget's scale times every scale above it.
fn scale_chain(w: &Handle) -> [f64; 2] {
    let (mut s, mut a) = ([1.0, 1.0], w.clone());
    for _ in 0..32 {
        let Some(sc) = (!a.is_null()).then(|| ink::get::<[f32; 2]>(&a, "GetScale", &[])).flatten() else { break };
        s = [s[0] * f64::from(sc[0]), s[1] * f64::from(sc[1])];
        a = ink::child(&a, "GetParentWidget", &[]);
    }
    s
}
/// A row's box on the canvas: its place and the size its parent gives it, times the scales above it.
fn row_box(w: &Handle, parent: &Handle, above: [f64; 2]) -> Option<[f64; 4]> {
    let size = ink::get::<[f32; 2]>(parent, "GetChildSize", &[Value::Handle(w)])?;
    let own = ink::get::<[f32; 2]>(w, "GetScale", &[])?;
    let f = crate::script_call::static_function("WidgetUtils", "LocalToGlobal")?;
    // SAFETY: the scripted static with the widget held.
    let p = unsafe { crate::script_call::invoke::<[f32; 2]>(core::ptr::null_mut(), f, &[Value::Handle(w)]) }?;
    let (sx, sy) = (above[0] * f64::from(own[0]), above[1] * f64::from(own[1]));
    (size[0] > 0.0 && size[1] > 0.0).then(|| [f64::from(p[0]), f64::from(p[1]), f64::from(size[0]) * sx, f64::from(size[1]) * sy])
}
/// The game's answers on the wrist.
fn answer_rows(list: &Handle) -> Vec<Row> {
    let main = CName::hashed(MAIN_VERT).0;
    let mut out = Vec::new();
    let mut hub = 0;
    for i in 0..children(list) {
        let vert = rt::obj(&child_at(list, i), "GetWidgetByPathName", &[A::Name(main)]);
        // a failed lookup returns the root
        if vert.is_null() || name_of(&vert) != main {
            continue;
        }
        let above = scale_chain(&vert);
        for index in 0..children(&vert) {
            if let Some(b) = row_box(&child_at(&vert, index), &vert, above) {
                out.push(Row { hub, index, b });
            }
        }
        hub += 1;
    }
    out
}
fn cursor(h: &mut Screen, at: Option<(f64, f64)>) {
    if h.cursor.is_null() {
        if at.is_none() {
            return;
        }
        h.cursor = k::rect(&h.holder, 0.0, 0.0, 16.0, 16.0, k::CYAN, 0.0);
    }
    if let Some((x, y)) = at {
        ink::move_to(&h.cursor, x - 8.0, y - 8.0);
    }
    ink::opacity(&h.cursor, if at.is_some() { 0.9 } else { 0.0 });
}
/// One frame of the picking hand on the panel at (centre, right, up). Never within DEAD of the answers appearing or
/// changing, never twice within COOLDOWN, never on an unavailable answer, never with a weapon in the picking hand.
fn pick(s: &mut Wrist, pl: &Handle, left: bool, (c, r, u): (V3, V3, V3)) {
    let hand = pick_hand(left, s.on_dash);
    let (Some(h), Some(data)) = (s.screen.as_mut(), s.data.as_ref()) else { return };
    let t = &mut s.pick;
    let slot = if hand == 2 { "AttachmentSlots.WeaponRight" } else { "AttachmentSlots.WeaponLeft" };
    if !super::belt::in_slot(pl, slot).is_null() {
        cursor(h, None);
        (t.target, t.armed) = (None, false);
        return;
    }
    sp::native::<()>("SetVRDiagCapture", &[Value::Int32(1)]);
    let v = |a: V3, w: f32| [a[0] as f32, a[1] as f32, a[2] as f32, w];
    let vs = [v(c, 1.0), v(r, 0.0), v(u, 0.0), [(CW / PX) as f32, (CH / PX) as f32, 0.0, 0.0]];
    let out = sp::native_v4s("VRMenuPointer", &vs.each_ref().map(|x| Value::Ptr(x.as_ptr().cast())));
    if out.len() < 8 {
        cursor(h, None);
        return;
    }
    // its fingertip within HOVER (uv, distance in front, valid), else its beam
    let (tip, ray) = (out[(hand - 1) * 4], out[(hand - 1) * 4 + 1]);
    let (tip_on, tz) = (tip[3] > 0.5, f64::from(tip[2]));
    let at = if tip_on && tz < HOVER && tz > THROUGH {
        Some((f64::from(tip[0]) * CW, f64::from(tip[1]) * CH))
    } else if ray[3] > 0.5 {
        Some((f64::from(ray[0]) * CW, f64::from(ray[1]) * CH))
    } else {
        None
    };
    let rows = if at.is_some() { answer_rows(&h.game) } else { Vec::new() };
    let row = at.and_then(|(x, y)| rows.iter().find(|w| x >= w.b[0] && x < w.b[0] + w.b[2] && y >= w.b[1] && y < w.b[1] + w.b[3]).copied());
    cursor(h, at.filter(|_| row.is_some()));
    // only the active hub's answers, and not one the game shows unavailable
    let row = row.filter(|w| data.ids.get(w.hub) == Some(&data.active) && data.inactive.get(w.hub).and_then(|v| v.get(w.index)) == Some(&false));
    let Some(selected) = board_int("SelectedIndex") else { return };
    // the highlight onto the pointed answer, a step at a time
    t.target = row.map(|w| w.index as i64);
    match t.target {
        Some(target) if target != selected => {
            let unanswered = t.pending.is_some_and(|(from, at)| from == selected && s.time - at < STEP_LOST);
            if !unanswered && t.step_at.is_none_or(|at| s.time - at >= STEP_WAIT) {
                action(if selected > target { "ChoiceScrollUp" } else { "ChoiceScrollDown" });
                (t.pending, t.step_at) = (Some((selected, s.time)), Some(s.time));
            }
        }
        _ => t.pending = None,
    }
    // the fingertip pushed into the highlighted answer takes it; pushed into another one it only moves the highlight
    // there, and has to come back out past ARM before a push takes anything
    if !tip_on || tz >= ARM || tz <= THROUGH {
        t.armed = tip_on && tz >= ARM;
    } else if tz < PRESS {
        if t.armed && t.target == Some(selected) && s.time - s.shown_at >= DEAD && t.applied_at.is_none_or(|at| s.time - at >= COOLDOWN) {
            t.applied_at = Some(s.time);
            action("ChoiceApply");
            click(hand);
            note(&format!("answer {selected} taken by the fingertip"));
        }
        t.armed = false;
    }
}

/// The verbose state line (see the top).
fn diag(s: &Wrist, menu_open: bool, warmed: bool, left: bool, pose: Option<(V3, Q)>) {
    let rows = s.data.as_ref().map_or(0, |d| d.rows.iter().sum::<usize>());
    let hubs = s.data.as_ref().map_or(0, |d| d.rows.len());
    let screen = match s.screen.as_ref() {
        None => format!("none (tries {}, own failed {}, the HUD's hub controller found {})", s.tries, s.own_failed, !hub_controller().is_null()),
        Some(h) => format!(
            "{} (component {}, canvas {}, built {}, canvas written {}, display on {}, warmed {warmed}, {:.1} s old), the game's list {} with {} child(ren) and {} of {rows} row(s), waited {:?}, failed {}, shown {}",
            if h.own { "the player's own" } else { "spawned" },
            !h.comp.is_null(),
            !h.root.is_null(),
            h.built,
            h.gpu,
            h.display_on,
            s.time - h.at,
            if h.game.is_null() { "absent" } else { "made" },
            children(&h.game),
            count_rows(&h.game),
            h.waited,
            h.failed,
            h.shown
        ),
    };
    let wrist = match wrist_and_eyes(left, pose) {
        Some((w, e)) => {
            let d = sub(e, w);
            format!("the wrist {:.2} m from the eyes", (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt())
        }
        None => "no wrist".into(),
    };
    let front = if s.original.list.is_null() { "not found" } else if s.original.hidden { "found, hidden" } else { "found, shown" };
    note(&format!(
        "state: {hubs} hub(s) {rows} row(s); menu open {menu_open}, in a vehicle {} (a car {}); screen {screen}; {wrist}; the list in front {front}; the hands: kept apart {}, meeting {}, the right one meets the body {}, the left one {}",
        !s.vehicle.is_null(),
        s.car,
        cvr_rig::vrik::physhands::kept_apart::kept(),
        cvr_rig::vrik::physhands::body::HANDS_MEET_SHOWN.load(core::sync::atomic::Ordering::Relaxed),
        cvr_rig::vrik::physhands::body::SELF_ON_SHOWN[1].load(core::sync::atomic::Ordering::Relaxed),
        cvr_rig::vrik::physhands::body::SELF_ON_SHOWN[0].load(core::sync::atomic::Ordering::Relaxed)
    ));
}

// ---------------------------------------------------------------- the frame
fn tick(s: &mut Wrist, dt: f64, menu_open: bool) {
    if !s.status.is_empty() && s.status != s.status_told && verbose() {
        note(&s.status);
        s.status_told = s.status.clone();
    }
    let pl = player();
    let left = sp::native::<bool>("VRLeftHanded", &[]) == Some(true);
    if s.poll_at.is_none_or(|t| s.time - t >= POLL) {
        s.poll_at = Some(s.time);
        s.data = read_hubs();
        s.vehicle = super::menu_data::mounted();
        s.car = ink::get::<bool>(&s.vehicle, "IsA", &[sp::cn("vehicleCarBaseObject")]) == Some(true);
    }
    // F10 > HUD "Dialogue choices on the left wrist" (xr_dialog_wrist): off, the game's list in front as before
    if cvr_settings::fork_controls::current().dialog_wrist == 0 {
        if s.screen.is_some() {
            hide_original(&mut s.original, false, s.time);
            release(s);
            note("switched off in F10: the game's list in front");
        }
        s.tries = 0;
        return;
    }
    let away = menu_open || (!s.vehicle.is_null() && !s.car);
    let pose = player_pose(&pl);
    // Made only once the HUD has its interactions hub (the game's list is spawned through it), and made at the wrist,
    // its display off: made out of sight, the engine never gave it its canvas (2026-11-22).
    if s.screen.is_none() && s.tries < TRIES && !hub_controller().is_null() {
        s.screen = (!s.own_failed).then(|| own_screen(&pl, s.time)).flatten().or_else(|| {
            let at = frame(left, pose, s.panel_h).or_else(|| sp::view_world().map(|(p, q)| (add(p, [0.0, 0.0, -1.0]), super::belt::qrot(q, [1.0, 0.0, 0.0]), [0.0, 0.0, 1.0])))?;
            let id = super::reload_core::spawn_at(ENT, at.0, sp::quad_pose(at.1, at.2))?;
            Some(Screen { id: Some(id), at: s.time, ..Default::default() })
        });
    }
    // A screen that does not come ready in READY_WAIT, or that the game took away, is made again, TRIES at most; the
    // player's own once only, a spawned one after it.
    let mut lost = None;
    if let Some(h) = s.screen.as_mut() {
        if !h.display_on && s.time - h.at >= READY_WAIT {
            s.tries += 1;
            if h.own {
                (s.own_failed, s.tries) = (true, 0);
            }
            lost = Some(format!(
                "the wrist's screen ({}) did not come ready in {READY_WAIT:.0} s (found {}, drawn on {}): {}",
                if h.own { "the player's" } else { "spawned" },
                !h.entity.is_null(),
                h.built,
                if s.tries < TRIES { "made again" } else { "given up, the game's list in front" }
            ));
        } else if h.display_on && s.time - h.checked_at >= 1.0 {
            h.checked_at = s.time;
            // the player's screen as the player has it now: ours has the list on it, a new player's nothing yet
            let alive = if h.own { own_screen(&pl, s.time).is_some_and(|n| children(&n.root) > 0) } else { !sp::find_entity(h.id).is_null() };
            if !alive {
                lost = Some("the game took the wrist's screen away (a load?): it is made again".to_string());
            }
        }
    }
    if let Some(why) = lost {
        note(&why);
        hide_original(&mut s.original, false, s.time);
        release(s);
    }
    if let Some(h) = s.screen.as_mut() {
        if resolve(h) {
            if !h.built {
                s.status = build_frame(h, s.own_failed);
            }
            if h.own {
                unglitch(&h.comp);
            }
            if !h.gpu {
                h.gpu = sp::native::<bool>("VRMenuSurfaceReady", &[Value::Handle(&h.comp), Value::Handle(&h.root)]) == Some(true);
            }
            // its canvas given, it goes out of sight (below), and its display goes on there once the move has reached
            // the screen; back at the wrist WARM_UP after
            if h.gpu && !h.display_on && s.time - *h.hide_at.get_or_insert(s.time) >= MOVE_WAIT {
                super::belt::toggle(&h.disp, true);
                if !h.warm.is_null() {
                    ink::call(&h.root, "RemoveChild", &[Value::Handle(&h.warm)]);
                    h.warm = Handle::null();
                }
                (h.display_on, h.warm_at, s.tries) = (true, s.time, 0);
                note(&format!("the wrist's screen is on, out of sight, {:.1} s after it was made, for {WARM_UP:.1} s before its first use", s.time - h.at));
            }
        }
    }
    let warmed = s.screen.as_ref().is_some_and(|h| h.built && h.display_on && s.time - h.warm_at >= WARM_UP);
    let failed = s.screen.as_ref().is_some_and(|h| h.failed);
    let want = s.data.as_ref().is_some_and(|d| !d.rows.is_empty()) && !away && !failed;
    if verbose() && s.data.as_ref().is_some_and(|d| !d.rows.is_empty()) && s.diag_at.is_none_or(|t| s.time - t >= 2.0) {
        s.diag_at = Some(s.time);
        diag(s, menu_open, warmed, left, pose);
    }

    if !want || !warmed {
        if s.showing {
            note("hidden");
            s.showing = false;
        }
        // at the wrist until its canvas is given, behind the head while its display warms up, then at the wrist (the
        // dashboard in a car) for good, its content transparent until a dialogue
        let at = if s.screen.as_ref().is_some_and(|h| h.gpu) && !warmed {
            behind_head()
        } else if warmed {
            anchor(s, left, pose)
        } else {
            frame(left, pose, s.panel_h)
        };
        (s.pick.target, s.pick.pending, s.pick.armed) = (None, None, false);
        let placed = warmed && at.is_some();
        if let Some(h) = s.screen.as_mut() {
            (h.ready_at, h.unready) = (None, 0.0);
            display(h, false);
            if let Some(at) = at {
                place(h, pose, at);
            }
            if warmed && !h.at_wrist {
                h.at_wrist = true;
                note("the wrist's screen is warmed up: it stays at the wrist from now on");
            }
        }
        // with the wrist ready to show them the list in front stays hidden before any answers come, so that they
        // appear on the wrist only (user, 2026-11-23); it shows where the wrist cannot
        hide_original(&mut s.original, warmed && placed && !away && !failed, s.time);
        return;
    }
    let at = anchor(s, left, pose);
    let Some(h) = s.screen.as_mut() else { return };
    if let Some(at) = at {
        place(h, pose, at);
    }
    let Some(data) = s.data.as_ref() else { return };
    if s.sig.as_deref() != Some(data.sig.as_str()) {
        (s.sig, s.shown_at) = (Some(data.sig.clone()), s.time);
        note(&format!("answers: {} hub(s), {} row(s)", data.rows.len(), data.rows.iter().sum::<usize>()));
    }
    if let Some(waited) = h.waited {
        if children(&h.game) > 1 {
            h.waited = None;
            s.status = "the game's own dialogue list runs on the wrist (its controller is alive)".into();
        } else if waited + dt < GAME_WAIT {
            h.waited = Some(waited + dt);
            return;
        } else {
            h.failed = true;
            s.status = format!("the dialog item's controller did not come alive in {GAME_WAIT} s: the game's list stays in front");
            return;
        }
    }
    let fitted = fit_game(h, &mut s.panel_h, &mut s.status);
    // THE GAME'S ROWS ALL THERE before it shows: at each line the game makes its hubs anew, the hub at once and its
    // answers a frame or two after. Held ROWS_SETTLE once they are; past ROWS_MOST shown however they are.
    let mut ready = true;
    if !s.showing {
        let all = count_rows(&h.game) >= data.rows.iter().sum::<usize>();
        h.ready_at = if all { Some(h.ready_at.unwrap_or(s.time)) } else { None };
        h.unready += dt;
        ready = h.ready_at.is_some_and(|t| s.time - t >= ROWS_SETTLE) || h.unready >= ROWS_MOST;
        if ready && !all {
            s.status = format!("the game's rows were not all there after {ROWS_MOST} s: shown anyway");
        }
    }
    let Some(at) = at else {
        display(h, false);
        hide_original(&mut s.original, false, s.time);
        return;
    };
    display(h, fitted && ready);
    if !(fitted && ready) {
        return;
    }
    if !s.showing {
        (s.showing, s.shown_at) = (true, s.time);
        note(&format!("shown at ({:.2}, {:.2}, {:.2}), {:.2} s after the answers came", at.0[0], at.0[1], at.0[2], h.unready));
        (h.ready_at, h.unready) = (None, 0.0);
    }
    hide_original(&mut s.original, true, s.time);
    cvr_rig::vrik::physhands::kept_apart::keep(APART_MS);
    {
        use core::sync::atomic::Ordering::Relaxed;
        use cvr_rig::vrik::physhands::body::{HANDS_MEET_SHOWN, SELF_ON_SHOWN};
        let hands = [HANDS_MEET_SHOWN.load(Relaxed), SELF_ON_SHOWN[1].load(Relaxed), SELF_ON_SHOWN[0].load(Relaxed)];
        if s.hands_told != Some(hands) {
            s.hands_told = Some(hands);
            note(&format!("the hands while the answers show: meeting {}, the right one meets the body {}, the left one {}", hands[0], hands[1], hands[2]));
        }
    }
    pick(s, &pl, left, at);
}

/// The frame, after the VR menu's and the wheel's, with the menu's state.
pub(super) fn update(dt: f64, menu_open: bool) {
    let mut g = WRIST.lock().unwrap_or_else(|p| p.into_inner());
    let s = g.get_or_insert_with(Wrist::default);
    s.time += dt;
    if player().is_null() {
        if s.screen.is_some() {
            (s.screen, s.sig, s.showing) = (None, None, false);
        }
        (s.tries, s.own_failed) = (0, false);
        return;
    }
    tick(s, dt, menu_open);
}
/// Every game handle dropped before world teardown.
pub(in crate::mechanics) fn detach() {
    let old = WRIST.lock().unwrap_or_else(|p| p.into_inner()).take();
    drop(old);
}
/// The game quitting: the list in front given back, a spawned screen taken away.
pub(super) fn release_all() {
    let mut g = WRIST.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(s) = g.as_mut() {
        hide_original(&mut s.original, false, s.time);
        release(s);
    }
}
