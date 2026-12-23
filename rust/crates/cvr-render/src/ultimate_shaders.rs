//! THE ULTIMATE PAGE'S SHADERS SECTION: the player's ReShade effects in <port>\reshade-shaders (laid out as ReShade's own
//! folder: Shaders, Textures, a preset .ini), a switch for each technique and the settings each file declares. What is on
//! and the values changed are kept in config\shaders.ini, written as a preset is. cvr-gpu's fx_source.rs reads the files,
//! fx_pass.rs runs them on each eye.
use core::ffi::c_void;
use std::cell::Cell;
use std::ffi::{CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use cvr_crt::Arg;
use cvr_gpu::fx_pass::{Depth, Eye, Run, Shaders, Status};
use cvr_gpu::fx_source::{Effect, Kind, Uniform};
use cvr_host::paths::{file, Folder};
use windows::Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12GraphicsCommandList, ID3D12Resource, D3D12_RESOURCE_STATE_COPY_DEST};

use crate::shader_list::{kept_text, preset_at, read, Entry, List};
use crate::ui;

static SHADERS: Shaders = Shaders::new();
/// The shaders have objects to give back.
static MADE: AtomicBool = AtomicBool::new(false);

enum Loaded {
    No,
    Reading,
    Yes(List),
}
static LIST: Mutex<Loaded> = Mutex::new(Loaded::No);
fn list() -> MutexGuard<'static, Loaded> {
    LIST.lock().unwrap_or_else(|p| p.into_inner())
}

/// The files read on a thread of their own the first time they are asked for.
fn load(l: &mut Loaded) {
    if matches!(l, Loaded::No) {
        *l = Loaded::Reading;
        std::thread::spawn(|| {
            let found = read(&file(Folder::Root, "reshade-shaders"), file(Folder::Root, "luts"), &preset_at(&file(Folder::Config, "shaders.ini")));
            cvr_host::log!("[ultimate] {} shader files read\n", found.entries.len());
            *list() = Loaded::Yes(found);
        });
    }
}

// ---- the eyes ------------------------------------------------------------------------------------------------------

/// The frame the presented picture is of, as the frame generator's inputs are labelled.
#[derive(Clone, Copy)]
pub struct Shown {
    pub frame: u32,
    pub pose: u64,
    pub origin: u64,
    pub queue: *mut c_void,
}
thread_local! {
    static SHOWN: Cell<Option<Shown>> = const { Cell::new(None) };
    /// This capture's first eye went through the shaders.
    static RAN: Cell<bool> = const { Cell::new(false) };
}
/// The capture's picture, before its eyes are copied (None: not known, no depth for the shaders).
pub fn shown(s: Option<Shown>) {
    SHOWN.set(s);
}
/// What runs, and whether something of it reads the depth.
fn wanted() -> (Run, bool) {
    let mut guard = list();
    load(&mut guard);
    let Loaded::Yes(l) = &mut *guard else { return Default::default() };
    if l.changed.is_some_and(|at| at.elapsed() > Duration::from_secs(1)) {
        l.changed = None;
        let text = kept_text(l);
        std::thread::spawn(move || {
            if let Err(why) = std::fs::write(file(Folder::Config, "shaders.ini"), text) {
                cvr_host::log!("[ultimate] shaders.ini not written: {why}\n");
            }
        });
    }
    let mut run = Run::default();
    let mut place = vec![None; l.entries.len()];
    for (n, t) in l.order.iter().filter(|(n, t)| l.entries[*n].on[*t]) {
        let e = &l.entries[*n];
        let at = *place[*n].get_or_insert_with(|| {
            run.files.push(e.file.clone());
            run.values.push(e.values.clone());
            run.files.len() - 1
        });
        run.steps.push((at, *t));
    }
    let depth = l.entries.iter().zip(&place).any(|(e, p)| p.is_some() && e.effect.as_ref().is_ok_and(Effect::needs_depth));
    (run, depth)
}
/// The page is off: nothing runs.
pub fn off() {
    if MADE.swap(false, Ordering::Relaxed) {
        SHADERS.release();
        cvr_gpu::framegen_core::set_shader_depth(false);
    }
}
/// The shaders on an eye's picture (in COPY_DEST, left there). `first` and `left`: the capture's first eye, the left one.
///
/// # Safety
/// A recording list and live resources, `list` made by `device`.
pub unsafe fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList, picture: &ID3D12Resource, first: bool, left: bool) {
    let (run, depth) = if first { wanted() } else { Default::default() };
    if first {
        if run.files.is_empty() {
            RAN.set(false);
            return off();
        }
        MADE.store(true, Ordering::Relaxed);
        cvr_gpu::framegen_core::set_shader_depth(depth);
        RAN.set(true);
    } else if !RAN.take() {
        return;
    }
    let inputs = match SHOWN.get().filter(|_| cvr_gpu::framegen_core::shader_depth()) {
        Some(s) => crate::framegen_inputs::cvr_framegen_acquire_inputs(if left { 1 } else { 2 }, s.frame, s.pose, s.origin, s.queue),
        None => core::ptr::null(),
    };
    // SAFETY: the inputs just acquired, held until their release below.
    let texture = unsafe { inputs.as_ref() }.filter(|i| i.has_depth).and_then(|i| i.depth.as_ref());
    let eye = Eye { picture, state: D3D12_RESOURCE_STATE_COPY_DEST, first, depth: texture.map(|texture| Depth { texture }) };
    SHADERS.record(device, list, &eye, &run);
    // SAFETY: acquired above, released once.
    unsafe { crate::framegen_inputs::cvr_framegen_release_inputs(inputs) };
}

// ---- the page ------------------------------------------------------------------------------------------------------

fn text(s: &str) -> CString {
    CString::new(s.replace('\0', " ")).unwrap_or_default()
}
fn tip(s: Option<&String>) {
    if let Some(s) = s.filter(|s| !s.is_empty()) {
        if ui::is_item_hovered() {
            ui::set_tooltip(c"%s", &[Arg::S(text(s).as_ptr())]);
        }
    }
}
/// A uniform's range: its own, wide enough for the preset's value.
fn range(u: &Uniform, preset: f32) -> (f32, f32) {
    let note = |key: &str| u.note(key).and_then(|v| v.parse::<f32>().ok());
    let low = note("ui_min").unwrap_or(0.0).min(preset);
    let high = note("ui_max").unwrap_or((2.0 * preset).max(1.0)).max(preset);
    (low, if high > low { high } else { low + 1.0 })
}
fn setting(u: &Uniform, v: &mut [f32; 4], preset: &[f32; 4]) -> bool {
    let name = u.note("ui_label").unwrap_or(&u.name);
    let parts: [&str; 4] = if u.note("ui_type") == Some("color") { [" R", " G", " B", " A"] } else { [" X", " Y", " Z", " W"] };
    let mut changed = false;
    for n in 0..u.size {
        let label = text(&format!("{name}{}##{}{n}", if u.size > 1 { parts[n] } else { "" }, u.name));
        let (low, high) = range(u, preset[n]);
        let items = u.note("ui_items").filter(|_| u.kind == Kind::Int);
        if u.kind == Kind::Bool {
            let mut on = v[n] != 0.0;
            changed |= ui::checkbox(&label, &mut on);
            v[n] = on as u32 as f32;
        } else if let Some(items) = items {
            let items: Vec<CString> = items.split('\0').filter(|i| !i.is_empty()).map(text).collect();
            let items: Vec<&CStr> = items.iter().map(|i| i.as_c_str()).collect();
            let mut picked = v[n] as i32;
            changed |= ui::combo(&label, &mut picked, &items);
            v[n] = picked as f32;
        } else if u.kind == Kind::Int {
            let mut value = v[n] as i32;
            changed |= ui::slider_int(&label, &mut value, low as i32, high as i32);
            v[n] = value as f32;
        } else {
            changed |= ui::slider_float(&label, &mut v[n], low, high, c"%.3f");
        }
        tip(u.notes.get("ui_tooltip"));
    }
    changed
}
fn draw_entry(e: &mut Entry) -> bool {
    let Entry { file, effect, preset, values, on } = e;
    let short = file.name.trim_end_matches(".fx");
    let effect = match effect {
        Ok(effect) => effect,
        Err(why) => {
            ui::text_colored([1.0, 0.8, 0.35, 1.0], c"%s: %s", &[Arg::S(text(short).as_ptr()), Arg::S(text(why).as_ptr())]);
            return false;
        }
    };
    if effect.techniques.iter().all(|t| t.passes.is_empty()) {
        ui::text_disabled(c"%s: a marker for ReShade, it draws nothing.", &[Arg::S(text(short).as_ptr())]);
        return false;
    }
    let mut changed = false;
    for (t, on) in effect.techniques.iter().zip(on.iter_mut()) {
        let label = t.notes.get("ui_label").unwrap_or(&t.name);
        changed |= ui::checkbox(&text(&format!("{}##{}", label.strip_prefix("NGD ").unwrap_or(label), t.name)), on);
        tip(t.notes.get("ui_tooltip"));
    }
    if !on.contains(&true) {
        return changed;
    }
    let told = match SHADERS.status(&file.name) {
        Some(Status::Preparing) => Some("Being prepared...".to_string()),
        Some(Status::NoDepth) => Some("Waiting for the game's depth.".to_string()),
        Some(Status::Lacks(why) | Status::Failed(why)) => Some(why.chars().take(200).collect()),
        Some(Status::Ready) | None => None,
    };
    if let Some(told) = told {
        ui::text_colored([1.0, 0.8, 0.35, 1.0], c"%s", &[Arg::S(text(&told).as_ptr())]);
    }
    if ui::collapsing_header(&text(&format!("{short} settings")), 0) {
        if ui::button(c"Back to the preset") {
            values.clone_from(preset);
            changed = true;
        }
        let mut group = "";
        for ((u, v), p) in effect.uniforms.iter().zip(values.iter_mut()).zip(preset.iter()) {
            if u.source().is_some() {
                continue;
            }
            let its = u.note("ui_category").unwrap_or("");
            if its != group {
                group = its;
                ui::text_disabled(c"%s", &[Arg::S(text(group).as_ptr())]);
            }
            changed |= setting(u, v, p);
        }
    }
    ui::rec_section_end();
    changed
}
/// The section of the ULTIMATE page.
pub fn draw_controls() {
    let mut guard = list();
    load(&mut guard);
    let Loaded::Yes(l) = &mut *guard else {
        ui::text_disabled(c"Reading the shaders...", &[]);
        return;
    };
    if l.entries.is_empty() {
        ui::text_wrapped(c"No shaders: put ReShade's .fx files in the game's cyberpunkvrport\\reshade-shaders\\Shaders folder.", &[]);
        return;
    }
    ui::text_wrapped(c"ReShade effects on each eye's picture, after the settings above. Each costs GPU time: try them one at a time.", &[]);
    let mut changed = false;
    if ui::button(c"All shaders off") {
        l.entries.iter_mut().for_each(|e| e.on.fill(false));
        changed = true;
    }
    for e in &mut l.entries {
        ui::push_id(&text(&e.file.name));
        changed |= draw_entry(e);
        ui::pop_id();
    }
    if changed {
        l.changed = Some(Instant::now());
    }
}
