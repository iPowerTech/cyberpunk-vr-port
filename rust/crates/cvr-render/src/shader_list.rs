//! The shader files of the ULTIMATE page (ultimate_shaders.rs): what is in the player's folder, in the preset's order,
//! with the values in use, and what is kept of them.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use cvr_gpu::fx_pass::File;
use cvr_gpu::fx_source::{self, Effect, Preset, Uniform};

pub struct Entry {
    pub file: Arc<File>,
    pub effect: Result<Effect, String>,
    /// The preset's values, or the file's; and those in use.
    pub preset: Vec<[f32; 4]>,
    pub values: Vec<[f32; 4]>,
    pub on: Vec<bool>,
}
impl Entry {
    fn techniques(&self) -> impl Iterator<Item = (usize, &fx_source::Technique)> {
        self.effect.iter().flat_map(|e| e.techniques.iter().enumerate())
    }
}
#[derive(Default)]
pub struct List {
    pub entries: Vec<Entry>,
    /// Every technique, in the preset's order: (entry, technique).
    pub order: Vec<(usize, usize)>,
    /// A change to write.
    pub changed: Option<Instant>,
}
/// The folder and those inside it.
fn folders(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![root.to_path_buf()];
    out.extend(std::fs::read_dir(root).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.is_dir()));
    out
}
fn files(folder: &Path, end: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()).collect();
    out.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(end)));
    out.sort();
    out
}
pub fn preset_at(path: &Path) -> Preset {
    Preset::parse(&String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()))
}
pub fn read(root: &Path, luts: PathBuf, kept: &Preset) -> List {
    let includes = folders(&root.join("Shaders"));
    let mut pictures = folders(&root.join("Textures"));
    pictures.push(luts);
    let preset = files(root, "ini").first().map(|p| preset_at(p)).unwrap_or_default();
    let on = kept.techniques();
    let mut l = List::default();
    for path in includes.iter().flat_map(|f| files(f, "fx")) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let f = File { path, includes: includes.clone(), defines: preset.defines(&name), pictures: pictures.clone(), name };
        // The size is any: only what the page shows is read here.
        let effect = fx_source::load(&f.path, &f.includes, &f.defines, (2048, 2048), 8);
        let uniforms: &[Uniform] = effect.as_ref().map_or(&[], |e| &e.uniforms);
        let given: Vec<_> = uniforms.iter().map(|u| preset.uniform(&f.name, u).unwrap_or(u.default)).collect();
        let values = uniforms.iter().zip(&given).map(|(u, g)| kept.uniform(&f.name, u).unwrap_or(*g)).collect();
        let is_on = |t: &fx_source::Technique| on.iter().any(|(name, file)| *name == t.name && fx_source::same_file(file, &f.name));
        let on = effect.iter().flat_map(|e| &e.techniques).map(is_on).collect();
        l.entries.push(Entry { file: Arc::new(f), effect, preset: given, values, on });
    }
    let first = preset.techniques();
    let mut all: Vec<(usize, usize, usize)> = Vec::new();
    for (n, e) in l.entries.iter().enumerate() {
        for (t, technique) in e.techniques() {
            let place = first.iter().position(|(name, file)| *name == technique.name && fx_source::same_file(file, &e.file.name));
            all.push((place.unwrap_or(usize::MAX), n, t));
        }
    }
    all.sort();
    l.order = all.into_iter().map(|(_, n, t)| (n, t)).collect();
    l
}
/// What config\shaders.ini holds: the techniques that are on, and the values that are not the preset's.
pub fn kept_text(l: &List) -> String {
    let on: Vec<String> = l
        .order
        .iter()
        .filter(|(n, t)| l.entries[*n].on[*t])
        .filter_map(|(n, t)| Some(format!("{}@{}", l.entries[*n].effect.as_ref().ok()?.techniques[*t].name, l.entries[*n].file.name)))
        .collect();
    let mut out = format!("Techniques={}\n", on.join(","));
    for e in &l.entries {
        let Ok(effect) = &e.effect else { continue };
        let mut lines = String::new();
        for ((u, v), p) in effect.uniforms.iter().zip(&e.values).zip(&e.preset) {
            if u.source().is_none() && v != p {
                let v: Vec<String> = v[..u.size].iter().map(f32::to_string).collect();
                lines.push_str(&format!("{}={}\n", u.name, v.join(",")));
            }
        }
        if !lines.is_empty() {
            out.push_str(&format!("\n[{}]\n{lines}", e.file.name));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The machine's own files (CVR_FX_DIR): all read, in the preset's order, off; what is switched and changed is kept.
    #[test]
    fn what_is_changed_is_kept() {
        let Ok(dir) = std::env::var("CVR_FX_DIR") else { return };
        let dir = PathBuf::from(dir);
        let mut l = read(&dir, dir.join("luts"), &Preset::default());
        assert_eq!(l.entries.iter().filter(|e| e.effect.is_ok()).count(), 17);
        assert!(l.entries.iter().all(|e| !e.on.contains(&true)));
        let name = |l: &List, (n, t): (usize, usize)| l.entries[n].effect.as_ref().unwrap().techniques[t].name.clone();
        let place = |l: &List, wanted: &str| l.order.iter().position(|o| name(l, *o) == wanted).unwrap();
        assert!(place(&l, "FrameCapture") < place(&l, "TriLUT") && place(&l, "TriLUT") < place(&l, "FrameReturn"));
        let bloom = l.entries.iter().position(|e| e.file.name == "NaturalBloom.fx").unwrap();
        assert!((l.entries[bloom].values[0][0] - l.entries[bloom].preset[0][0]).abs() < 1e-6);
        l.entries[bloom].on[0] = true;
        l.entries[bloom].values[1][0] += 0.125;
        let text = kept_text(&l);
        let back = read(&dir, dir.join("luts"), &Preset::parse(&text));
        assert_eq!((back.entries[bloom].on[0], &back.entries[bloom].values), (true, &l.entries[bloom].values));
        assert_eq!(back.entries.iter().flat_map(|e| &e.on).filter(|on| **on).count(), 1);
        assert_eq!(kept_text(&back), text);
    }
}
