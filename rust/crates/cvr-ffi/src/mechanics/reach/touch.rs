//! THE HAND DOES WHAT X DOES (the fork's). With nothing to take in reach, the game's look-at ray leaves a free hand along its
//! fingers (cvr_input::pointing), so what it offers is what the hand points at. On what it offers:
//!   - a DEVICE, a door or a switch, is pressed by a hand laid on it, no grip (cvr_input::laid_on); not one with a touch screen,
//!     which the fingertip works (world_touch.rs);
//!   - a vehicle, and whatever else is neither loot nor a person, by the grip closed on it, held as long as the grip. The
//!     player's own car is left to its doors, which the hands swing (vehicle_hands.rs).
//! The game decides what is offered, the hand only when X is pressed.
use super::*;
use cvr_input::laid_on::LaidOn;
use cvr_input::pointing::Pointing;

extern "C" {
    fn cvr_cpp_verbose_log() -> i32;
}

/// The palm to the thing: to press a device, to take the rest by the grip, and how much further lets it go.
const ON_DEVICE: f64 = 0.15;
const ON_OTHER: f64 = 0.45;
const OFF: f64 = 1.16;
/// The palm is this much before the surface it lies on.
const PALM_BEFORE: f64 = 0.06;
/// The look-at ray's landing point further than this from the thing's origin is another thing's.
const ITS_OWN: f64 = 3.0;
/// Each hand's own surface: a ray along its fingers from behind the palm, kept through a miss, counted near the landing point.
const RAY_BACK: f64 = 0.10;
const RAY: f64 = 0.60;
const KEPT: f64 = 0.30;
const BESIDE_IT: f64 = 0.60;
/// A hand this far from where it pressed a device has left it.
const LEFT_IT: f64 = 0.40;
/// The grip presses once it has been closed for this long with nothing else taken by it (the gun's support, a magazine), and
/// on through a look-at that misses.
const GRIP_AFTER: f64 = 0.08;
const GRIP_THROUGH: f64 = 0.35;
/// The way the fingers point, in the palm's frame.
const FINGERS: [V3; 2] = [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]];
/// What a ray from the hand meets.
const GROUPS: [&str; 6] = ["Static", "World", "Device", "Interaction", "PlayerBlocker", "Dynamic"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum By {
    Nothing,
    Touch,
    Grip,
}
struct Pressed {
    hand: usize,
    device: Handle,
    /// The palm from the device's origin as it was laid on.
    from: V3,
}
struct Gripped {
    hand: usize,
    id: u64,
    since: f64,
    seen: f64,
    told: bool,
}
#[derive(Default)]
pub(super) struct Touch {
    pointing: Pointing,
    /// The ray left a hand last frame, and the game offered what it met: a palm facing a device elsewhere does not take over.
    ray: bool,
    pub(super) found: bool,
    /// What works the thing looked at, by its id.
    by: Option<(u64, By)>,
    /// The hands on it.
    pub(super) on: [bool; 2],
    surface: [Option<(V3, f64)>; 2],
    group: usize,
    laid: LaidOn,
    pressed: Option<Pressed>,
    gripped: Option<Gripped>,
}
impl Touch {
    /// This hand is pressing by its grip, or (asked by a pull from afar) on a thing its grip would press.
    pub(super) fn busy(&self, hand: usize, near_pickup: bool) -> bool {
        self.gripped.as_ref().is_some_and(|g| g.hand == hand) || (!near_pickup && self.on[hand - 1])
    }
}

pub(super) fn enabled() -> bool {
    cvr_settings::fork_controls::current().hand_interact != 0
}
fn origin(o: &Handle) -> Option<V3> {
    m::<[f32; 4]>(o, "GetWorldPosition", &[]).ok().map(v3_of)
}
fn play(event: i32, hand: usize) {
    // SAFETY: the haptics' event queue.
    unsafe { cvr_rig::vrik::haptics::cvr_haptics_play(event, if hand == 2 { 2 } else { 1 }) };
}
fn tell(hand: usize, o: &Handle, how: &str) {
    // SAFETY: the F10 switch.
    if unsafe { cvr_cpp_verbose_log() } != 0 {
        let class = super::super::belt::class_name(o);
        log!("[VRReach] {} hand {how} {class}\n", if hand == 2 { "right" } else { "left" });
    }
}
fn worked_by(o: &Handle) -> By {
    if is_a(o, "gameItemDropObject") || is_a(o, "gameItemObject") || is_a(o, "gameLootContainerBase") || is_a(o, "gamePuppet") {
        By::Nothing
    } else if is_a(o, "Device") {
        By::Touch
    } else if is_a(o, "vehicleCarBaseObject") && m::<bool>(o, "IsPlayerVehicle", &[]).unwrap_or(false) {
        By::Nothing
    } else {
        By::Grip
    }
}
fn offered(pl: &Handle, looked: &Handle) -> bool {
    let manager = super::super::game_system("GetInteractionManager");
    (!manager.is_null() && m::<bool>(&manager, "IsInteractionLookAtTarget", &[Value::Handle(pl), Value::Handle(looked)]).unwrap_or(false)) || choice_hub_up()
}
/// Where the look-at ray met it.
fn landing(pl: &Handle, at: V3) -> Option<V3> {
    let targeting = super::super::game_system("GetTargetingSystem");
    if targeting.is_null() {
        return None;
    }
    let p = v3_of(m::<[f32; 4]>(&targeting, "GetLookAtPosition", &[Value::Handle(pl), Value::Bool(false), Value::Bool(false)]).ok()?);
    (p != [0.0; 3] && len(sub(p, at)) <= ITS_OWN).then_some(p)
}
/// The surface a hand's fingers point at, close by.
fn own_surface(w: &mut World, hand: usize) -> Option<V3> {
    let (palm, along) = w.hands[hand - 1].fingers?;
    let queries = super::super::game_system("GetSpatialQueriesSystem");
    if !queries.is_null() {
        let (from, to) = (sub(palm, mul(along, RAY_BACK)), add(palm, mul(along, RAY)));
        for k in 0..GROUPS.len() {
            // the group that answered last is asked first
            let group = (w.touch.group + k) % GROUPS.len();
            let hit = super::super::view::raycast(queries.instance, "SyncRaycastByCollisionGroup", from, to, GROUPS[group], &[Value::Bool(false), Value::Bool(false)]);
            if let Ok(Some(hit)) = hit {
                w.touch.group = group;
                w.touch.surface[hand - 1] = Some((hit, w.time));
                return Some(hit);
            }
        }
    }
    w.touch.surface[hand - 1].filter(|(_, at)| w.time - at < KEPT).map(|(p, _)| p)
}
/// The hand is on the thing: the palm near its origin, near where the ray met it, or near the surface under its fingers.
fn on_it(w: &mut World, hand: usize, at: V3, landing: Option<V3>, within: f64) -> bool {
    let Some(palm) = w.hands[hand - 1].pos else { return false };
    let within = if w.touch.on[hand - 1] { within * OFF } else { within };
    if len(sub(palm, at)) <= within {
        return true;
    }
    let near = |p: V3| len(sub(palm, p)) - PALM_BEFORE <= within;
    if landing.is_some_and(near) {
        return true;
    }
    own_surface(w, hand).is_some_and(|p| near(p) && len(sub(p, landing.unwrap_or(at))) <= BESIDE_IT)
}

/// Each frame with the hands free: what the game looks at, pressed by the hand on it.
pub(super) fn frame(w: &mut World, pl: &Handle, looked: &Handle, dt: f64) {
    let ray = core::mem::take(&mut w.touch.ray);
    w.touch.found = false;
    let free = w.hands.iter().any(|h| !h.busy && h.pos.is_some());
    let id = if enabled() && free && !looked.is_null() { entity_id(looked).ok() } else { None };
    let by = match (id, w.touch.by) {
        (None, _) => By::Nothing,
        (Some(id), Some((was, by))) if was == id => by,
        (Some(id), _) => {
            let by = worked_by(looked);
            w.touch.by = Some((id, by));
            by
        }
    };
    let at = if by != By::Nothing && offered(pl, looked) { origin(looked) } else { None };
    w.touch.found = ray && at.is_some();
    let was_on = w.touch.on;
    let mut on = [false; 2];
    if let Some(at) = at {
        let landing = landing(pl, at);
        for hand in 1..=2 {
            // a hand with a gun presses a switch; only a free one takes by the grip
            let taken = if by == By::Touch { cvr_rig::vrik::reach::hand_holds(hand as i32 - 1) } else { w.hands[hand - 1].busy };
            on[hand - 1] = !taken && on_it(w, hand, at, landing, if by == By::Touch { ON_DEVICE } else { ON_OTHER });
        }
        if by == By::Touch && on != [false; 2] && super::super::world_touch::has_screen(looked) {
            on = [false; 2];
        }
    }
    w.touch.on = on;
    press_device(w, looked, at.filter(|_| by == By::Touch), dt);
    press_by_grip(w, looked, id.filter(|_| at.is_some() && by == By::Grip), was_on);
}
fn press_device(w: &mut World, looked: &Handle, at: Option<V3>, dt: f64) {
    if let Some(p) = &w.touch.pressed {
        let left = match (w.hands[p.hand - 1].pos, origin(&p.device)) {
            (Some(palm), Some(o)) if alive(&p.device) => len(sub(sub(palm, o), p.from)) > LEFT_IT,
            (_, o) => o.is_none() || !alive(&p.device),
        };
        if left {
            w.touch.laid = LaidOn::NEW;
        }
    }
    let hand = at.and_then(|_| (1..=2).find(|h| w.touch.on[h - 1]));
    let was = w.touch.laid.on();
    let press = w.touch.laid.step(at.is_some(), hand.is_some(), dt as f32);
    if !w.touch.laid.on() {
        w.touch.pressed = None;
    } else if let (false, Some(hand), Some(at)) = (was, hand, at) {
        let from = sub(w.hands[hand - 1].pos.unwrap_or(at), at);
        w.touch.pressed = Some(Pressed { hand, device: looked.clone(), from });
        play(24, hand);
        tell(hand, looked, "laid on");
    }
    if press {
        use_(w);
    }
}
fn press_by_grip(w: &mut World, looked: &Handle, id: Option<u64>, was_on: [bool; 2]) {
    let time = w.time;
    if let (Some(id), None) = (id, &w.touch.gripped) {
        for hand in 1..=2 {
            let hd = &w.hands[hand - 1];
            if !w.touch.on[hand - 1] {
                continue;
            }
            if !was_on[hand - 1] {
                play(23, hand);
            }
            if hd.grip && !hd.grip_prev && !super::super::hand_collision::can_grab_near(hand - 1) {
                w.touch.gripped = Some(Gripped { hand, id, since: time, seen: time, told: false });
                break;
            }
        }
    }
    let Some(mut g) = w.touch.gripped.take() else { return };
    if id == Some(g.id) {
        g.seen = time;
    }
    if !w.hands[g.hand - 1].grip || cvr_rig::vrik::reach::hand_took(g.hand as i32 - 1) || time - g.seen > GRIP_THROUGH {
        return;
    }
    if time - g.since >= GRIP_AFTER {
        if !g.told {
            g.told = true;
            play(24, g.hand);
            tell(g.hand, looked, "gripped");
        }
        use_(w);
    }
    w.touch.gripped = Some(g);
}

/// Nothing chosen by the hands: the look-at ray leaves the one that points.
pub(super) fn point(w: &mut World, looked: &Handle, dt: f64) {
    if !enabled() {
        return;
    }
    let free = [0, 1].map(|k| !w.hands[k].busy && w.hands[k].fingers.is_some());
    let Some((palm, along)) = w.touch.pointing.step(free, !looked.is_null(), dt as f32).and_then(|k| w.hands[k].fingers) else { return };
    cvr_rig::vrik::reach::set_hand_ray(palm.map(|v| v as f32), along.map(|v| v as f32));
    w.touch.ray = true;
}
/// The way a hand's fingers point in the world, its palm's rotation `r` and the player's.
pub(super) fn fingers(hand: usize, player: Q, r: Q) -> V3 {
    qrot(player, qrot(r, FINGERS[hand - 1]))
}
