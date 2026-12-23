//! THE FORK'S "ULTIMATE" PAGE: its controls, the LUT files of <port>\luts, and the look handed to the pass that draws it
//! (cvr-gpu ultimate_pass.rs) as each eye is copied out of the backbuffer (xr_capture.rs). The engine's options of the
//! page are ultimate_engine.rs's.
use core::ffi::c_void;
use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cvr_crt::Arg;
use cvr_gpu::lut_file::{self, Lut};
use cvr_gpu::ultimate_pass::{Eye, Look, Pass};
use cvr_settings::ultimate::{Ultimate, LUT_NAME};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12GraphicsCommandList, ID3D12Resource, D3D12_RESOURCE_STATE_COPY_DEST};

use crate::ui;

static PASS: Pass = Pass::new();
/// The pass has objects to give back.
static MADE: AtomicBool = AtomicBool::new(false);
thread_local! {
    /// What the first eye of this capture was drawn with, for the second one to be drawn alike.
    static PLAN: RefCell<Option<(Look, Option<Arc<Lut>>)>> = const { RefCell::new(None) };
}

fn look(u: &Ultimate, (cas_sharpness, cas_amount): (f32, f32)) -> Look {
    let share = |percent: f32| percent / 100.0;
    Look {
        cas_sharpness,
        cas_amount,
        exposure: u.exposure,
        contrast: share(u.contrast),
        adaptive_contrast: share(u.adaptive_contrast),
        gamma: u.gamma,
        black: share(u.black),
        saturation: share(u.saturation),
        vibrance: share(u.vibrance),
        local_contrast: share(u.local_contrast),
        neutral: share(u.neutral),
        bloom: share(u.bloom),
        bloom_threshold: share(u.bloom_threshold),
        lut: if u.lut != 0 { share(u.lut_strength) } else { 0.0 },
        deband: u.deband != 0,
        dither: u.dither != 0,
    }
}

/// An eye's half of the backbuffer, from column `x` of `src` (in COPY_SOURCE), drawn with the page's look onto `dst` (in
/// COPY_DEST, left there). `first`: the capture's first eye; the second is drawn only as the first was. `cas`: the
/// sharpening's emphasis and amount, done here too. False records nothing.
///
/// # Safety
/// A recording list and live resources; `device` an ID3D12Device.
pub unsafe fn record(
    list: &ID3D12GraphicsCommandList,
    device: *mut c_void,
    src: &ID3D12Resource,
    x: u32,
    dst: &ID3D12Resource,
    first: bool,
    cas: (f32, f32),
) -> bool {
    let plan = if first {
        let u = cvr_settings::fork_controls::current().ultimate;
        if u.on == 0 && MADE.swap(false, Ordering::Relaxed) {
            PASS.release();
        }
        if u.on == 0 {
            crate::ultimate_shaders::off();
        }
        (u.on != 0).then(|| (look(&u, cas), lut(if u.lut != 0 { u.lut_name() } else { "" })))
    } else {
        PLAN.take()
    };
    let Some((look, lut)) = plan else {
        PLAN.set(None);
        return false;
    };
    // SAFETY: the caller's device, borrowed.
    let Some(device) = (unsafe { ID3D12Device::from_raw_borrowed(&device) }) else { return false };
    let eye = Eye { src, x, dst, dst_state: D3D12_RESOURCE_STATE_COPY_DEST, first };
    let drawn = PASS.record(device, list, &eye, &look, lut.as_ref());
    MADE.store(true, Ordering::Relaxed);
    PLAN.set((first && drawn).then_some((look, lut)));
    if drawn {
        // SAFETY: the caller's list and resources; `dst` in COPY_DEST again.
        unsafe { crate::ultimate_shaders::record(device, list, dst, first, x == 0) };
    }
    drawn
}

// ---- the LUT files -------------------------------------------------------------------------------------------------

struct Luts {
    /// The file asked for, and the one in use: the last one read until the next is.
    wanted: String,
    lut: Option<Arc<Lut>>,
    /// Why the file asked for is not in use.
    problem: Option<String>,
    /// The folder's files; None: not listed yet.
    files: Option<Vec<String>>,
}
static LUTS: Mutex<Luts> = Mutex::new(Luts { wanted: String::new(), lut: None, problem: None, files: None });
fn luts() -> std::sync::MutexGuard<'static, Luts> {
    LUTS.lock().unwrap_or_else(|p| p.into_inner())
}
fn folder() -> PathBuf {
    cvr_host::paths::file(cvr_host::paths::Folder::Root, "luts")
}
/// The LUT of this name (empty: none), read on a thread of its own the first time it is asked for.
fn lut(name: &str) -> Option<Arc<Lut>> {
    let mut l = luts();
    if l.wanted != name {
        l.wanted = name.to_string();
        l.problem = None;
        if name.is_empty() {
            l.lut = None;
        } else {
            let name = name.to_string();
            std::thread::spawn(move || {
                let read = lut_file::load(&folder().join(&name));
                let mut l = luts();
                if l.wanted == name {
                    match read {
                        Ok(lut) => l.lut = Some(Arc::new(lut)),
                        Err(problem) => {
                            cvr_host::log!("[ultimate] LUT {name}: {problem}\n");
                            (l.lut, l.problem) = (None, Some(problem));
                        }
                    }
                }
            });
        }
    }
    l.lut.clone()
}
/// The folder (made when missing) listed again, and the file in use read again.
fn refresh(l: &mut Luts) {
    let _ = std::fs::create_dir(folder());
    let usable = |name: &String| {
        let name = name.to_ascii_lowercase();
        name.len() < LUT_NAME && (name.ends_with(".png") || name.ends_with(".cube"))
    };
    let mut files: Vec<String> =
        std::fs::read_dir(folder()).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(usable).collect();
    files.sort_by_key(|n| n.to_lowercase());
    l.files = Some(files);
    l.wanted.clear();
}

// ---- the page ------------------------------------------------------------------------------------------------------

fn check(label: &CStr, value: &mut i32, tip: &CStr) -> bool {
    let mut on = *value != 0;
    let changed = ui::checkbox(label, &mut on);
    *value = on as i32;
    ui::tooltip(tip);
    changed
}
fn slide(label: &CStr, value: &mut f32, range: (f32, f32), format: &CStr, tip: &CStr) -> bool {
    let changed = ui::slider_float(label, value, range.0, range.1, format);
    ui::tooltip(tip);
    changed
}
fn engine(label: &CStr, value: &mut i32, tip: &CStr) -> bool {
    let changed = ui::combo(label, value, &[c"As the game", c"On", c"Off"]);
    ui::tooltip(tip);
    changed
}

/// The LUT's controls.
fn draw_lut(u: &mut Ultimate) -> bool {
    let mut l = luts();
    if l.files.is_none() {
        refresh(&mut l);
    }
    let mut changed = check(c"Color LUT", &mut u.lut, c"The picture's colors through a LUT file: the look of a film stock, of a grade, of another mod.");
    ui::begin_disabled(u.lut == 0);
    let files: Vec<CString> = l.files.iter().flatten().filter_map(|n| CString::new(n.as_str()).ok()).collect();
    let items: Vec<&CStr> = core::iter::once(c"None").chain(files.iter().map(|n| n.as_c_str())).collect();
    let mut picked = files.iter().position(|n| n.to_str() == Ok(u.lut_name())).map_or(0, |n| n as i32 + 1);
    if ui::combo(c"LUT file", &mut picked, &items) {
        let name = if picked > 0 { items[picked as usize].to_str().unwrap_or("") } else { "" };
        u.set_lut_name(name);
        changed = true;
    }
    ui::tooltip(c"The .cube and .png files in the game's cyberpunkvrport\\luts folder. A .png holds the LUT's slices\nside by side (as ReShade's) or in a square. Sizes up to 128.");
    if ui::button(c"Refresh the list") {
        refresh(&mut l);
    }
    ui::tooltip(c"After files were added to the folder, or changed.");
    changed |= slide(c"LUT strength", &mut u.lut_strength, Ultimate::lut_strength(), c"%.0f %%", c"0 = the game's colors, 100 = the LUT's.");
    ui::end_disabled();
    if files.is_empty() {
        ui::text_wrapped(c"No LUT files yet: put .cube or .png LUTs in the game's cyberpunkvrport\\luts folder.", &[]);
    } else if let Some(problem) = l.problem.as_ref().and_then(|p| CString::new(p.as_str()).ok()) {
        ui::text_colored([1.0, 0.8, 0.35, 1.0], c"The LUT is not used: %s", &[Arg::S(problem.as_ptr())]);
    }
    changed
}

fn draw_picture(u: &mut Ultimate) -> bool {
    let mut changed = false;
    if ui::button(c"Neutral") {
        *u = u.neutral_picture();
        changed = true;
    }
    ui::tooltip(c"Every slider below back to where it changes nothing. The LUT stays.");
    ui::same_line();
    if ui::button(c"Cinematic") {
        *u = u.cinematic_picture();
        changed = true;
    }
    ui::tooltip(c"A film look to start from: more contrast and depth, livelier muted colors, a soft bloom.");
    changed |= slide(c"Exposure", &mut u.exposure, Ultimate::exposure(), c"%.2f stops", c"The whole picture darker or brighter.");
    changed |= slide(c"Contrast", &mut u.contrast, Ultimate::contrast(), c"%.0f %%", c"Darks darker and lights lighter; below 0 flatter.");
    changed |= slide(
        c"Adaptive contrast",
        &mut u.adaptive_contrast,
        Ultimate::adaptive_contrast(),
        c"%.0f %%",
        c"Contrast around the scene's own brightness: a night street keeps its darks, a bright day its lights.",
    );
    changed |= slide(
        c"Local contrast",
        &mut u.local_contrast,
        Ultimate::local_contrast(),
        c"%.0f %%",
        c"Each thing stands out more from what is around it: depth and texture.",
    );
    changed |= slide(c"Black level", &mut u.black, Ultimate::black(), c"%.1f %%", c"Below 0: deeper blacks, the darkest details lost. Above 0: greyer blacks.");
    changed |= slide(c"Gamma", &mut u.gamma, Ultimate::gamma(), c"%.2f", c"The midtones, black and white kept. Above 1 brighter.");
    changed |= slide(c"Saturation", &mut u.saturation, Ultimate::saturation(), c"%.0f %%", c"0 = black and white, 100 = as it is.");
    changed |= slide(c"Vibrance", &mut u.vibrance, Ultimate::vibrance(), c"%.0f %%", c"Livelier muted colors; the ones already vivid change little.");
    changed |= slide(
        c"Remove the color cast",
        &mut u.neutral,
        Ultimate::neutral(),
        c"%.0f %%",
        c"Takes out the tint that lies over the whole scene (yellow days, green nights).",
    );
    changed |= slide(c"Added bloom", &mut u.bloom, Ultimate::bloom(), c"%.0f %%", c"A glow around lights, on top of the game's own. Each eye has its own.");
    ui::begin_disabled(u.bloom <= 0.0);
    changed |= slide(c"Bloom threshold", &mut u.bloom_threshold, Ultimate::bloom_threshold(), c"%.0f %%", c"How bright a thing must be to glow.");
    ui::end_disabled();
    changed |= check(c"Debanding", &mut u.deband, c"Smooths the steps in skies and fog.");
    changed |= check(c"Dithering", &mut u.dither, c"Keeps the sliders above from adding steps of their own. Too fine to see.");
    ui::text_disabled(c"The sharpening is CAS Sharpening, in the GENERAL page.", &[]);
    changed
}

fn draw_engine(u: &mut Ultimate) -> bool {
    let mut changed = false;
    changed |= engine(c"Game bloom", &mut u.engine_bloom, c"The game's own glow around lights.");
    changed |= engine(c"Lens flares", &mut u.engine_flares, c"The streaks and ghosts of a camera lens.");
    changed |= engine(c"Heat haze", &mut u.engine_heat_haze, c"The air shimmering over hot things.");
    changed |= engine(c"Rain on the screen", &mut u.engine_rain, c"The rain drawn over the picture.");
    changed |= engine(c"Volumetric fog", &mut u.engine_volumetric_fog, c"Light shafts and the near haze. Off: a clearer picture, less atmosphere.");
    changed |= engine(c"Distant fog", &mut u.engine_distant_fog, c"The haze over the far city.");
    changed |= engine(c"Distant volumetric fog", &mut u.engine_distant_volumetric_fog, c"The volumetric part of the far haze.");
    changed |= engine(c"Rim light on people", &mut u.engine_rim, c"The bright edge the game draws around characters.");
    changed |= engine(c"Film grain", &mut u.engine_film_grain, c"The game's grain.");
    changed |= engine(c"Chromatic aberration", &mut u.engine_chromatic_aberration, c"The game's colored fringes at the edges.");
    changed |= engine(c"Skin ambient mix", &mut u.engine_skin_ambient, c"The ambient light mixed into skin. Off: skin with more contrast.");
    changed |= engine(c"Ambient occlusion on eyes", &mut u.engine_eyes_ao, c"The shade of the lids on the eyes.");

    changed |= check(c"Clouds", &mut u.clouds, c"The clouds' shape, with the values below. Off: the game's.");
    ui::begin_disabled(u.clouds == 0);
    changed |= slide(c"Cloud coverage", &mut u.cloud_coverage, Ultimate::cloud_coverage(), c"%.2f", c"The scale of the clouds' coverage. The game's is 1.30.");
    changed |= slide(c"Cloud shape", &mut u.cloud_noise, Ultimate::cloud_noise(), c"%.2f", c"The scale of the clouds' shapes. The game's is 1.10.");
    changed |= slide(c"Cloud detail", &mut u.cloud_detail, Ultimate::cloud_detail(), c"%.2f", c"The scale of the clouds' small details. The game's is 0.75.");
    ui::end_disabled();

    changed |= check(c"Distance", &mut u.distance, c"Fog, decals and far shadows, with the values below. Off: the game's.");
    ui::begin_disabled(u.distance == 0);
    changed |= slide(c"Fog distribution", &mut u.fog_exponent, Ultimate::fog_exponent(), c"%.1f", c"How the volumetric fog's detail is spread over the distance. The game's is 2.");
    changed |= slide(c"Decal distance", &mut u.decal_distance, Ultimate::decal_distance(), c"%.0f m", c"How far graffiti, dirt and marks are drawn. The game's is 40.\nHigher costs performance.");
    changed |= slide(c"Distant shadows", &mut u.distant_shadow_force, Ultimate::distant_shadow_force(), c"%.2f", c"How dark the far shadows are. The game's is 0.60.");
    changed |= slide(c"Distant shadow blur", &mut u.distant_shadow_blur, Ultimate::distant_shadow_blur(), c"%.1f", c"How soft the far shadows are. The game's is 5.");
    ui::end_disabled();

    changed |= check(c"Hair and eyes", &mut u.people, c"How hair and eyes take the light, with the values below. Off: the game's.");
    ui::begin_disabled(u.people == 0);
    changed |= slide(c"Hair glow, ambient", &mut u.hair_scatter_probe, Ultimate::hair_scatter_probe(), c"%.2f", c"The light scattered inside hair, from the surroundings. The game's is 0.47.");
    changed |= slide(c"Hair glow, sun", &mut u.hair_scatter_sun, Ultimate::hair_scatter_sun(), c"%.2f", c"The same, from the sun and the moon. The game's is 0.47.");
    changed |= slide(c"Hair glow, lamps", &mut u.hair_scatter_lamp, Ultimate::hair_scatter_lamp(), c"%.2f", c"The same, from lamps. The game's is 0.47.");
    changed |= slide(c"Hair shine", &mut u.hair_shine_probe, Ultimate::hair_shine_probe(), c"%.2f", c"The colored shine of hair. The game's is 0.80.");
    changed |= slide(c"Hair light wrap", &mut u.hair_wrap, Ultimate::hair_wrap(), c"%.2f", c"How far the light reaches around hair. The game's is 0.35.");
    changed |= slide(c"Eye brightness", &mut u.eyes_diffuse, Ultimate::eyes_diffuse(), c"%.2f", c"The light added to the eyes. The game's is 0.10.");
    ui::end_disabled();
    if let Some((found, all)) = crate::ultimate_engine::found().filter(|(found, all)| found < all) {
        ui::text_colored([1.0, 0.8, 0.35, 1.0], c"This game version has %u of these %u options.", &[Arg::U(found as u64), Arg::U(all as u64)]);
    }
    changed
}

/// The fork's ULTIMATE page.
pub fn draw_controls(u: &mut Ultimate) -> bool {
    let mut changed = check(
        c"ULTIMATE look",
        &mut u.on,
        c"The master switch of this page. Off: the game's picture.",
    );
    ui::text_wrapped(c"Colors, contrast and bloom worked on each eye's picture as it goes to the headset, without ReShade. The HUD panel and the menus keep the game's colors; the monitor too, unless the launcher has it show one eye.", &[]);
    ui::begin_disabled(u.on == 0);
    crate::vr_widgets::section(c"COLOR LUT");
    changed |= draw_lut(u);
    crate::vr_widgets::section(c"PICTURE");
    changed |= draw_picture(u);
    crate::vr_widgets::section(c"SHADERS");
    crate::ultimate_shaders::draw_controls();
    if crate::ultimate_engine::SHOWN && ui::collapsing_header(c"ENGINE OPTIONS", 0) {
        changed |= draw_engine(u);
    }
    ui::end_disabled();
    changed
}
