//! RESHADE'S EFFECT FILES (.fx) READ AS HLSL, for the ULTIMATE page's shaders (fx_pass.rs runs them). The files are the
//! player's own, read from their disk; nothing of them is in the port.
//!
//! An effect is HLSL plus declarations of its own: uniforms with the widget they are set with, textures with their size,
//! samplers bound to a texture, techniques made of passes. The includes are put in place, FXC's preprocessor does the
//! macros, then the declarations are taken out and what remains is Shader Model 5 as it stands: a sampler becomes a pair
//! (texture, sampler state), a uniform a constant read from the one constant buffer. Compute passes and storage are not
//! read (none of these files has them).
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use windows::core::PCSTR;
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DPreprocess};
use windows::Win32::Graphics::Direct3D::ID3DBlob;

use crate::sharpen_pass::blob_text;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Float,
    Int,
    Bool,
}
/// The value of an annotation or of a pass's state, as written: a string's text, or the words.
pub type Notes = HashMap<String, String>;

#[derive(Clone, Debug)]
pub struct Uniform {
    pub name: String,
    pub kind: Kind,
    /// Its components, 1 to 4.
    pub size: usize,
    pub default: [f32; 4],
    pub notes: Notes,
}
impl Uniform {
    pub fn note(&self, key: &str) -> Option<&str> {
        self.notes.get(key).map(String::as_str)
    }
    /// Filled by the port (a timer, the mouse), not set by the player.
    pub fn source(&self) -> Option<&str> {
        self.note("source")
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Texture {
    /// With its namespaces.
    pub name: String,
    /// COLOR, DEPTH, or empty.
    pub semantic: String,
    /// The picture file it holds, or empty.
    pub file: String,
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub format: String,
    /// Its size does not follow the eye's: what is measured on the scene (an exposure, a focus, a histogram).
    pub fixed: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SamplerState {
    pub point: [bool; 3],
    pub address: [String; 3],
}
#[derive(Clone, Debug)]
pub struct Sampler {
    pub texture: usize,
    /// In `Effect::states`.
    pub state: usize,
    pub srgb: bool,
}
#[derive(Clone, Debug)]
pub struct Pass {
    pub vs: String,
    pub ps: String,
    /// The textures drawn into; none: the picture.
    pub targets: Vec<usize>,
    pub srgb_write: bool,
}
#[derive(Clone, Debug)]
pub struct Technique {
    pub name: String,
    pub notes: Notes,
    pub passes: Vec<Pass>,
}
#[derive(Clone, Debug, Default)]
pub struct Effect {
    pub uniforms: Vec<Uniform>,
    pub textures: Vec<Texture>,
    /// Sampler n reads register t<n>.
    pub samplers: Vec<Sampler>,
    pub states: Vec<SamplerState>,
    pub techniques: Vec<Technique>,
    pub hlsl: String,
}
impl Effect {
    pub fn needs_depth(&self) -> bool {
        self.samplers.iter().any(|s| self.textures[s.texture].semantic == "DEPTH") && self.hlsl.matches("GetLinearizedDepth").count() > 1
    }
}

/// The file's name without the prefix its includes and presets may still give it.
fn plain_name(name: &str) -> &str {
    name.strip_prefix("NGD").unwrap_or(name)
}
/// Whether two names of effect files are the same file's.
pub fn same_file(a: &str, b: &str) -> bool {
    plain_name(a).eq_ignore_ascii_case(plain_name(b))
}
/// A file in one of the folders: by its name, or by the name without the prefix.
fn find(folders: &[PathBuf], name: &str) -> Option<PathBuf> {
    [name, plain_name(name)].iter().find_map(|n| folders.iter().map(|f| f.join(n)).find(|p| p.is_file()))
}

/// The file's text with its includes in place.
fn inline(path: &Path, folders: &[PathBuf], once: &mut Vec<PathBuf>, depth: u32, out: &mut String) -> Result<(), String> {
    if depth > 8 {
        return Err("includes inside includes without end".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    if once.iter().any(|p| p == path) {
        return Ok(());
    }
    for line in text.lines() {
        let word = line.trim_start().strip_prefix('#').map(str::trim_start);
        if word.is_some_and(|w| w.starts_with("pragma once")) {
            once.push(path.to_path_buf());
            continue;
        }
        if let Some(rest) = word.and_then(|w| w.strip_prefix("include")) {
            let name = rest.trim().trim_start_matches(['"', '<']).split(['"', '>']).next().unwrap_or("");
            let file = find(folders, name).ok_or_else(|| format!("{name} is not there"))?;
            inline(&file, folders, once, depth + 1, out)?;
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    Ok(())
}
fn preprocess(text: &str) -> Result<String, String> {
    let (mut code, mut errors): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    // SAFETY: the text's bytes and length, out-blobs.
    let hr = unsafe { D3DPreprocess(text.as_ptr().cast(), text.len(), PCSTR::null(), None, None, &mut code, Some(&mut errors)) };
    match hr {
        Ok(()) => Ok(blob_text(&code).trim_end_matches('\0').to_string()),
        Err(e) => Err(format!("{} {}", e.message(), blob_text(&errors))),
    }
}

/// The effect in `path` for eyes of `size`: `folders` hold the includes, `defines` go before the file.
pub fn load(path: &Path, folders: &[PathBuf], defines: &[(String, String)], size: (u32, u32), bits: u32) -> Result<Effect, String> {
    let mut body = String::new();
    inline(path, folders, &mut Vec::new(), 0, &mut body)?;
    let read = |(w, h): (u32, u32)| {
        let mut text = format!(
            "#define __RESHADE__ 60000\n#define __RENDERER__ 0xc000\n#define __VENDOR__ 0\n#define __APPLICATION__ 0\n\
             #define BUFFER_WIDTH {w}\n#define BUFFER_HEIGHT {h}\n#define BUFFER_RCP_WIDTH (1.0 / {w})\n#define BUFFER_RCP_HEIGHT (1.0 / {h})\n\
             #define BUFFER_COLOR_SPACE 1\n#define BUFFER_COLOR_BIT_DEPTH {bits}\n"
        );
        for (name, value) in defines {
            text.push_str(&format!("#define {name} {value}\n"));
        }
        text.push_str(&body);
        parse(&preprocess(&text)?)
    };
    let mut effect = read(size)?;
    // What keeps its size when the eye's changes.
    let other = read((size.0 * 2, size.1 * 2))?;
    for (t, o) in effect.textures.iter_mut().zip(&other.textures) {
        t.fixed = t.semantic.is_empty() && (t.width, t.height) == (o.width, o.height);
    }
    Ok(effect)
}



/// An entry of the effect's HLSL compiled (a vertex or a pixel shader); FXC's messages when it is not.
pub fn compile(hlsl: &str, entry: &str, vertex: bool) -> Result<ID3DBlob, String> {
    let entry = std::ffi::CString::new(entry).map_err(|e| e.to_string())?;
    let target = if vertex { c"vs_5_0" } else { c"ps_5_0" };
    let (mut code, mut errors): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    // SAFETY: the source's bytes and length, NUL-terminated entry and target, out-blobs.
    let hr = unsafe {
        D3DCompile(
            hlsl.as_ptr().cast(),
            hlsl.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry.as_ptr().cast()),
            PCSTR(target.as_ptr().cast()),
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    match (hr, code) {
        (Ok(()), Some(code)) => Ok(code),
        _ => {
            let text = blob_text(&errors);
            let told: Vec<&str> = text.lines().filter(|l| l.contains("error")).collect();
            Err(told.join("\n"))
        }
    }
}
// ---- the player's preset (ReShade's own .ini) ----------------------------------------------------------------------

/// A preset's sections: the lines before the first under "".
#[derive(Clone, Debug, Default)]
pub struct Preset {
    pub sections: Vec<(String, Vec<(String, String)>)>,
}
impl Preset {
    pub fn parse(text: &str) -> Preset {
        let mut p = Preset { sections: vec![(String::new(), Vec::new())] };
        for line in text.lines().map(str::trim) {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                p.sections.push((name.to_string(), Vec::new()));
            } else if let Some((key, value)) = line.split_once('=') {
                p.sections.last_mut().unwrap().1.push((key.trim().to_string(), value.trim().to_string()));
            }
        }
        p
    }
    pub fn section(&self, file: &str) -> &[(String, String)] {
        self.sections.iter().find(|(name, _)| same_file(name, file)).map_or(&[], |(_, lines)| lines)
    }
    pub fn value(&self, file: &str, key: &str) -> Option<&str> {
        self.section(file).iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
    /// The file's PreprocessorDefinitions: A=1,B="c".
    pub fn defines(&self, file: &str) -> Vec<(String, String)> {
        let list = self.value(file, "PreprocessorDefinitions").unwrap_or("");
        list.split(',').filter_map(|d| d.split_once('=')).map(|(a, b)| (a.trim().to_string(), b.trim().to_string())).collect()
    }
    /// The techniques in the order they run in: (technique, file).
    pub fn techniques(&self) -> Vec<(String, String)> {
        let list = self.value("", "Techniques").unwrap_or("");
        list.split(',').filter_map(|t| t.split_once('@')).map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }
    /// A uniform's values in the file's section.
    pub fn uniform(&self, file: &str, u: &Uniform) -> Option<[f32; 4]> {
        let mut out = u.default;
        let text = self.value(file, &u.name)?;
        let given: Vec<f32> = text.split(',').filter_map(|v| v.trim().parse().ok()).filter(|v: &f32| v.is_finite()).collect();
        if given.len() < u.size {
            return None;
        }
        out[..u.size].copy_from_slice(&given[..u.size]);
        Some(out)
    }
}
// ---- the text ------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Token<'a> {
    text: &'a str,
    /// The spaces before it.
    space: &'a str,
}
fn tokens(text: &str) -> Vec<Token<'_>> {
    let b = text.as_bytes();
    let (mut out, mut at, mut from) = (Vec::new(), 0, 0);
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    while at < b.len() {
        let c = b[at];
        if c.is_ascii_whitespace() {
            at += 1;
            continue;
        }
        let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
        if c == b'#' && text[line_start..at].trim().is_empty() {
            // #line
            at = text[at..].find('\n').map_or(b.len(), |n| at + n);
            from = at;
            continue;
        }
        let start = at;
        if c == b'"' {
            at += 1;
            while at < b.len() && b[at] != b'"' {
                at += if b[at] == b'\\' { 2 } else { 1 };
            }
            at = (at + 1).min(b.len());
        } else if c.is_ascii_digit() || (c == b'.' && b.get(at + 1).is_some_and(u8::is_ascii_digit)) {
            while at < b.len() && (word(b[at]) || b[at] == b'.' || (matches!(b[at], b'+' | b'-') && matches!(b[at - 1], b'e' | b'E') && !text[start..at].starts_with("0x"))) {
                at += 1;
            }
        } else if word(c) {
            while at < b.len() && word(b[at]) {
                at += 1;
            }
        } else if text[at..].starts_with("::") {
            at += 2;
        } else {
            at += text[at..].chars().next().map_or(1, char::len_utf8);
        }
        out.push(Token { text: &text[start..at], space: &text[from..start] });
        from = at;
    }
    out
}
fn unescape(quoted: &str) -> String {
    let mut out = String::new();
    let inside = quoted.strip_prefix('"').unwrap_or(quoted);
    let mut chars = inside.strip_suffix('"').unwrap_or(inside).chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('0') => '\0',
                Some('n') => '\n',
                Some('t') => '\t',
                Some(c) => c,
                None => break,
            },
            c => c,
        });
    }
    out
}

#[derive(Clone, Copy)]
struct Number {
    v: f64,
    int: bool,
}
/// A constant expression: numbers, the file's own constants, + - * / and brackets.
struct Sum<'a, 'b> {
    t: &'b [Token<'a>],
    at: usize,
    known: &'b HashMap<String, Number>,
}
impl Sum<'_, '_> {
    fn next_is(&mut self, what: &str) -> bool {
        let yes = self.t.get(self.at).is_some_and(|t| t.text == what);
        self.at += yes as usize;
        yes
    }
    fn sum(&mut self) -> Option<Number> {
        let mut a = self.product()?;
        loop {
            let sign = if self.next_is("+") {
                1.0
            } else if self.next_is("-") {
                -1.0
            } else {
                return Some(a);
            };
            let b = self.product()?;
            a = Number { v: a.v + sign * b.v, int: a.int && b.int };
        }
    }
    fn product(&mut self) -> Option<Number> {
        let mut a = self.one()?;
        loop {
            if self.next_is("*") {
                let b = self.one()?;
                a = Number { v: a.v * b.v, int: a.int && b.int };
            } else if self.next_is("/") {
                let b = self.one()?;
                let int = a.int && b.int;
                a = Number { v: if int { (a.v / b.v).trunc() } else { a.v / b.v }, int };
            } else {
                return Some(a);
            }
        }
    }
    fn one(&mut self) -> Option<Number> {
        if self.next_is("-") {
            return self.one().map(|n| Number { v: -n.v, ..n });
        }
        if self.next_is("+") {
            return self.one();
        }
        if self.next_is("(") {
            let n = self.sum()?;
            return self.next_is(")").then_some(n);
        }
        let word = self.t.get(self.at)?.text;
        self.at += 1;
        match word {
            "true" => Some(Number { v: 1.0, int: true }),
            "false" => Some(Number { v: 0.0, int: true }),
            "int" | "uint" | "float" => {
                let n = self.one()?;
                Some(if word == "float" { Number { int: false, ..n } } else { Number { v: n.v.trunc(), int: true } })
            }
            _ if word.starts_with(|c: char| c.is_ascii_digit() || c == '.') => {
                if let Some(hex) = word.strip_prefix("0x") {
                    return u32::from_str_radix(hex, 16).ok().map(|n| Number { v: f64::from(n), int: true });
                }
                let digits = word.trim_end_matches(['f', 'F', 'h', 'H', 'u', 'U']);
                let int = !word.contains(['.', 'e', 'E', 'f', 'F', 'h']);
                digits.parse().ok().map(|v| Number { v, int })
            }
            _ => self.known.get(word).copied(),
        }
    }
}

struct Parser<'a> {
    t: Vec<Token<'a>>,
    at: usize,
    scope: Vec<&'a str>,
    known: HashMap<String, Number>,
    sampler_names: usize,
    texture_index: HashMap<String, usize>,
    e: Effect,
    out: String,
}
const PRELUDE: &str = r#"
struct fx_sampler { Texture2D<float4> t; SamplerState s; };
float4 fx_tex2D(fx_sampler s, float2 uv) { return s.t.Sample(s.s, uv); }
float4 fx_tex2Dlod(fx_sampler s, float4 uv) { return s.t.SampleLevel(s.s, uv.xy, uv.w); }
float4 fx_tex2Dfetch(fx_sampler s, int2 at) { return s.t.Load(int3(at, 0)); }
float4 fx_tex2Dfetch(fx_sampler s, int2 at, int lod) { return s.t.Load(int3(at, lod)); }
#define fx_tex2Doffset(smp, uv, by) (smp).t.Sample((smp).s, uv, by)
"#;

fn parse(text: &str) -> Result<Effect, String> {
    let mut p = Parser {
        t: tokens(text),
        at: 0,
        scope: Vec::new(),
        known: HashMap::new(),
        sampler_names: 0,
        texture_index: HashMap::new(),
        e: Effect::default(),
        out: String::new(),
    };
    p.file()?;
    let mut head = String::from("cbuffer fx_uniforms : register(b0) {\n");
    for (n, u) in p.e.uniforms.iter().enumerate() {
        let kind = match u.kind {
            Kind::Float => "float4",
            Kind::Int => "int4",
            Kind::Bool => "uint4",
        };
        head.push_str(&format!("{kind} fx_u{n};\n"));
    }
    if p.e.uniforms.is_empty() {
        head.push_str("float4 fx_none;\n");
    }
    head.push_str("};\n");
    for n in 0..p.e.samplers.len() {
        head.push_str(&format!("Texture2D<float4> fx_t{n} : register(t{n});\n"));
    }
    for n in 0..p.e.states.len() {
        head.push_str(&format!("SamplerState fx_s{n} : register(s{n});\n"));
    }
    p.e.hlsl = head + PRELUDE + &p.out;
    Ok(p.e)
}

impl<'a> Parser<'a> {
    fn peek(&self, ahead: usize) -> &'a str {
        self.t.get(self.at + ahead).map_or("", |t| t.text)
    }
    fn take(&mut self) -> Result<&'a str, String> {
        let t = self.t.get(self.at).ok_or("the file ends too early")?;
        self.at += 1;
        Ok(t.text)
    }
    fn expect(&mut self, what: &str) -> Result<(), String> {
        let got = self.take()?;
        if got == what {
            Ok(())
        } else {
            let near: Vec<&str> = self.t[self.at.saturating_sub(8)..self.at].iter().map(|t| t.text).collect();
            Err(format!("{what} expected, {got} found: {}", near.join(" ")))
        }
    }
    fn skip(&mut self, what: &str) -> bool {
        let yes = self.peek(0) == what;
        self.at += yes as usize;
        yes
    }
    fn full(&self, name: &str) -> String {
        self.scope.iter().map(|s| format!("{s}::")).collect::<String>() + name
    }
    /// The texture a name means here: the innermost namespace's first.
    fn texture(&self, name: &str) -> Result<usize, String> {
        (0..=self.scope.len())
            .rev()
            .find_map(|n| {
                let prefix: String = self.scope[..n].iter().map(|s| format!("{s}::")).collect();
                self.texture_index.get(&(prefix + name)).copied()
            })
            .ok_or_else(|| format!("no texture {name}"))
    }
    fn number(&self, from: usize, to: usize) -> Option<Number> {
        let mut s = Sum { t: &self.t[from..to], at: 0, known: &self.known };
        let n = s.sum()?;
        (s.at == to - from).then_some(n)
    }
    /// Tokens up to `end` (not taken), brackets skipped over: their range.
    fn until(&mut self, end: &str) -> Result<(usize, usize), String> {
        let (from, mut depth) = (self.at, 0);
        loop {
            let t = self.peek(0);
            if t.is_empty() {
                return Err(format!("no {end}"));
            }
            if depth == 0 && t == end {
                return Ok((from, self.at));
            }
            depth += matches!(t, "(" | "{" | "[") as i32 - matches!(t, ")" | "}" | "]") as i32;
            self.at += 1;
        }
    }
    /// `key = value;` lines up to `end`, which is taken.
    fn lines(&mut self, end: &str) -> Result<Notes, String> {
        let mut out = Notes::new();
        while !self.skip(end) {
            if self.skip(";") {
                continue;
            }
            let key = self.take()?;
            self.expect("=")?;
            let (from, to) = self.until(";")?;
            self.at += 1;
            let words = &self.t[from..to];
            let value = if words.first().is_some_and(|w| w.text.starts_with('"')) {
                words.iter().map(|w| unescape(w.text)).collect()
            } else {
                match self.number(from, to) {
                    Some(n) if n.int && words[0].text != "true" && words[0].text != "false" => format!("{}", n.v as i64),
                    Some(n) if !n.int => format!("{}", n.v),
                    _ => words.iter().map(|w| w.text).collect(),
                }
            };
            out.insert(key.to_string(), value);
        }
        Ok(out)
    }
    fn notes(&mut self) -> Result<Notes, String> {
        if self.skip("<") {
            self.lines(">")
        } else {
            Ok(Notes::new())
        }
    }

    fn file(&mut self) -> Result<(), String> {
        while self.at < self.t.len() {
            match self.peek(0) {
                "namespace" => {
                    self.at += 1;
                    let name = self.take()?;
                    self.expect("{")?;
                    self.scope.push(name);
                    self.out.push_str(&format!("\nnamespace {name} {{"));
                }
                "}" if !self.scope.is_empty() => {
                    self.at += 1;
                    self.scope.pop();
                    self.out.push_str("\n}\n");
                }
                ";" => self.at += 1,
                "uniform" => self.uniform()?,
                "texture" | "texture2D" => self.a_texture()?,
                "sampler" | "sampler2D" if self.peek(2) == "{" => self.sampler()?,
                "technique" => self.technique()?,
                "storage" | "storage2D" => return Err("storage textures (compute) are not read".into()),
                _ => self.code()?,
            }
        }
        Ok(())
    }
    fn uniform(&mut self) -> Result<(), String> {
        self.at += 1;
        let kind = self.take()?;
        let base = kind.trim_end_matches(|c: char| c.is_ascii_digit());
        let size: usize = if base == kind { 1 } else { kind[base.len()..].parse().unwrap_or(0) };
        let kind = match base {
            "float" => Kind::Float,
            "int" | "uint" => Kind::Int,
            "bool" => Kind::Bool,
            _ => return Err(format!("a uniform of {base}")),
        };
        if !(1..=4).contains(&size) {
            return Err("a uniform of more than four values".into());
        }
        let name = self.take()?;
        let notes = self.notes()?;
        let mut default = [0.0f32; 4];
        if self.skip("=") {
            let (mut from, mut to) = self.until(";")?;
            // float3(a, b, c)
            if to - from > 3 && self.t[from + 1].text == "(" && self.t[from].text.ends_with(|c: char| c.is_ascii_digit()) && self.t[from].text.starts_with(char::is_alphabetic) {
                (from, to) = (from + 2, to - 1);
            }
            let mut parts = Vec::new();
            let mut start = from;
            for n in from..=to {
                if n == to || self.t[n].text == "," {
                    parts.push(self.number(start, n).ok_or_else(|| format!("the default of {name}"))?.v as f32);
                    start = n + 1;
                }
            }
            for (n, d) in default.iter_mut().enumerate().take(size) {
                *d = parts.get(n).or(parts.last()).copied().unwrap_or(0.0);
            }
        }
        self.expect(";")?;
        let n = self.e.uniforms.len();
        let (parts, s) = (&"xyzw"[..size], if size == 1 { String::new() } else { size.to_string() });
        self.out.push_str(&match kind {
            Kind::Float => format!("\nstatic const float{s} {name} = fx_u{n}.{parts};"),
            Kind::Int => format!("\nstatic const int{s} {name} = fx_u{n}.{parts};"),
            Kind::Bool => format!("\nstatic const bool{s} {name} = fx_u{n}.{parts} != 0;"),
        });
        self.e.uniforms.push(Uniform { name: name.to_string(), kind, size, default, notes });
        Ok(())
    }
    fn a_texture(&mut self) -> Result<(), String> {
        self.at += 1;
        let name = self.full(self.peek(0));
        self.at += 1;
        let notes = self.notes()?;
        let semantic = if self.skip(":") { self.take()?.to_ascii_uppercase() } else { String::new() };
        let p = if self.skip("{") { self.lines("}")? } else { Notes::new() };
        self.expect(";")?;
        let get = |key: &str| p.get(key).map_or(Ok(1), |v| v.parse::<f64>().map(|v| (v as u32).max(1)).map_err(|_| format!("the {key} of {name}: {v}")));
        let t = Texture {
            semantic,
            file: notes.get("source").cloned().unwrap_or_default(),
            width: get("Width")?,
            height: get("Height")?,
            mips: get("MipLevels")?,
            format: p.get("Format").cloned().unwrap_or_else(|| "RGBA8".into()),
            fixed: false,
            name: name.clone(),
        };
        self.texture_index.insert(name, self.e.textures.len());
        self.e.textures.push(t);
        Ok(())
    }
    fn sampler(&mut self) -> Result<(), String> {
        self.at += 1;
        let name = self.take()?;
        self.expect("{")?;
        let p = self.lines("}")?;
        self.expect(";")?;
        let get = |key: &str| p.get(key).map(|v| v.to_ascii_uppercase());
        let point = |key: &str| get(key).is_some_and(|v| v == "POINT");
        let address = |key: &str| get(key).unwrap_or_else(|| "CLAMP".into());
        let state = SamplerState {
            point: [point("MinFilter"), point("MagFilter"), point("MipFilter")],
            address: [address("AddressU"), address("AddressV"), address("AddressW")],
        };
        let state = self.e.states.iter().position(|s| *s == state).unwrap_or_else(|| {
            self.e.states.push(state);
            self.e.states.len() - 1
        });
        let texture = self.texture(p.get("Texture").ok_or_else(|| format!("{name} has no texture"))?)?;
        let n = self.sampler_names;
        self.sampler_names += 1;
        self.out.push_str(&format!("\nstatic const fx_sampler {name} = {{ fx_t{n}, fx_s{state} }};"));
        self.e.samplers.push(Sampler { texture, state, srgb: p.get("SRGBTexture").is_some_and(|v| v == "true") });
        Ok(())
    }
    fn technique(&mut self) -> Result<(), String> {
        self.at += 1;
        let name = self.take()?.to_string();
        let notes = self.notes()?;
        self.expect("{")?;
        let mut passes = Vec::new();
        while !self.skip("}") {
            self.expect("pass")?;
            if self.peek(0) != "{" {
                self.at += 1;
            }
            self.expect("{")?;
            let p = self.lines("}")?;
            if p.contains_key("ComputeShader") {
                return Err("compute passes are not read".into());
            }
            for key in p.keys() {
                if !matches!(key.as_str(), "VertexShader" | "PixelShader" | "RenderTarget" | "SRGBWriteEnable") && !key.starts_with("RenderTarget") {
                    return Err(format!("the pass state {key} is not read"));
                }
            }
            let shader = |key: &str| p.get(key).cloned().ok_or_else(|| format!("a pass of {name} without {key}"));
            let mut targets = Vec::new();
            for key in ["RenderTarget", "RenderTarget0", "RenderTarget1", "RenderTarget2", "RenderTarget3"] {
                if let Some(t) = p.get(key) {
                    targets.push(self.texture(t)?);
                }
            }
            passes.push(Pass {
                vs: shader("VertexShader")?,
                ps: shader("PixelShader")?,
                targets,
                srgb_write: p.get("SRGBWriteEnable").is_some_and(|v| v == "true"),
            });
        }
        self.e.techniques.push(Technique { name, notes, passes });
        Ok(())
    }
    /// A function, a struct or a constant, as it is but for the samplers.
    fn code(&mut self) -> Result<(), String> {
        let from = self.at;
        let (mut depth, mut open) = (0, self.peek(0) == "struct");
        loop {
            let t = *self.t.get(self.at).ok_or("the file ends inside a function")?;
            self.at += 1;
            self.out.push_str(if t.space.is_empty() { "" } else if t.space.contains('\n') { "\n" } else { " " });
            self.out.push_str(match t.text {
                "sampler" | "sampler2D" => "fx_sampler",
                "tex2D" => "fx_tex2D",
                "tex2Dlod" => "fx_tex2Dlod",
                "tex2Dfetch" => "fx_tex2Dfetch",
                "tex2Doffset" => "fx_tex2Doffset",
                other => other,
            });
            match t.text {
                "(" | "{" | "[" => depth += 1,
                ")" | "]" => depth -= 1,
                "}" => {
                    depth -= 1;
                    if depth == 0 && !open {
                        break;
                    }
                }
                "=" if depth == 0 => open = true,
                ";" if depth == 0 => break,
                _ => {}
            }
        }
        // static const int NAME = expression;
        let words: Vec<&str> = self.t[from..self.at].iter().map(|t| t.text).collect();
        if words.len() > 5 && words[0] == "static" && words[1] == "const" && words[4] == "=" {
            if let Some(n) = self.number(from + 5, self.at - 1) {
                self.known.insert(words[3].to_string(), n);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: &str = r#"
static const int Share = 4;
namespace N {
    uniform float2 At < ui_type = "slider"; ui_min = -1; ui_max = 0.5 * 4; ui_label = "a" " b"; > = float2(0.25, -0.5);
    uniform bool On = true;
    texture Tex < pooled = true; > { Width = 1024 / Share; Height = (3 + 5) * 2; Format = R16F; };
    sampler S { Texture = Tex; AddressU = MIRROR; };
    float4 PS(float4 p : SV_Position, float2 uv : TEXCOORD) : SV_Target { float a[2] = { 1.0, 2.0 }; return tex2D(S, uv + At) * a[0]; }
}
texture Back : COLOR;
sampler sBack { Texture = Back; SRGBTexture = true; };
struct A { float x; };
technique T < ui_label = "the \"T\""; > { pass One { VertexShader = VS; PixelShader = N::PS; RenderTarget = N::Tex; } pass { VertexShader = VS; PixelShader = N::PS; } }
"#;
    #[test]
    fn the_declarations_are_taken_out_of_the_code() {
        let e = parse(SMALL).unwrap();
        let at = &e.uniforms[0];
        assert_eq!((at.name.as_str(), at.size, at.default), ("At", 2, [0.25, -0.5, 0.0, 0.0]));
        assert_eq!((at.note("ui_min"), at.note("ui_max"), at.note("ui_label")), (Some("-1"), Some("2"), Some("a b")));
        assert_eq!((e.uniforms[1].kind, e.uniforms[1].default[0]), (Kind::Bool, 1.0));
        let t = &e.textures[0];
        assert_eq!((t.name.as_str(), t.width, t.height, t.format.as_str()), ("N::Tex", 256, 16, "R16F"));
        assert_eq!(e.textures[1].semantic, "COLOR");
        assert!(e.samplers[1].srgb && e.samplers[1].texture == 1 && e.samplers[0].state != e.samplers[1].state);
        let passes = &e.techniques[0].passes;
        assert_eq!((passes[0].targets.as_slice(), passes[0].ps.as_str(), passes[1].targets.len()), (&[0][..], "N::PS", 0));
        assert_eq!(e.techniques[0].notes["ui_label"], "the \"T\"");
        assert!(e.hlsl.contains("fx_tex2D(S, uv + At) * a[0]") && e.hlsl.contains("struct A { float x; };"), "{}", e.hlsl);
        assert!(!e.hlsl.contains("technique") && !e.hlsl.contains("uniform float2"));
    }
    #[test]
    fn what_is_not_read_is_said() {
        assert!(parse("storage S { Texture = T; };").is_err());
        assert!(parse("technique T { pass { VertexShader = V; PixelShader = P; BlendEnable = true; } }").unwrap_err().contains("BlendEnable"));
        assert!(same_file("NGDTriLUT.fx", "TriLUT.fx") && !same_file("NaturalBloom.fx", "TriLUT.fx"));
    }
    /// The machine's own effect files (CVR_FX_DIR, with an Ultimate.ini beside the folder's textures): every pass's
    /// shaders compile.
    #[test]
    fn the_files_of_this_machine_compile() {
        let Ok(dir) = std::env::var("CVR_FX_DIR") else { return };
        let dir = PathBuf::from(dir);
        let folders = [dir.join("Shaders").join("Shaders"), dir.join("Shaders")];
        let preset = Preset::parse(&std::fs::read_to_string(dir.join("Ultimate.ini")).unwrap());
        let mut files: Vec<PathBuf> = std::fs::read_dir(&folders[0]).unwrap().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "fx")).collect();
        files.sort();
        let bad = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for path in &files {
                let (bad, folders, preset) = (&bad, &folders, &preset);
                s.spawn(move || {
                    let name = path.file_name().unwrap().to_string_lossy().into_owned();
                    let begun = std::time::Instant::now();
                    let e = match load(path, folders, &preset.defines(&name), (2536, 2040), 8) {
                        Ok(e) => e,
                        Err(why) => {
                            println!("{name}: NOT READ {why}");
                            bad.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            return;
                        }
                    };
                    let mut shaders: Vec<(String, bool)> = e.techniques.iter().flat_map(|t| &t.passes).flat_map(|p| [(p.vs.clone(), true), (p.ps.clone(), false)]).collect();
                    shaders.sort();
                    shaders.dedup();
                    let mut slow = String::new();
                    for (entry, vertex) in &shaders {
                        let at = std::time::Instant::now();
                        if let Err(why) = compile(&e.hlsl, entry, *vertex) {
                            println!("{name} {entry}: {}", why.chars().take(700).collect::<String>());
                            bad.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                        if at.elapsed().as_secs_f32() > 1.0 {
                            slow += &format!(" {entry} {:.1}s", at.elapsed().as_secs_f32());
                        }
                    }
                    println!("{name}: {} uniforms, {} textures, {} samplers, {} states, {} shaders, depth {}, {:.1}s{slow}", e.uniforms.len(), e.textures.len(), e.samplers.len(), e.states.len(), shaders.len(), e.needs_depth(), begun.elapsed().as_secs_f32());
                });
            }
        });
        assert_eq!(bad.into_inner(), 0);
        println!("{} files", files.len());
    }
}
