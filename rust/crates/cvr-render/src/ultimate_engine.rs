//! THE ENGINE'S OWN LOOK OPTIONS, for the fork's ULTIMATE page: what an engine .ini sets at start (its ConfigVars: rim
//! light, flares, fog, clouds, hair...), changed while the game runs and put back when the page lets go of them.
//!
//! A ConfigVar is an object in the exe's .data: its name at +0x08 and category at +0x10 (pointers to strings in .rdata),
//! its value at +0x30 -- a byte for a switch; a float, with its range at +0x34 / +0x38 when the byte at +0x40 is set.
//! They are found by name and category, once, on a thread of their own, so no address is tied to a game build; one that
//! is not there is left out. An option whose setting is "as the game" is never written.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use cvr_engine::code;
use cvr_settings::ultimate::{Ultimate, ENGINE_GAME, ENGINE_ON};

/// The fork hides these options in the page and leaves them as the game has them, whatever vrport.ini says.
pub const SHOWN: bool = false;

const NAME: usize = 0x08;
const CATEGORY: usize = 0x10;
const VALUE: usize = 0x30;
const LOWEST: usize = 0x34;
const HIGHEST: usize = 0x38;
const HAS_RANGE: usize = 0x40;
const SIZE: usize = 0x48;

/// What the page asks of an option.
enum Ask {
    /// ENGINE_GAME, ENGINE_ON or ENGINE_OFF.
    Switch(fn(&Ultimate) -> i32),
    /// The group's switch, and the value while it is on.
    Amount(fn(&Ultimate) -> i32, fn(&Ultimate) -> f32),
}
use Ask::{Amount, Switch};

const FEATURES: &str = "Developer/FeatureToggles";
const CLOUDS: &str = "Editor/VolumetricClouds";
const GI: &str = "Rendering/GlobalIllumination";
const HAIR_PROBE: &str = "Editor/Characters/Hair/EnvProbe";
const OPTIONS: [(&str, &str, Ask); 25] = [
    (FEATURES, "Bloom", Switch(|u| u.engine_bloom)),
    (FEATURES, "ImageBasedFlares", Switch(|u| u.engine_flares)),
    (FEATURES, "ScreenSpaceHeatHaze", Switch(|u| u.engine_heat_haze)),
    (FEATURES, "ScreenSpaceRain", Switch(|u| u.engine_rain)),
    (FEATURES, "VolumetricFog", Switch(|u| u.engine_volumetric_fog)),
    (FEATURES, "DistantFog", Switch(|u| u.engine_distant_fog)),
    (FEATURES, "DistantVolFog", Switch(|u| u.engine_distant_volumetric_fog)),
    (FEATURES, "CharacterRimEnhancement", Switch(|u| u.engine_rim)),
    (FEATURES, "FilmGrain", Switch(|u| u.engine_film_grain)),
    (FEATURES, "ChromaticAberration", Switch(|u| u.engine_chromatic_aberration)),
    ("Editor/Characters/Skin", "AllowSkinAmbientMix", Switch(|u| u.engine_skin_ambient)),
    ("Editor/Characters/Eyes", "UseAOOnEyes", Switch(|u| u.engine_eyes_ao)),
    (CLOUDS, "DetailNoiseScale", Amount(|u| u.clouds, |u| u.cloud_detail)),
    (CLOUDS, "NoiseScale", Amount(|u| u.clouds, |u| u.cloud_noise)),
    (CLOUDS, "CoverageScale", Amount(|u| u.clouds, |u| u.cloud_coverage)),
    ("Editor/VolumetricFog", "Exponent", Amount(|u| u.distance, |u| u.fog_exponent)),
    ("LevelOfDetail", "DecalsHideDistance", Amount(|u| u.distance, |u| u.decal_distance)),
    (GI, "DistantShadowForce", Amount(|u| u.distance, |u| u.distant_shadow_force)),
    (GI, "DistantShadowBlur", Amount(|u| u.distance, |u| u.distant_shadow_blur)),
    (HAIR_PROBE, "MultiScatter", Amount(|u| u.people, |u| u.hair_scatter_probe)),
    (HAIR_PROBE, "TRT", Amount(|u| u.people, |u| u.hair_shine_probe)),
    ("Editor/Characters/Hair/GlobalLight", "MultiScatter", Amount(|u| u.people, |u| u.hair_scatter_sun)),
    ("Editor/Characters/Hair/LocalLight", "MultiScatter", Amount(|u| u.people, |u| u.hair_scatter_lamp)),
    ("Editor/Characters/Hair/MultiScatter", "Wrap", Amount(|u| u.people, |u| u.hair_wrap)),
    ("Editor/Characters/Eyes", "DiffuseBoost", Amount(|u| u.people, |u| u.eyes_diffuse)),
];

/// A ConfigVar found: its address, and a float's range.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Var {
    at: usize,
    lowest: f32,
    highest: f32,
}
type Vars = [Option<Var>; OPTIONS.len()];

/// A piece of the image: its address in the process and its bytes.
struct Piece {
    at: usize,
    bytes: Vec<u8>,
}
impl Piece {
    fn word(&self, at: usize) -> usize {
        usize::from_le_bytes(self.bytes[at..at + 8].try_into().unwrap())
    }
    fn float(&self, at: usize) -> f32 {
        f32::from_le_bytes(self.bytes[at..at + 4].try_into().unwrap())
    }
    /// The C string at an address of the process, when it starts in this piece.
    fn string(&self, address: usize) -> Option<&[u8]> {
        let rest = self.bytes.get(address.checked_sub(self.at)?..)?;
        // none of the names is longer
        rest[..rest.len().min(64)].split(|&b| b == 0).next()
    }
}

fn find(data: &Piece, strings: &Piece) -> Vars {
    let wanted: HashMap<(&[u8], &[u8]), usize> =
        OPTIONS.iter().enumerate().map(|(n, (category, name, _))| ((category.as_bytes(), name.as_bytes()), n)).collect();
    let mut vars = [None; OPTIONS.len()];
    for at in (0..data.bytes.len().saturating_sub(SIZE)).step_by(8) {
        let Some(name) = strings.string(data.word(at + NAME)) else { continue };
        let Some(category) = strings.string(data.word(at + CATEGORY)) else { continue };
        let Some(&n) = wanted.get(&(category, name)) else { continue };
        // its value is of the kind the option is
        let fits = match OPTIONS[n].2 {
            Switch(_) => data.bytes[at + VALUE] <= 1,
            Amount(..) => data.float(at + VALUE).is_finite(),
        };
        if fits {
            let ranged = data.bytes[at + HAS_RANGE] == 1;
            vars[n] = Some(Var {
                at: data.at + at,
                lowest: if ranged { data.float(at + LOWEST) } else { f32::MIN },
                highest: if ranged { data.float(at + HIGHEST) } else { f32::MAX },
            });
        }
    }
    vars
}

/// The image's sections, from its headers: (name, RVA, size).
fn sections(header: impl Fn(usize, &mut [u8]) -> bool) -> Vec<([u8; 8], usize, usize)> {
    let number = |at: usize| {
        let mut b = [0u8; 4];
        header(at, &mut b).then(|| u32::from_le_bytes(b) as usize)
    };
    let walk = || {
        let nt = number(0x3C)?;
        let count = number(nt + 4)? >> 16;
        let first = nt + 24 + (number(nt + 20)? & 0xFFFF);
        (0..count)
            .map(|n| {
                let mut name = [0u8; 8];
                let at = first + 40 * n;
                header(at, &mut name).then_some((name, number(at + 12)?, number(at + 8)?))
            })
            .collect::<Option<Vec<_>>>()
    };
    walk().unwrap_or_default()
}

static VARS: OnceLock<Vars> = OnceLock::new();
/// The vars, or their search started.
fn vars() -> Option<&'static Vars> {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if VARS.get().is_none() && !STARTED.swap(true, Ordering::Relaxed) {
        std::thread::spawn(|| {
            let base = code::image_base();
            let list = sections(|rva, out| code::read_bytes(base + rva, out));
            let piece = |name: &[u8; 8]| {
                let &(_, rva, size) = list.iter().find(|s| s.0 == *name)?;
                let mut bytes = vec![0u8; size];
                code::read_bytes(base + rva, &mut bytes).then_some(Piece { at: base + rva, bytes })
            };
            let found = match (piece(b".data\0\0\0"), piece(b".rdata\0\0")) {
                (Some(data), Some(strings)) => find(&data, &strings),
                _ => [None; OPTIONS.len()],
            };
            for ((category, name, _), _) in OPTIONS.iter().zip(&found).filter(|(_, var)| var.is_none()) {
                cvr_host::log!("[ultimate] engine option {category}/{name} not in this game version\n");
            }
            let _ = VARS.set(found);
        });
    }
    VARS.get()
}
/// How many of the options this game has, of how many; None until they were looked for.
pub fn found() -> Option<(usize, usize)> {
    VARS.get().map(|v| (v.iter().flatten().count(), v.len()))
}

/// The bits an option is to hold (a switch's 0 or 1, a float's); None: the game's own.
fn wanted(ask: &Ask, u: &Ultimate, var: &Var) -> Option<u32> {
    match ask {
        _ if u.on == 0 => None,
        Switch(choice) => (choice(u) != ENGINE_GAME).then_some((choice(u) == ENGINE_ON) as u32),
        Amount(group, value) => (group(u) != 0).then_some(value(u).max(var.lowest).min(var.highest).to_bits()),
    }
}
/// An option held: the game's own value, and ours.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    game: u32,
    ours: u32,
}
/// The value to write, if any, for an option that reads `now`; `held` follows. A value the game wrote meanwhile is its
/// new own one: ours goes over it, and it is what comes back.
fn step(held: &mut Option<Held>, wanted: Option<u32>, now: u32) -> Option<u32> {
    let game = match *held {
        Some(h) if h.ours == now => h.game,
        _ => now,
    };
    *held = wanted.map(|ours| Held { game, ours });
    let next = wanted.unwrap_or(game);
    (next != now).then_some(next)
}

/// Once a frame (the present thread): the options as the page has them.
pub fn tick() {
    static HELD: Mutex<[Option<Held>; OPTIONS.len()]> = Mutex::new([None; OPTIONS.len()]);
    static HOLDING: AtomicBool = AtomicBool::new(false);
    let u = cvr_settings::fork_controls::current().ultimate;
    if u.on == 0 && !HOLDING.load(Ordering::Relaxed) {
        return;
    }
    let Some(vars) = vars() else { return };
    let mut held = HELD.lock().unwrap_or_else(|p| p.into_inner());
    for (((_, _, ask), var), held) in OPTIONS.iter().zip(vars).zip(held.iter_mut()) {
        let Some(var) = var else { continue };
        let at = var.at + VALUE;
        let switch = matches!(ask, Switch(_));
        let now = if switch { code::read::<u8>(at).map(u32::from) } else { code::read::<u32>(at) };
        let Some(now) = now else { continue };
        if let Some(next) = step(held, wanted(ask, &u, var), now) {
            if switch {
                code::write::<u8>(at, next as u8);
            } else {
                code::write::<u32>(at, next);
            }
        }
    }
    HOLDING.store(held.iter().any(|h| h.is_some()), Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use cvr_settings::ultimate::ENGINE_OFF;

    #[test]
    fn an_option_is_held_and_given_back() {
        let mut held = None;
        assert_eq!(step(&mut held, None, 1), None, "never asked for: never written");
        assert_eq!(step(&mut held, Some(0), 1), Some(0));
        assert_eq!(step(&mut held, Some(0), 0), None, "once");
        // the game's settings page writes it: ours again, and that is now what comes back
        assert_eq!(step(&mut held, Some(0), 7), Some(0));
        assert_eq!(step(&mut held, None, 0), Some(7));
        assert_eq!((held, step(&mut held, None, 7)), (None, None));
        // asked for what it already is, then let go
        assert_eq!((step(&mut held, Some(5), 5), step(&mut held, None, 5)), (None, None));
    }
    #[test]
    fn only_what_the_page_switches_on_is_asked_for() {
        let var = Var { at: 0, lowest: 0.0, highest: 1.0 };
        let asked = |u: &Ultimate| OPTIONS.iter().filter_map(|(_, name, ask)| wanted(ask, u, &var).map(|v| (*name, v))).collect::<Vec<_>>();
        let on = Ultimate { on: 1, ..Ultimate::DEFAULT };
        assert!(asked(&on).is_empty());
        let some = Ultimate { engine_flares: ENGINE_OFF, engine_rim: ENGINE_ON, distance: 1, ..on };
        let one = 1f32.to_bits();
        let wanted = [("ImageBasedFlares", 0), ("CharacterRimEnhancement", 1), ("Exponent", one), ("DecalsHideDistance", one)];
        assert_eq!(asked(&some)[..4], wanted, "kept in the var's own range");
        assert!(asked(&Ultimate { on: 0, ..some }).is_empty());
    }
    /// The game's own file (CVR_GAME_EXE): every option is in it, with the value the page calls the game's.
    #[test]
    fn the_games_exe_has_them() {
        let Ok(path) = std::env::var("CVR_GAME_EXE") else { return };
        let file = std::fs::read(path).unwrap();
        let read = |at: usize, out: &mut [u8]| file.get(at..at + out.len()).map(|b| out.copy_from_slice(b)).is_some();
        let number = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let nt = number(0x3C);
        let base = usize::from_le_bytes(file[nt + 48..nt + 56].try_into().unwrap());
        let first = nt + 24 + (number(nt + 20) & 0xFFFF);
        let list = sections(read);
        let piece = |name: &[u8; 8]| {
            let n = list.iter().position(|s| s.0 == *name).unwrap();
            let (size, raw) = (number(first + 40 * n + 16), number(first + 40 * n + 20));
            Piece { at: base + list[n].1, bytes: file[raw..raw + size].to_vec() }
        };
        let data = piece(b".data\0\0\0");
        let vars = find(&data, &piece(b".rdata\0\0"));
        for ((category, name, ask), var) in OPTIONS.iter().zip(vars) {
            let var = var.unwrap_or_else(|| panic!("{category}/{name}"));
            let at = var.at - data.at + VALUE;
            match ask {
                Switch(_) => println!("{category}/{name} = {}", data.bytes[at]),
                Amount(_, value) => {
                    println!("{category}/{name} = {} [{} .. {}]", data.float(at), var.lowest, var.highest);
                    assert_eq!(value(&Ultimate::DEFAULT), data.float(at), "{category}/{name}");
                }
            }
        }
    }
}
