//! THE ULTIMATE PAGE'S SHADERS: the player's ReShade effects (fx_source.rs) run on each eye's picture as it goes to the
//! headset, after the page's own look (ultimate_pass.rs).
//!
//! An eye's picture is copied into one of two textures; a pass that draws the picture reads one and draws the other, so
//! nothing is copied between passes; the last one goes back onto the eye. Each eye has its own textures. Those whose size
//! does not follow the eye's hold what an effect measures on the scene (its light, its focus, its histogram, the time of
//! a shake): there is one for both eyes, written with the first, and the second eye skips the passes that write it, so
//! both eyes are always treated alike.
//!
//! An effect is read, compiled and given its textures on a thread of its own, and joins once it is ready.
use core::ffi::c_void;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

use cvr_host::log;
use windows::core::Interface;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::fx_source::{self, Effect, Kind, SamplerState};
use crate::sharpen_pass::{blob_text, color_view_format, transition};
use crate::ultimate_pass::{buffer_desc, bytecode, heap, location, resource, resource_cleared_to, texture_desc};

const READ: D3D12_RESOURCE_STATES =
    D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0);
/// The uniforms' copies, one a frame: far more than the captures the GPU can be behind by.
const FRAMES: u64 = 32;
const DEPTH_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R32_FLOAT;

/// An effect file and what it is read with.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub name: String,
    pub path: PathBuf,
    pub includes: Vec<PathBuf>,
    pub defines: Vec<(String, String)>,
    /// Where its pictures are.
    pub pictures: Vec<PathBuf>,
}
/// What runs on an eye: each step a file of `files` and the number of one of its techniques.
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub files: Vec<Arc<File>>,
    pub steps: Vec<(usize, usize)>,
    /// Each file's uniforms, in its order.
    pub values: Vec<Vec<[f32; 4]>>,
}
/// An eye's depth: an R32_FLOAT copy of the engine's, in NON_PIXEL_SHADER_RESOURCE.
pub struct Depth<'a> {
    pub texture: &'a ID3D12Resource,
}
/// How a file stands, for the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Preparing,
    Ready,
    /// It reads the depth and this frame has none.
    NoDepth,
    /// It runs, but something of it is missing.
    Lacks(String),
    Failed(String),
}

struct Tex {
    resource: ID3D12Resource,
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
    mips: u32,
}
type Key = (String, u32, u32, u32, i32, usize);
/// The textures by name, size, format and eye: effects that name the same one share it, as in ReShade.
type Shared = Mutex<HashMap<Key, Weak<Tex>>>;

struct PassMade {
    pipeline: ID3D12PipelineState,
    /// Empty: the picture.
    targets: Vec<usize>,
    srgb_write: bool,
    /// Every target is one of the scene's measures.
    fixed: bool,
}
struct Picture {
    texture: usize,
    upload: ID3D12Resource,
    layout: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
}
struct Built {
    effect: Effect,
    root: ID3D12RootSignature,
    techniques: Vec<Vec<PassMade>>,
    /// The halving draws, by format.
    halve: HashMap<i32, ID3D12PipelineState>,
    /// By eye, then as the effect's textures; None: the picture, the depth.
    textures: [Vec<Option<Arc<Tex>>>; 2],
    pictures: Vec<Picture>,
    lacks: Option<String>,
    /// By eye: its textures were cleared (what an effect keeps from frame to frame starts at zero).
    cleared: [bool; 2],
    constants: ID3D12Resource,
    mapped: usize,
    slot_size: u64,
    /// The views and the depth and pictures they were made for.
    views: Option<Views>,
}
// SAFETY: free-threaded D3D12 objects; the mapping is the buffer's own.
unsafe impl Send for Built {}
struct Views {
    heap: ID3D12DescriptorHeap,
    targets: ID3D12DescriptorHeap,
    /// [eye][technique][pass]: the first of its tables (two, for either picture read) and of its targets.
    passes: [Vec<Vec<(u32, u32)>>; 2],
    /// The halving's (source, target) of each texture with mips: [eye][texture] first of them.
    mips: [HashMap<usize, (u32, u32)>; 2],
    depth: usize,
}

enum Slot {
    Preparing(Receiver<Result<Box<Built>, String>>),
    Ready(Box<Built>),
    Failed(String),
}

struct State {
    device: ID3D12Device,
    /// The eye's, without sRGB.
    format: DXGI_FORMAT,
    width: u32,
    height: u32,
    shared: Arc<Shared>,
    colors: [ID3D12Resource; 2],
    /// The pictures' targets: plain, then sRGB.
    color_targets: ID3D12DescriptorHeap,
    depth: [Option<ID3D12Resource>; 2],
    slots: Vec<(Arc<File>, Slot)>,
    /// What the first eye ran, for the second to run the same.
    plan: Vec<(usize, usize)>,
    begun: Instant,
    last: Instant,
    frame_ms: f32,
    frame: u64,
}

fn srgb_of(format: DXGI_FORMAT) -> DXGI_FORMAT {
    match format {
        DXGI_FORMAT_R8G8B8A8_UNORM => DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
        DXGI_FORMAT_B8G8R8A8_UNORM => DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
        f => f,
    }
}
fn typeless(format: DXGI_FORMAT) -> DXGI_FORMAT {
    match format {
        DXGI_FORMAT_R8G8B8A8_UNORM => DXGI_FORMAT_R8G8B8A8_TYPELESS,
        DXGI_FORMAT_B8G8R8A8_UNORM => DXGI_FORMAT_B8G8R8A8_TYPELESS,
        DXGI_FORMAT_R10G10B10A2_UNORM => DXGI_FORMAT_R10G10B10A2_TYPELESS,
        f => f,
    }
}
fn texture_format(name: &str) -> Result<DXGI_FORMAT, String> {
    Ok(match name {
        "R8" => DXGI_FORMAT_R8_UNORM,
        "RG8" => DXGI_FORMAT_R8G8_UNORM,
        "RGBA8" => DXGI_FORMAT_R8G8B8A8_UNORM,
        "RGB10A2" => DXGI_FORMAT_R10G10B10A2_UNORM,
        "R16" => DXGI_FORMAT_R16_UNORM,
        "RG16" => DXGI_FORMAT_R16G16_UNORM,
        "RGBA16" => DXGI_FORMAT_R16G16B16A16_UNORM,
        "R16F" => DXGI_FORMAT_R16_FLOAT,
        "RG16F" => DXGI_FORMAT_R16G16_FLOAT,
        "RGBA16F" => DXGI_FORMAT_R16G16B16A16_FLOAT,
        "R32F" => DXGI_FORMAT_R32_FLOAT,
        "RG32F" => DXGI_FORMAT_R32G32_FLOAT,
        "RGBA32F" => DXGI_FORMAT_R32G32B32A32_FLOAT,
        _ => return Err(format!("the texture format {name} is not read")),
    })
}

const HALVE: &str = "
Texture2D<float4> t : register(t0);
float4 VS(uint id : SV_VertexID) : SV_Position { return float4(id == 2 ? 3.0 : -1.0, id == 1 ? -3.0 : 1.0, 0.0, 1.0); }
float4 PS(float4 p : SV_Position) : SV_Target {
    uint w, h; t.GetDimensions(w, h);
    int2 a = int2(p.xy) * 2, last = int2(w, h) - 1;
    return (t.Load(int3(min(a, last), 0)) + t.Load(int3(min(a + int2(1, 0), last), 0))
        + t.Load(int3(min(a + int2(0, 1), last), 0)) + t.Load(int3(min(a + int2(1, 1), last), 0))) * 0.25;
}";

/// Root: b0 the uniforms, a table of the effect's textures, its samplers in the signature.
fn root_signature(device: &ID3D12Device, textures: u32, states: &[SamplerState]) -> Result<ID3D12RootSignature, String> {
    let range = D3D12_DESCRIPTOR_RANGE { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV, NumDescriptors: textures.max(1), ..Default::default() };
    let parameters = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_CBV,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR::default() },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: &range },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
    ];
    let address = |name: &str| match name {
        "MIRROR" => D3D12_TEXTURE_ADDRESS_MODE_MIRROR,
        "BORDER" => D3D12_TEXTURE_ADDRESS_MODE_BORDER,
        "WRAP" | "REPEAT" => D3D12_TEXTURE_ADDRESS_MODE_WRAP,
        _ => D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    };
    let samplers: Vec<D3D12_STATIC_SAMPLER_DESC> = states
        .iter()
        .enumerate()
        .map(|(n, s)| D3D12_STATIC_SAMPLER_DESC {
            // D3D12_FILTER's bits: linear mip 1, mag 4, min 16.
            Filter: D3D12_FILTER(!s.point[2] as i32 | (!s.point[1] as i32) << 2 | (!s.point[0] as i32) << 4),
            AddressU: address(&s.address[0]),
            AddressV: address(&s.address[1]),
            AddressW: address(&s.address[2]),
            BorderColor: D3D12_STATIC_BORDER_COLOR_TRANSPARENT_BLACK,
            MaxLOD: D3D12_FLOAT32_MAX,
            ShaderRegister: n as u32,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        })
        .collect();
    let desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: 2,
        pParameters: parameters.as_ptr(),
        NumStaticSamplers: samplers.len() as u32,
        pStaticSamplers: samplers.as_ptr(),
        Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
    };
    let (mut blob, mut errors): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    // SAFETY: the descriptions above outlive the calls.
    unsafe {
        D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, Some(&mut errors)).map_err(|_| blob_text(&errors))?;
        let blob = blob.ok_or("no root signature")?;
        device
            .CreateRootSignature(0, core::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize()))
            .map_err(|e| e.message())
    }
}
/// `picture`: it draws the eye's picture, whose alpha stays as it was (some effects leave none).
fn pipeline(device: &ID3D12Device, root: &ID3D12RootSignature, vs: &ID3DBlob, ps: &ID3DBlob, formats: &[DXGI_FORMAT], picture: bool) -> Result<ID3D12PipelineState, String> {
    let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        // SAFETY: borrowed for the call, without a reference of its own.
        pRootSignature: unsafe { core::mem::transmute_copy(root) },
        VS: bytecode(vs),
        PS: bytecode(ps),
        PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        NumRenderTargets: formats.len() as u32,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        SampleMask: u32::MAX,
        ..Default::default()
    };
    desc.RTVFormats[..formats.len()].copy_from_slice(formats);
    desc.RasterizerState.FillMode = D3D12_FILL_MODE_SOLID;
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    for target in &mut desc.BlendState.RenderTarget {
        let alpha = if picture { D3D12_COLOR_WRITE_ENABLE_ALPHA.0 } else { 0 };
        target.RenderTargetWriteMask = (D3D12_COLOR_WRITE_ENABLE_ALL.0 & !alpha) as u8;
    }
    // SAFETY: the description and its shaders outlive the call.
    unsafe { device.CreateGraphicsPipelineState(&desc) }.map_err(|e| e.message())
}

/// The picture a texture holds, from the player's folders: under its own name, or one that ends as it does after its
/// last "_" (a set of pictures renamed as a whole).
fn picture_path(folders: &[PathBuf], name: &str) -> Option<PathBuf> {
    if let Some(p) = folders.iter().map(|f| f.join(name)).find(|p| p.is_file()) {
        return Some(p);
    }
    let end = |n: &str| n.rsplit_once('_').map(|(_, e)| e.to_ascii_lowercase());
    let wanted = end(name)?;
    let files = folders.iter().filter_map(|f| std::fs::read_dir(f).ok()).flatten().flatten();
    files.map(|f| f.path()).find(|p| p.file_name().and_then(|n| n.to_str()).and_then(end).as_ref() == Some(&wanted))
}

fn build(device: &ID3D12Device, file: &File, format: DXGI_FORMAT, size: (u32, u32), shared: &Shared) -> Result<Built, String> {
    let bits = if format == DXGI_FORMAT_R10G10B10A2_UNORM { 10 } else { 8 };
    let effect = fx_source::load(&file.path, &file.includes, &file.defines, size, bits)?;
    let root = root_signature(device, effect.samplers.len() as u32, &effect.states)?;
    let formats: Vec<DXGI_FORMAT> = effect.textures.iter().map(|t| texture_format(&t.format)).collect::<Result<_, _>>()?;

    let mut shaders: HashMap<(String, bool), ID3DBlob> = HashMap::new();
    let mut techniques = Vec::new();
    for t in &effect.techniques {
        let mut passes = Vec::new();
        for p in &t.passes {
            for (entry, vertex) in [(&p.vs, true), (&p.ps, false)] {
                if !shaders.contains_key(&(entry.clone(), vertex)) {
                    let code = fx_source::compile(&effect.hlsl, entry, vertex).map_err(|why| format!("{entry}: {why}"))?;
                    shaders.insert((entry.clone(), vertex), code);
                }
            }
            let into: Vec<DXGI_FORMAT> = if p.targets.is_empty() {
                vec![if p.srgb_write { srgb_of(format) } else { format }]
            } else {
                p.targets.iter().map(|t| formats[*t]).collect()
            };
            passes.push(PassMade {
                pipeline: pipeline(device, &root, &shaders[&(p.vs.clone(), true)], &shaders[&(p.ps.clone(), false)], &into, p.targets.is_empty()).map_err(|why| format!("{}: {why}", p.ps))?,
                targets: p.targets.clone(),
                srgb_write: p.srgb_write,
                fixed: !p.targets.is_empty() && p.targets.iter().all(|t| effect.textures[*t].fixed),
            });
        }
        techniques.push(passes);
    }
    let mut halve = HashMap::new();
    for (t, f) in effect.textures.iter().zip(&formats) {
        if t.mips > 1 && !halve.contains_key(&f.0) {
            let (vs, ps) = (fx_source::compile(HALVE, "VS", true)?, fx_source::compile(HALVE, "PS", false)?);
            halve.insert(f.0, pipeline(device, &root, &vs, &ps, &[*f], false)?);
        }
    }

    let mut textures = [Vec::new(), Vec::new()];
    let mut lacks = None;
    let mut pictures = Vec::new();
    for (n, (t, f)) in effect.textures.iter().zip(&formats).enumerate() {
        if !t.semantic.is_empty() {
            textures.iter_mut().for_each(|eye| eye.push(None));
            continue;
        }
        let mut flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
        let mut content = None;
        if !t.file.is_empty() {
            flags = D3D12_RESOURCE_FLAG_NONE;
            let read = picture_path(&file.pictures, &t.file).ok_or_else(|| format!("{} is not there", t.file));
            match read.and_then(|p| crate::lut_file::picture(&p, t.width, t.height)) {
                Ok(texels) => content = Some(texels),
                Err(why) => lacks = Some(why),
            }
        }
        let make = |eye: usize| -> Result<Arc<Tex>, String> {
            // A picture is this effect's alone: another may give the same name another file.
            let owner = if t.file.is_empty() { t.name.clone() } else { format!("{}|{}", file.name, t.name) };
            let key = (owner, t.width, t.height, t.mips, f.0, eye);
            let mut all = shared.lock().unwrap_or_else(|p| p.into_inner());
            if t.file.is_empty() {
                if let Some(there) = all.get(&key).and_then(Weak::upgrade) {
                    return Ok(there);
                }
            }
            let mut desc = texture_desc(typeless(*f), t.width, t.height, flags);
            let most = 32 - t.width.max(t.height).leading_zeros();
            desc.MipLevels = t.mips.min(most) as u16;
            let state = if content.is_some() { D3D12_RESOURCE_STATE_COPY_DEST } else { READ };
            let clear = t.file.is_empty().then_some((*f, [0.0; 4]));
            let made = resource_cleared_to(device, D3D12_HEAP_TYPE_DEFAULT, &desc, state, clear).ok_or_else(|| format!("the texture {} was not made", t.name))?;
            let tex = Arc::new(Tex { resource: made, format: *f, width: t.width, height: t.height, mips: u32::from(desc.MipLevels) });
            all.insert(key, Arc::downgrade(&tex));
            Ok(tex)
        };
        let first = make(0)?;
        let second = if t.fixed || !t.file.is_empty() { first.clone() } else { make(1)? };
        if let Some(texels) = content {
            let (upload, layout) = upload_of(device, &first.resource, &texels, t.width).ok_or("the picture's upload was not made")?;
            pictures.push(Picture { texture: n, upload, layout });
        }
        textures[0].push(Some(first));
        textures[1].push(Some(second));
    }

    let slot_size = (effect.uniforms.len().max(1) as u64 * 16).next_multiple_of(256);
    let constants = resource(device, D3D12_HEAP_TYPE_UPLOAD, &buffer_desc(slot_size * FRAMES, D3D12_RESOURCE_FLAG_NONE), D3D12_RESOURCE_STATE_GENERIC_READ)
        .ok_or("the uniforms' buffer was not made")?;
    let mut mapped: *mut c_void = core::ptr::null_mut();
    // SAFETY: an upload buffer, mapped for its life.
    unsafe { constants.Map(0, None, Some(&mut mapped)) }.map_err(|e| e.message())?;
    Ok(Built { effect, root, techniques, halve, textures, pictures, lacks, cleared: [false; 2], constants, mapped: mapped as usize, slot_size, views: None })
}
/// RGBA8 texels in a buffer laid out for `texture`.
fn upload_of(device: &ID3D12Device, texture: &ID3D12Resource, texels: &[[u8; 4]], width: u32) -> Option<(ID3D12Resource, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)> {
    let (mut layout, mut total) = (D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(), 0u64);
    // SAFETY: the texture's own description, out-parameters on the stack; the buffer mapped whole, rows within its pitch.
    unsafe {
        device.GetCopyableFootprints(&texture.GetDesc(), 0, 1, 0, Some(&mut layout), None, None, Some(&mut total));
        let upload = resource(device, D3D12_HEAP_TYPE_UPLOAD, &buffer_desc(total, D3D12_RESOURCE_FLAG_NONE), D3D12_RESOURCE_STATE_GENERIC_READ)?;
        let mut p: *mut c_void = core::ptr::null_mut();
        upload.Map(0, None, Some(&mut p)).ok()?;
        for (y, row) in texels.chunks_exact(width as usize).enumerate() {
            let at = p.cast::<u8>().add(layout.Offset as usize + y * layout.Footprint.RowPitch as usize);
            core::ptr::copy_nonoverlapping(row.as_ptr().cast::<u8>(), at, row.len() * 4);
        }
        upload.Unmap(0, None);
        Some((upload, layout))
    }
}

impl Built {
    /// The views of everything the passes read and draw, for these pictures and depths.
    fn make_views(&mut self, device: &ID3D12Device, format: DXGI_FORMAT, colors: &[ID3D12Resource; 2], depth: &[Option<ID3D12Resource>; 2]) -> Option<()> {
        let e = &self.effect;
        let table = e.samplers.len().max(1) as u32;
        let passes: u32 = self.techniques.iter().map(|t| t.len() as u32).sum();
        let halvings: u32 = self.textures.iter().flatten().flatten().map(|t| t.mips - 1).sum();
        // The last table may be read past its end by its size: a table's room more.
        let views = heap(device, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 4 * passes * table + halvings + table, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE)?;
        let targets = heap(device, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 2 * passes * 4 + halvings + 1, D3D12_DESCRIPTOR_HEAP_FLAG_NONE)?;
        // SAFETY (whole body): the heaps above, written within their size; live resources.
        unsafe {
            let (view_step, target_step) = (
                device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize,
                device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize,
            );
            let (view_start, target_start) = (views.GetCPUDescriptorHandleForHeapStart().ptr, targets.GetCPUDescriptorHandleForHeapStart().ptr);
            let (mut view_at, mut target_at) = (0u32, 0u32);
            let mut srv = |r: Option<&ID3D12Resource>, format: DXGI_FORMAT, mip: u32, mips: u32| {
                let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: mip, MipLevels: mips, ..Default::default() } },
                };
                device.CreateShaderResourceView(r, Some(&desc), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: view_start + view_at as usize * view_step });
                view_at += 1;
                view_at - 1
            };
            let mut rtv = |r: &ID3D12Resource, format: DXGI_FORMAT, mip: u32| {
                let desc = D3D12_RENDER_TARGET_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_RTV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D12_RENDER_TARGET_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_RTV { MipSlice: mip, PlaneSlice: 0 } },
                };
                device.CreateRenderTargetView(r, Some(&desc), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: target_start + target_at as usize * target_step });
                target_at += 1;
                target_at - 1
            };
            let mut made: [Vec<Vec<(u32, u32)>>; 2] = Default::default();
            let mut mips: [HashMap<usize, (u32, u32)>; 2] = Default::default();
            for eye in 0..2 {
                for technique in &self.techniques {
                    let mut firsts = Vec::new();
                    for pass in technique {
                        let mut first = u32::MAX;
                        for color in colors {
                            for s in &e.samplers {
                                let pick = |f: DXGI_FORMAT| if s.srgb { srgb_of(f) } else { f };
                                let at = match (&self.textures[eye][s.texture], e.textures[s.texture].semantic.as_str()) {
                                    // A texture is not read by the pass that draws it.
                                    (Some(t), _) if pass.targets.contains(&s.texture) => srv(None, pick(t.format), 0, 1),
                                    (Some(t), _) => srv(Some(&t.resource), pick(t.format), 0, t.mips),
                                    (None, "COLOR") => srv(Some(color), pick(format), 0, 1),
                                    (None, "DEPTH") => srv(depth[eye].as_ref(), DEPTH_FORMAT, 0, 1),
                                    _ => srv(None, format, 0, 1),
                                };
                                first = first.min(at);
                            }
                        }
                        let mut target = u32::MAX;
                        for t in &pass.targets {
                            let t = self.textures[eye][*t].as_ref()?;
                            target = target.min(rtv(&t.resource, t.format, 0));
                        }
                        firsts.push((if first == u32::MAX { 0 } else { first }, target));
                    }
                    made[eye].push(firsts);
                }
                for (n, t) in self.textures[eye].iter().enumerate() {
                    let Some(t) = t.as_ref().filter(|t| t.mips > 1) else { continue };
                    let mut first = None;
                    for mip in 1..t.mips {
                        let pair = (srv(Some(&t.resource), t.format, mip - 1, 1), rtv(&t.resource, t.format, mip));
                        first.get_or_insert(pair);
                    }
                    mips[eye].insert(n, first?);
                }
            }
            let depth = depth[0].as_ref().map_or(0, |d| d.as_raw() as usize) ^ depth[1].as_ref().map_or(0, |d| d.as_raw() as usize).rotate_left(1);
            self.views = Some(Views { heap: views, targets, passes: made, mips, depth });
        }
        Some(())
    }
    /// The uniforms' values into the frame's slot.
    fn write(&self, frame: u64, values: &[[f32; 4]], clock: (f32, f32)) {
        let mut out = vec![[0u32; 4]; self.effect.uniforms.len()];
        for (n, u) in self.effect.uniforms.iter().enumerate() {
            let mut v = values.get(n).copied().unwrap_or(u.default);
            match u.source() {
                Some("timer") => v[0] = clock.0,
                Some("frametime") => v[0] = clock.1,
                Some("framecount") => v[0] = (frame % (1 << 24)) as f32,
                Some(_) => v = [0.0; 4],
                None => {}
            }
            out[n] = v.map(|v| match u.kind {
                Kind::Float => v.to_bits(),
                Kind::Int => v.round() as i32 as u32,
                Kind::Bool => (v != 0.0) as u32,
            });
        }
        // SAFETY: the slot lies in the mapped buffer (`build`), read by no frame still on the GPU (`FRAMES`).
        unsafe {
            let at = (self.mapped as *mut u8).add((frame % FRAMES * self.slot_size) as usize);
            core::ptr::copy_nonoverlapping(out.as_ptr().cast::<u8>(), at, out.len() * 16);
        }
    }
}

fn sub(mut b: D3D12_RESOURCE_BARRIER, mip: u32) -> D3D12_RESOURCE_BARRIER {
    // SAFETY: a transition's barrier; the field is plain data.
    unsafe { (*b.Anonymous.Transition).Subresource = mip };
    b
}

/// The eye the shaders run on: its picture, `state` before and after.
pub struct Eye<'a> {
    pub picture: &'a ID3D12Resource,
    pub state: D3D12_RESOURCE_STATES,
    pub first: bool,
    pub depth: Option<Depth<'a>>,
}

impl State {
    fn new(device: &ID3D12Device, format: DXGI_FORMAT, width: u32, height: u32) -> Option<State> {
        let desc = texture_desc(typeless(format), width, height, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
        let color = || resource(device, D3D12_HEAP_TYPE_DEFAULT, &desc, READ);
        let colors = [color()?, color()?];
        let color_targets = heap(device, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 4, D3D12_DESCRIPTOR_HEAP_FLAG_NONE)?;
        // SAFETY: the heap's four slots, live resources.
        unsafe {
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize;
            let start = color_targets.GetCPUDescriptorHandleForHeapStart().ptr;
            for n in 0..4 {
                let desc = D3D12_RENDER_TARGET_VIEW_DESC {
                    Format: if n < 2 { format } else { srgb_of(format) },
                    ViewDimension: D3D12_RTV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                };
                device.CreateRenderTargetView(&colors[n % 2], Some(&desc), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + n * step });
            }
        }
        let now = Instant::now();
        Some(State {
            device: device.clone(),
            format,
            width,
            height,
            shared: Default::default(),
            colors,
            color_targets,
            depth: [None, None],
            slots: Vec::new(),
            plan: Vec::new(),
            begun: now,
            last: now,
            frame_ms: 11.0,
            frame: 0,
        })
    }
    /// The files asked for, prepared or on their way; the others let go.
    fn follow(&mut self, files: &[Arc<File>]) {
        self.slots.retain(|(f, _)| files.contains(f));
        for f in files {
            if self.slots.iter().any(|(s, _)| s == f) {
                continue;
            }
            let (send, receive) = channel();
            let (device, file, format, size, shared) = (self.device.clone(), f.clone(), self.format, (self.width, self.height), self.shared.clone());
            std::thread::spawn(move || {
                let _ = send.send(build(&device, &file, format, size, &shared).map(Box::new));
            });
            self.slots.push((f.clone(), Slot::Preparing(receive)));
        }
        for (file, slot) in &mut self.slots {
            let Slot::Preparing(wait) = slot else { continue };
            *slot = match wait.try_recv() {
                Ok(Ok(built)) => {
                    log!("[ultimate] shader {} ready: {} textures\n", file.name, built.effect.textures.len());
                    Slot::Ready(built)
                }
                Ok(Err(why)) => {
                    log!("[ultimate] shader {}: {why}\n", file.name);
                    Slot::Failed(why)
                }
                Err(TryRecvError::Disconnected) => Slot::Failed("it could not be prepared".into()),
                Err(TryRecvError::Empty) => continue,
            };
        }
    }
    /// The eye's depth kept in a texture of its own: whether there is one.
    fn take_depth(&mut self, list: &ID3D12GraphicsCommandList, eye: usize, depth: &Depth) -> bool {
        // SAFETY (whole body): live resources on the caller's recording list, in the states `Depth` and `State` name.
        unsafe {
            let from = depth.texture.GetDesc();
            if from.Format != DEPTH_FORMAT || from.MipLevels != 1 || from.DepthOrArraySize != 1 {
                return false;
            }
            let fits = self.depth[eye].as_ref().is_some_and(|d| {
                let d = d.GetDesc();
                (d.Width, d.Height) == (from.Width, from.Height)
            });
            if !fits {
                let desc = texture_desc(DEPTH_FORMAT, from.Width as u32, from.Height, D3D12_RESOURCE_FLAG_NONE);
                self.depth[eye] = resource(&self.device, D3D12_HEAP_TYPE_DEFAULT, &desc, READ);
            }
            let Some(to) = &self.depth[eye] else { return false };
            if !crate::command_resources::keep(list, &[to.as_raw(), depth.texture.as_raw()]) {
                return false;
            }
            let there = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
            list.ResourceBarrier(&[transition(depth.texture, there, D3D12_RESOURCE_STATE_COPY_SOURCE), transition(to, READ, D3D12_RESOURCE_STATE_COPY_DEST)]);
            list.CopyResource(to, depth.texture);
            list.ResourceBarrier(&[transition(depth.texture, D3D12_RESOURCE_STATE_COPY_SOURCE, there), transition(to, D3D12_RESOURCE_STATE_COPY_DEST, READ)]);
        }
        true
    }
    /// The first eye's part: what runs this frame, and the uniforms.
    fn begin(&mut self, run: &Run, depth: bool) {
        self.follow(&run.files);
        let now = Instant::now();
        self.frame_ms += (now.duration_since(self.last).as_secs_f32().min(0.25) * 1000.0 - self.frame_ms) * 0.2;
        self.last = now;
        self.frame += 1;
        let clock = (now.duration_since(self.begun).as_secs_f32() * 1000.0, self.frame_ms);
        self.plan.clear();
        for (file, technique) in &run.steps {
            let Some(n) = run.files.get(*file).and_then(|f| self.slots.iter().position(|(s, _)| s == f)) else { continue };
            let Slot::Ready(b) = &self.slots[n].1 else { continue };
            if b.techniques.get(*technique).is_some_and(|t| !t.is_empty()) && (depth || !b.effect.needs_depth()) {
                self.plan.push((n, *technique));
            }
        }
        for (f, values) in run.files.iter().zip(&run.values) {
            if let Some((_, Slot::Ready(b))) = self.slots.iter().find(|(s, _)| s == f) {
                b.write(self.frame, values, clock);
            }
        }
    }
    /// The plan on an eye; false when nothing was recorded.
    fn eye(&mut self, list: &ID3D12GraphicsCommandList, eye: &Eye) -> bool {
        let side = !eye.first as usize;
        if self.plan.is_empty() {
            return false;
        }
        let depth_id = self.depth[0].as_ref().map_or(0, |d| d.as_raw() as usize) ^ self.depth[1].as_ref().map_or(0, |d| d.as_raw() as usize).rotate_left(1);
        let mut kept = vec![eye.picture.as_raw(), self.colors[0].as_raw(), self.colors[1].as_raw()];
        let mut used: Vec<usize> = self.plan.iter().map(|(n, _)| *n).collect();
        used.sort();
        used.dedup();
        for n in &used {
            let Slot::Ready(b) = &mut self.slots[*n].1 else { return false };
            let stale = b.views.as_ref().is_none_or(|v| b.effect.needs_depth() && v.depth != depth_id);
            if stale && b.make_views(&self.device, self.format, &self.colors, &self.depth).is_none() {
                return false;
            }
            let v = b.views.as_ref().unwrap();
            kept.extend([v.heap.as_raw(), b.root.as_raw(), b.constants.as_raw()]);
            kept.extend(b.textures[side].iter().flatten().map(|t| t.resource.as_raw()));
            kept.extend(b.techniques.iter().flatten().map(|p| p.pipeline.as_raw()));
            kept.extend(b.halve.values().map(|p| p.as_raw()));
            kept.extend(b.pictures.iter().map(|p| p.upload.as_raw()));
        }
        kept.extend(self.depth.iter().flatten().map(|d| d.as_raw()));
        if !crate::command_resources::keep(list, &kept) {
            return false;
        }
        // SAFETY (whole body): the caller's recording list; live resources of this pass, resting in READ; `picture` in
        // the state the caller names.
        unsafe {
            for n in &used {
                let Slot::Ready(b) = &mut self.slots[*n].1 else { continue };
                for p in b.pictures.drain(..) {
                    let Some(t) = &b.textures[0][p.texture] else { continue };
                    list.CopyTextureRegion(&location(&t.resource, None), 0, 0, 0, &location(&p.upload, Some(p.layout)), None);
                    list.ResourceBarrier(&[transition(&t.resource, D3D12_RESOURCE_STATE_COPY_DEST, READ)]);
                }
            }
            let (view_step, target_step) = (
                u64::from(self.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)),
                self.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize,
            );
            list.ResourceBarrier(&[
                transition(eye.picture, eye.state, D3D12_RESOURCE_STATE_COPY_SOURCE),
                transition(&self.colors[0], READ, D3D12_RESOURCE_STATE_COPY_DEST),
                transition(&self.colors[1], READ, D3D12_RESOURCE_STATE_COPY_DEST),
            ]);
            // Both: the passes draw no alpha.
            self.colors.iter().for_each(|c| list.CopyResource(c, eye.picture));
            list.ResourceBarrier(&self.colors.each_ref().map(|c| transition(c, D3D12_RESOURCE_STATE_COPY_DEST, READ)));
            list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            for n in &used {
                let Slot::Ready(b) = &mut self.slots[*n].1 else { continue };
                if core::mem::replace(&mut b.cleared[side], true) {
                    continue;
                }
                let v = b.views.as_ref().unwrap();
                for (pass, (_, first)) in b.techniques.iter().flatten().zip(v.passes[side].iter().flatten()) {
                    for (n, t) in pass.targets.iter().enumerate() {
                        let Some(tex) = b.textures[side][*t].as_ref().filter(|_| eye.first || !b.effect.textures[*t].fixed) else { continue };
                        let rtv = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: v.targets.GetCPUDescriptorHandleForHeapStart().ptr + (*first as usize + n) * target_step };
                        list.ResourceBarrier(&[transition(&tex.resource, READ, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
                        list.ClearRenderTargetView(rtv, &[0.0; 4], None);
                        list.ResourceBarrier(&[transition(&tex.resource, D3D12_RESOURCE_STATE_RENDER_TARGET, READ)]);
                    }
                }
            }
            let color_start = self.color_targets.GetCPUDescriptorHandleForHeapStart().ptr;
            // The one of `colors` that holds the picture.
            let mut now = 0usize;
            let area = |width: u32, height: u32| {
                list.RSSetViewports(&[D3D12_VIEWPORT { Width: width as f32, Height: height as f32, MaxDepth: 1.0, ..Default::default() }]);
                list.RSSetScissorRects(&[RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 }]);
            };
            for (n, technique) in &self.plan {
                let Slot::Ready(b) = &self.slots[*n].1 else { continue };
                let v = b.views.as_ref().unwrap();
                let table = |at: u32| D3D12_GPU_DESCRIPTOR_HANDLE { ptr: v.heap.GetGPUDescriptorHandleForHeapStart().ptr + u64::from(at) * view_step };
                let target = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: v.targets.GetCPUDescriptorHandleForHeapStart().ptr + at as usize * target_step };
                list.SetDescriptorHeaps(&[Some(v.heap.clone())]);
                list.SetGraphicsRootSignature(&b.root);
                list.SetGraphicsRootConstantBufferView(0, b.constants.GetGPUVirtualAddress() + self.frame % FRAMES * b.slot_size);
                for (pass, (first, first_target)) in b.techniques[*technique].iter().zip(&v.passes[side][*technique]) {
                    if pass.fixed && !eye.first {
                        continue;
                    }
                    list.SetPipelineState(&pass.pipeline);
                    list.SetGraphicsRootDescriptorTable(1, table(first + now as u32 * b.effect.samplers.len() as u32));
                    if pass.targets.is_empty() {
                        let into = now ^ 1;
                        list.ResourceBarrier(&[transition(&self.colors[into], READ, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
                        let rtv = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: color_start + (into + 2 * pass.srgb_write as usize) * target_step };
                        area(self.width, self.height);
                        list.OMSetRenderTargets(1, Some(&rtv), false, None);
                        list.DrawInstanced(3, 1, 0, 0);
                        list.ResourceBarrier(&[transition(&self.colors[into], D3D12_RESOURCE_STATE_RENDER_TARGET, READ)]);
                        now = into;
                        continue;
                    }
                    let into: Vec<&Tex> = pass.targets.iter().filter_map(|t| b.textures[side][*t].as_deref()).collect();
                    let there: Vec<_> = into.iter().map(|t| transition(&t.resource, READ, D3D12_RESOURCE_STATE_RENDER_TARGET)).collect();
                    list.ResourceBarrier(&there);
                    let rtvs: Vec<_> = (0..into.len() as u32).map(|n| target(first_target + n)).collect();
                    area(into[0].width, into[0].height);
                    list.OMSetRenderTargets(rtvs.len() as u32, Some(rtvs.as_ptr()), false, None);
                    list.DrawInstanced(3, 1, 0, 0);
                    let back: Vec<_> = into.iter().map(|t| transition(&t.resource, D3D12_RESOURCE_STATE_RENDER_TARGET, READ)).collect();
                    list.ResourceBarrier(&back);
                    for t in &pass.targets {
                        let (Some(tex), Some((source, into))) = (&b.textures[side][*t], v.mips[side].get(t)) else { continue };
                        list.SetPipelineState(&b.halve[&tex.format.0]);
                        for mip in 1..tex.mips {
                            list.ResourceBarrier(&[sub(transition(&tex.resource, READ, D3D12_RESOURCE_STATE_RENDER_TARGET), mip)]);
                            list.SetGraphicsRootDescriptorTable(1, table(source + mip - 1));
                            area((tex.width >> mip).max(1), (tex.height >> mip).max(1));
                            list.OMSetRenderTargets(1, Some(&target(into + mip - 1)), false, None);
                            list.DrawInstanced(3, 1, 0, 0);
                            list.ResourceBarrier(&[sub(transition(&tex.resource, D3D12_RESOURCE_STATE_RENDER_TARGET, READ), mip)]);
                        }
                    }
                }
            }
            list.ResourceBarrier(&[
                transition(&self.colors[now], READ, D3D12_RESOURCE_STATE_COPY_SOURCE),
                transition(eye.picture, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST),
            ]);
            list.CopyResource(eye.picture, &self.colors[now]);
            let mut back = vec![transition(&self.colors[now], D3D12_RESOURCE_STATE_COPY_SOURCE, READ)];
            if eye.state != D3D12_RESOURCE_STATE_COPY_DEST {
                back.push(transition(eye.picture, D3D12_RESOURCE_STATE_COPY_DEST, eye.state));
            }
            list.ResourceBarrier(&back);
        }
        true
    }
}

/// The shaders, their objects made for the device, the format and the eye's size.
pub struct Shaders {
    state: Mutex<Option<State>>,
    /// Kept apart from the state: the page asks while an eye is recorded.
    status: Mutex<Vec<(String, Status)>>,
}
impl Shaders {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Shaders {
        Shaders { state: Mutex::new(None), status: Mutex::new(Vec::new()) }
    }
    /// `run` on an eye, the first of a frame before the second, which gets what the first one got. False when the
    /// picture is left as it is.
    pub fn record(&self, device: &ID3D12Device, list: &ID3D12GraphicsCommandList, eye: &Eye, run: &Run) -> bool {
        // SAFETY: a live resource.
        let d = unsafe { eye.picture.GetDesc() };
        let format = color_view_format(d.Format);
        if format == DXGI_FORMAT_UNKNOWN || d.MipLevels != 1 || d.DepthOrArraySize != 1 || d.SampleDesc.Count != 1 {
            return false;
        }
        let (width, height) = (d.Width as u32, d.Height);
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let fits = state
            .as_ref()
            .is_some_and(|s| s.device.as_raw() == device.as_raw() && s.format == format && (s.width, s.height) == (width, height));
        if !fits {
            if !eye.first {
                return false;
            }
            *state = None;
            *state = State::new(device, format, width, height);
        }
        let Some(s) = state.as_mut() else { return false };
        let depth = eye.depth.as_ref().is_some_and(|d| s.take_depth(list, !eye.first as usize, d));
        if eye.first {
            s.begin(run, depth);
            let told = s.slots.iter().map(|(f, slot)| {
                let status = match slot {
                    Slot::Preparing(_) => Status::Preparing,
                    Slot::Failed(why) => Status::Failed(why.clone()),
                    Slot::Ready(b) if b.effect.needs_depth() && !depth => Status::NoDepth,
                    Slot::Ready(b) => b.lacks.clone().map_or(Status::Ready, Status::Lacks),
                };
                (f.name.clone(), status)
            });
            *self.status.lock().unwrap_or_else(|p| p.into_inner()) = told.collect();
        }
        s.eye(list, eye)
    }
    pub fn status(&self, file: &str) -> Option<Status> {
        let all = self.status.lock().unwrap_or_else(|p| p.into_inner());
        all.iter().find(|(name, _)| name == file).map(|(_, s)| s.clone())
    }
    /// All switched off: the textures given back (lists in flight keep theirs).
    pub fn release(&self) {
        *self.state.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.status.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }
}

#[cfg(all(test, feature = "bench"))]
mod tests {
    use super::*;
    use crate::bench::{Bench, Texture};
    use crate::fx_source::Preset;

    const RGBA: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

    /// Frames of two eyes through the shaders, each frame's effects waited for; the last frame's pictures.
    fn frames(bench: &mut Bench, shaders: &Shaders, eyes: [&[u8]; 2], (w, h): (u32, u32), run: &Run, depth: Option<&Texture>, count: usize) -> [Vec<u8>; 2] {
        let pictures: [Texture; 2] = [bench.target(RGBA, w, h), bench.target(RGBA, w, h)];
        let device = bench.device.clone();
        let mut done = 0;
        for _ in 0..2000 {
            bench.upload(&pictures[0], eyes[0]);
            bench.upload(&pictures[1], eyes[1]);
            bench.run(|list| {
                for (n, p) in pictures.iter().enumerate() {
                    let state = D3D12_RESOURCE_STATE_RENDER_TARGET;
                    let there = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
                    // SAFETY: the bench's list and textures.
                    unsafe {
                        if let Some(d) = depth {
                            list.ResourceBarrier(&[transition(&d.resource, D3D12_RESOURCE_STATE_COMMON, there)]);
                        }
                        let depth = depth.map(|d| Depth { texture: &d.resource });
                        shaders.record(&device, list, &Eye { picture: &p.resource, state, first: n == 0, depth }, run);
                    }
                    if let Some(d) = depth {
                        // SAFETY: as above.
                        unsafe { list.ResourceBarrier(&[transition(&d.resource, there, D3D12_RESOURCE_STATE_COMMON)]) };
                    }
                }
            });
            if run.files.iter().all(|f| shaders.status(&f.name).is_some_and(|s| s != Status::Preparing)) {
                done += 1;
                if done >= count {
                    break;
                }
            } else {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        [bench.read(&pictures[0]), bench.read(&pictures[1])]
    }
    fn file(name: &str, text: &str) -> Arc<File> {
        let dir = std::env::temp_dir().join("cvr_fx_test");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
        Arc::new(File { name: name.into(), path: dir.join(name), includes: Vec::new(), defines: Vec::new(), pictures: vec![dir] })
    }
    const COMMON: &str = "
texture Back : COLOR; sampler sBack { Texture = Back; MinFilter = POINT; MagFilter = POINT; };
void VS(in uint id : SV_VertexID, out float4 p : SV_Position, out float2 uv : TEXCOORD) {
    uv.x = (id == 2) ? 2.0 : 0.0; uv.y = (id == 1) ? 2.0 : 0.0; p = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1); }
";
    #[test]
    fn a_picture_goes_through_its_passes_in_order() {
        let mut bench = Bench::warp();
        let text = format!("{COMMON} uniform float Add = 0.0; uniform bool Swap = false;
float4 A(float4 p : SV_Position, float2 uv : TEXCOORD) : SV_Target {{ return tex2D(sBack, uv) + Add; }}
float4 B(float4 p : SV_Position, float2 uv : TEXCOORD) : SV_Target {{ float4 c = tex2D(sBack, uv); return Swap ? c.gbra : c; }}
technique T {{ pass {{ VertexShader = VS; PixelShader = A; }} pass {{ VertexShader = VS; PixelShader = B; }} }}
technique Off {{ pass {{ VertexShader = VS; PixelShader = A; }} }}");
        let f = file("order.fx", &text);
        let run = |steps, add: f32| Run { files: vec![f.clone()], steps, values: vec![vec![[add, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]]] };
        let picture: Vec<u8> = (0..32 * 16).flat_map(|n: u32| [n as u8 / 2, 90, 7, 255]).collect();
        let other: Vec<u8> = picture.iter().map(|v| v / 2 | 1).collect();
        let shaders = Shaders::new();
        let out = frames(&mut bench, &shaders, [&picture, &other], (32, 16), &run(vec![(0, 0)], 20.0 / 255.0), None, 1);
        for (out, was) in out.iter().zip([&picture, &other]) {
            for (o, w) in out.chunks_exact(4).zip(was.chunks_exact(4)) {
                assert_eq!(o[..3], [w[1].saturating_add(20), w[2].saturating_add(20), w[0].saturating_add(20)]);
            }
        }
        assert_eq!(frames(&mut bench, &shaders, [&picture, &other], (32, 16), &run(vec![], 0.0), None, 1)[0], picture);
    }
    /// What is measured on the scene is the first eye's for both; what follows the eye's size is each eye's own.
    #[test]
    fn a_measure_of_the_scene_is_the_same_for_both_eyes() {
        let mut bench = Bench::warp();
        let text = format!("{COMMON}
texture One {{ Width = 1; Height = 1; Format = RGBA32F; }}; sampler sOne {{ Texture = One; }};
texture Own {{ Width = BUFFER_WIDTH / 2; Height = BUFFER_HEIGHT / 2; Format = R16F; MipLevels = 3; }}; sampler sOwn {{ Texture = Own; }};
float4 M(float4 p : SV_Position, float2 uv : TEXCOORD) : SV_Target {{ return tex2Dlod(sBack, float4(0.5, 0.5, 0, 0)); }}
float O(float4 p : SV_Position, float2 uv : TEXCOORD) : SV_Target {{ return tex2D(sBack, uv).r; }}
float4 F(float4 p : SV_Position, float2 uv : TEXCOORD) : SV_Target {{ return float4(tex2D(sOne, uv).r, tex2Dlod(sOwn, float4(uv, 0, 2)).r, 0, 1); }}
technique T {{ pass {{ VertexShader = VS; PixelShader = M; RenderTarget = One; }} pass {{ VertexShader = VS; PixelShader = O; RenderTarget = Own; }} pass {{ VertexShader = VS; PixelShader = F; }} }}");
        let run = Run { files: vec![file("scene.fx", &text)], steps: vec![(0, 0)], values: vec![Vec::new()] };
        let flat = |v: u8| vec![v; 32 * 16 * 4];
        let out = frames(&mut bench, &Shaders::new(), [&flat(100), &flat(200)], (32, 16), &run, None, 2);
        assert_eq!((&out[0][..3], &out[1][..3]), (&[100, 100, 0][..], &[100, 200, 0][..]));
    }
    #[test]
    fn a_file_that_is_wrong_says_so_and_leaves_the_picture() {
        let mut bench = Bench::warp();
        let run = Run { files: vec![file("wrong.fx", "float4 A() : SV_Target { return nothing; } technique T { pass { VertexShader = A; PixelShader = A; } }")], steps: vec![(0, 0)], values: vec![Vec::new()] };
        let (shaders, picture) = (Shaders::new(), vec![77u8; 32 * 16 * 4]);
        assert_eq!(frames(&mut bench, &shaders, [&picture, &picture], (32, 16), &run, None, 1)[0], picture);
        assert!(matches!(shaders.status("wrong.fx"), Some(Status::Failed(why)) if why.contains("nothing")));
    }
    /// The machine's own files (CVR_FX_DIR), each technique by itself with the preset's values on a drawn street of
    /// lamps, a sky and a floor; the pictures left in CVR_FX_OUT as raw RGBA.
    #[test]
    fn the_files_of_this_machine_run() {
        let Ok(dir) = std::env::var("CVR_FX_DIR") else { return };
        if std::env::var_os("CVR_FX_DEBUG").is_some() {
            let mut debug: Option<ID3D12Debug> = None;
            // SAFETY: the debug layer asked for before the test's device.
            unsafe {
                D3D12GetDebugInterface(&mut debug).unwrap();
                debug.unwrap().EnableDebugLayer();
            }
        }
        let dir = PathBuf::from(dir);
        let mut bench = Bench::warp();
        let includes = vec![dir.join("Shaders/Shaders"), dir.join("Shaders")];
        let preset = Preset::parse(&std::fs::read_to_string(dir.join("Ultimate.ini")).unwrap());
        let (w, h) = (320u32, 256u32);
        let scene = |shift: i32| -> Vec<u8> {
            (0..h as i32).flat_map(|y| (0..w as i32).flat_map(move |x| {
                let (x, y) = (2 * x + shift, 2 * y);
                let mut c = if y < 200 { [60 + y / 4, 90 + y / 3, 150 + y / 4] } else { let k = if (x / 40 + y / 40) % 2 == 0 { 30 } else { 0 }; [70 + k, 60 + k, 50 + k] };
                if (x - 320).abs() < 70 && (120..400).contains(&y) { c = [150, 40, 45]; }
                if (x - 120).pow(2) + (y - 110).pow(2) < 400 { c = [255, 240, 190]; }
                [c[0] as u8, c[1] as u8, c[2] as u8, 255]
            })).collect()
        };
        let eyes = [scene(0), scene(12)];
        let depth = bench.texture(DXGI_FORMAT_R32_FLOAT, w / 2, h / 2, false);
        let far: Vec<u8> = (0..h as i32 / 2).flat_map(|y| (0..w as i32 / 2).flat_map(move |x| {
            let d: f32 = if (x - 80).abs() < 18 && (30..100).contains(&y) { 0.2 } else if y < 50 { 0.0 } else { (y - 49) as f32 / 100.0 };
            d.to_le_bytes()
        })).collect();
        bench.upload(&depth, &far);
        let out = std::env::var("CVR_FX_OUT").ok().map(PathBuf::from);
        let save = |name: &str, p: &[u8]| if let Some(o) = &out { std::fs::write(o.join(format!("{name}.rgba")), p).unwrap() };
        save("0_before", &eyes[0]);
        let mut names: Vec<_> = std::fs::read_dir(&includes[0]).unwrap().flatten().map(|f| f.file_name().into_string().unwrap()).filter(|n| n.ends_with(".fx")).collect();
        names.sort();
        let mut bad = 0;
        let mut all = Run::default();
        for name in names {
            let defines = preset.defines(&name);
            let f = Arc::new(File { path: includes[0].join(&name), includes: includes.clone(), defines: defines.clone(), pictures: vec![dir.join("Textures/Shaders")], name: name.clone() });
            let e = fx_source::load(&f.path, &includes, &defines, (w, h), 8).unwrap();
            let values: Vec<_> = e.uniforms.iter().map(|u| preset.uniform(&name, u).unwrap_or(u.default)).collect();
            for (n, t) in e.techniques.iter().enumerate() {
                let run = Run { files: vec![f.clone()], steps: vec![(0, n)], values: vec![values.clone()] };
                let shaders = Shaders::new();
                let p = frames(&mut bench, &shaders, [&eyes[0], &eyes[1]], (w, h), &run, Some(&depth), 5);
                let change = |a: &[u8], b: &[u8]| a.iter().zip(b).enumerate().filter(|(n, _)| n % 4 != 3).map(|(_, (a, b))| f64::from(a.abs_diff(*b))).sum::<f64>() / (w * h * 3) as f64;
                let status = shaders.status(&name);
                println!("{name} {}: {status:?}, mean change {:.2} / {:.2}", t.name, change(&p[0], &eyes[0]), change(&p[1], &eyes[1]));
                bad += matches!(status, Some(Status::Failed(_)) | None) as u32;
                assert!(p.iter().flatten().skip(3).step_by(4).all(|a| *a == 255), "the alpha");
                save(&t.name, &p[0]);
                if t.name != "FrameReturn" {
                    all.steps.push((all.files.len(), n));
                }
            }
            all.files.push(f);
            all.values.push(values);
        }
        let begun = Instant::now();
        let p = frames(&mut bench, &Shaders::new(), [&eyes[0], &eyes[1]], (w, h), &all, Some(&depth), 4);
        println!("all at once: {:.1}s", begun.elapsed().as_secs_f32());
        save("9_all", &p[0]);
        if let Ok(q) = bench.device.cast::<ID3D12InfoQueue>() {
            // SAFETY: the debug layer's own queue; each message read into a buffer of its size.
            unsafe {
                let mut told = std::collections::BTreeMap::new();
                for n in 0..q.GetNumStoredMessages() {
                    let mut size = 0usize;
                    let _ = q.GetMessage(n, None, &mut size);
                    let mut room = vec![0u64; size.div_ceil(8)];
                    let m = room.as_mut_ptr().cast::<D3D12_MESSAGE>();
                    if q.GetMessage(n, Some(m), &mut size).is_ok() && (*m).Severity.0 <= D3D12_MESSAGE_SEVERITY_WARNING.0 {
                        let text = std::ffi::CStr::from_ptr((*m).pDescription.cast()).to_string_lossy().into_owned();
                        told.entry((*m).ID.0).or_insert((text, 0)).1 += 1;
                    }
                }
                for (id, (text, n)) in told {
                    println!("D3D12 {id} x{n}: {}", text.chars().take(400).collect::<String>());
                }
            }
        }
        assert_eq!(bad, 0);
    }
    /// What each technique costs on this machine's GPU (CVR_FX_DIR, CVR_BENCH_GPU): both eyes of a headset's size, many
    /// times on one list, the empty list's time taken off.
    #[test]
    fn what_the_files_of_this_machine_cost() {
        let (Ok(dir), Some(_)) = (std::env::var("CVR_FX_DIR"), std::env::var_os("CVR_BENCH_GPU")) else { return };
        let (dir, mut bench) = (PathBuf::from(dir), Bench::warp());
        let includes = vec![dir.join("Shaders/Shaders"), dir.join("Shaders")];
        let preset = Preset::parse(&std::fs::read_to_string(dir.join("Ultimate.ini")).unwrap());
        let (w, h) = (2536u32, 2040u32);
        let picture = bench.target(RGBA, w, h);
        let depth = bench.texture(DXGI_FORMAT_R32_FLOAT, 1690, 1360, false);
        let device = bench.device.clone();
        let mut names: Vec<_> = std::fs::read_dir(&includes[0]).unwrap().flatten().map(|f| f.file_name().into_string().unwrap()).filter(|n| n.ends_with(".fx")).collect();
        names.sort();
        for name in names {
            let f = Arc::new(File { path: includes[0].join(&name), includes: includes.clone(), defines: preset.defines(&name), pictures: vec![dir.join("Textures/Shaders")], name: name.clone() });
            let e = fx_source::load(&f.path, &includes, &f.defines, (w, h), 8).unwrap();
            let values = vec![e.uniforms.iter().map(|u| preset.uniform(&name, u).unwrap_or(u.default)).collect()];
            let run = Run { files: vec![f], steps: (0..e.techniques.len()).map(|t| (0, t)).collect(), values };
            let shaders = Shaders::new();
            let mut go = |times: usize, run: &Run| {
                let begun = Instant::now();
                bench.run(|list| {
                    let there = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
                    // SAFETY: the bench's list and textures.
                    unsafe { list.ResourceBarrier(&[transition(&depth.resource, D3D12_RESOURCE_STATE_COMMON, there)]) };
                    for n in 0..2 * times {
                        let eye = Eye { picture: &picture.resource, state: D3D12_RESOURCE_STATE_RENDER_TARGET, first: n % 2 == 0, depth: Some(Depth { texture: &depth.resource }) };
                        shaders.record(&device, list, &eye, run);
                    }
                    // SAFETY: as above.
                    unsafe { list.ResourceBarrier(&[transition(&depth.resource, there, D3D12_RESOURCE_STATE_COMMON)]) };
                });
                begun.elapsed().as_secs_f64() * 1000.0
            };
            while !matches!(shaders.status(&name), Some(Status::Ready | Status::Lacks(_))) {
                go(1, &run);
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            go(20, &run);
            let few = (0..3).map(|_| go(5, &run)).fold(f64::MAX, f64::min);
            let many = (0..3).map(|_| go(25, &run)).fold(f64::MAX, f64::min);
            println!("COST {name}: {:.2} ms for both eyes", (many - few) / 20.0);
        }
    }
}
