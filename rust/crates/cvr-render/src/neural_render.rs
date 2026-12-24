//! DLSS 5 NEURAL RENDERING on each eye after the game's DLSS (formerly main's src/Render/NeuralRender.cpp, 2e123a4a3 and
//! 5fa0c8b57, adapted there from iPowerTech/cyberpunk-vr-port) -- experimental, off at every start.
//!
//! WHERE IT RIDES. A MinHook on the core NGX dispatcher, _nvngx.dll!NVSDK_NGX_D3D12_EvaluateFeature: Streamline's DLSS
//! reaches every evaluate through it. When the game's evaluate returns, its Output, MotionVectors and Depth are filled
//! and the command list is still recording, so NR and its colour codec are appended to the same list. The hooks go in
//! only once the switch is on (on_present); before that nothing here runs.
//!
//! THE MODEL IS DRIVEN DIRECTLY (2026-11-28). Asked through the core (CreateFeature 18 on _nvngx.dll) the runtime never
//! starts in this game -- 0xBAD0000B with NVIDIA's signed nvngx_dlssnr.dll as with a modified one. As OptiScaler's
//! DLSS-NR does it (tig3rmast3r/OptiScaler_DLSSNR_VR), the runtime is loaded and called by the port's helper
//! cyberpunkvrport\nvngx.dll_dlssnr.dll (crates/cvr-nr-forwarder; the runtime takes calls only from a module whose
//! path holds "nvngx.dll"), with the core's capability block as its parameters: Init_Ext once, then one feature per
//! DLSS handle and size, created in one frame and first evaluated in the next.
//!
//! PER EYE. Under engine stereo DLSS runs once per eye (engine_stereo_dlss.rs): the left eye writes its half of the
//! side-by-side output, the right eye a target of its own copied into its half afterwards. evaluating_areas says which
//! eye it is and where its output, depth and motion are in the resources NGX was given, so NR reads and writes that
//! eye's area only, with one NR feature (one history) per DLSS handle and size. An evaluate under engine stereo outside
//! an eye's is left alone; without engine stereo the whole resources are the one picture.
//!
//! ON A RADEON (2026-12-20) there is no DLSS and no NGX: the same pass runs after the game's FSR 3.1 / FSR 4 dispatch
//! instead (after_fsr, from upscaler_views.rs, the eyes' areas from foveated_fsr::upscaled), through the same helper, with
//! the AMD runtime cyberpunkvrport\amdnr\amdnr_core.dll in place of nvngx_dlssnr.dll: it exports the same NGX entries and
//! gives its own parameter blocks. The runtime follows the game's GPU, the attach point the game's upscaler: FSR on an
//! NVIDIA GPU takes NVIDIA's runtime. The settings page shown is the GPU's (amd_page).
//!
//! COLOUR. The model wants a display-encoded [0, 1] input; the game's output is scene-linear HDR (R11G11B10 float on 2.5,
//! RGBA16F before). The codec (rust/shaders/passes/src/neural_render.rs) tonemaps the eye's output into an SDR proxy
//! before NR and decodes the result back after, clamped against the original.
//!
//! The NGX calls that can fault -- the parameter object's getter on a foreign object, feature creation, evaluation and
//! release -- run inside cvr-engine's guarded range, through the dispatcher's own entries (the originals behind this
//! module's detours), so only NGX's frames are ever unwound.
#![allow(non_upper_case_globals, unsafe_op_in_unsafe_fn)]
use core::ffi::{c_char, c_void, CStr};
use core::mem::ManuallyDrop;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU8, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};

use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter3, IDXGIFactory4, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::WindowsProgramming::{GetPrivateProfileStringW, WritePrivateProfileStringW};

// ---- the exports: the switch and the model's knobs, live from the STEREO page; none saved -------------------------
// (a build that crashes with NR on cannot crash the next start)

/// THE SWITCH.
#[no_mangle]
pub static mut CyberpunkVR_NrEnable: i32 = 0;
/// The model's preset (applied when the feature is created) and style (0 natural, 1 cinematic).
#[no_mangle]
pub static mut CyberpunkVR_NrPreset: i32 = 0;
#[no_mangle]
pub static mut CyberpunkVR_NrStyle: i32 = 0;
/// THE MODEL'S KNOBS AS nvngx_dlssnr 310.9.16 TAKES THEM (the DLSS5 Visual Enhancer bridge's ranges and defaults): tone,
/// structure and skin strength 0..1, default 1. Intensity reaches the model as min(1, intensity); above 1 the decode
/// pushes the model's change further, at 0 it keeps the original. Skin structure acts only with the automatic mask.
#[no_mangle]
pub static mut CyberpunkVR_NrIntensity: f32 = 1.0;
#[no_mangle]
pub static mut CyberpunkVR_NrLocalTone: f32 = 1.0;
#[no_mangle]
pub static mut CyberpunkVR_NrLocalStructure: f32 = 1.0;
#[no_mangle]
pub static mut CyberpunkVR_NrSkinStructure: f32 = 1.0;
#[no_mangle]
pub static mut CyberpunkVR_NrAutoMask: i32 = 0;
/// The codec: the scene's paper white before the tonemap, and how much of the NR result replaces the original.
#[no_mangle]
pub static mut CyberpunkVR_NrPaperWhite: f32 = 1.0;
#[no_mangle]
pub static mut CyberpunkVR_NrColorStrength: f32 = 1.0;
/// Motion and depth. Scale base: 0 the vectors as they are, 1 the eye's DLSS scale times the render size (what DLSS
/// itself gets), 2 the same negated, 3 the output size; the multipliers fine-tune it. Depth: 0 the game's (reversed),
/// 1 not inverted, 2 inverted. Reset: no temporal history at all (a diagnostic).
#[no_mangle]
pub static mut CyberpunkVR_NrMVecScaleMode: i32 = 1;
#[no_mangle]
pub static mut CyberpunkVR_NrMotionScaleX: f32 = 1.0;
#[no_mangle]
pub static mut CyberpunkVR_NrMotionScaleY: f32 = 1.0;
#[no_mangle]
pub static mut CyberpunkVR_NrDepthConversion: i32 = 0;
#[no_mangle]
pub static mut CyberpunkVR_NrReset: i32 = 0;
/// One eye per frame (left on even Presents, right on odd): half the NR work, each eye's history at half rate.
#[no_mangle]
pub static mut CyberpunkVR_NrAlternateEyes: i32 = 0;
/// X2 PASS (experimental, the fork's): each eye's NR runs twice in the game's frame, the second on the first one's result,
/// before the eye goes on to the capture and frame generation. The second pass has an NR context of its own per eye --
/// its own feature and history (the same history fed the same frame twice would reproject it by motion that never
/// happened) -- so about as much video memory again and twice the NR GPU time. Not saved, like the switch above.
#[no_mangle]
pub static mut CyberpunkVR_NrDoublePass: i32 = 0;
/// THE WORKING SIZE (upstream 0.3.1's, off by default in the fork): the model runs on the eye, or its DFR region, scaled to
/// 100 / 75 / 50 / 25 % (0..3, WORK_SCALES) a side, so on that much less of it. Below 100 % the decode always puts the
/// model's change on the game's full-size picture (the ratio resolve below): the small picture itself is never shown.
#[no_mangle]
pub static mut CyberpunkVR_NrWorkScale: i32 = 0;
/// The ratio resolve at 100 % too (upstream's decode: the game's pixel times what the model changed), in place of the
/// fork's (the model's picture, held to 4 times the game's brightness).
#[no_mangle]
pub static mut CyberpunkVR_NrRatioResolve: i32 = 0;
/// The model's two textures in RGBA8 instead of RGBA16F: half their memory and bandwidth (back to RGBA16F when the
/// runtime refuses it).
#[no_mangle]
pub static mut CyberpunkVR_NrProxy8: i32 = 0;
/// Status. Fault: 0 none, 1 nvngx_dlssnr.dll missing, 2 an NGX export missing, 3 feature unavailable, 4 reserved,
/// 5 CreateFeature faulted, 6 the evaluate faulted, 7 an output format the codec does not read, 8 the hooks would not go
/// in, 9 the port's helper missing, 10 the runtime would not start, 11 the AMD runtime missing, 12 its model missing.
/// Disabled: a fault stopped NR (the menu's Retry clears both).
#[no_mangle]
pub static mut CyberpunkVR_NrArmed: i32 = 0;
#[no_mangle]
pub static mut CyberpunkVR_NrInited: i32 = 0;
#[no_mangle]
pub static mut CyberpunkVR_NrContexts: i32 = 0;
#[no_mangle]
pub static mut CyberpunkVR_NrDisabled: i32 = 0;
#[no_mangle]
pub static mut CyberpunkVR_NrFault: i32 = 0;
#[no_mangle]
pub static mut CyberpunkVR_NrCreateResult: u32 = 0;
#[no_mangle]
pub static mut CyberpunkVR_NrLastResult: u32 = 0;
/// NR passes, left / right (or the one picture).
#[no_mangle]
pub static mut CyberpunkVR_NrEvals: [u32; 2] = [0; 2];
#[no_mangle]
pub static mut CyberpunkVR_NrPassesPerSec: f32 = 0.0;
/// The game's Presents per second, NR passes per Present (mean) and the most passes one Present had, over a second.
#[no_mangle]
pub static mut CyberpunkVR_NrFrameStats: [f32; 3] = [0.0; 3];
/// GPU milliseconds of one pass, averaged over a second: left encode, NR, decode, then the same for the right eye.
#[no_mangle]
pub static mut CyberpunkVR_NrGpuMs: [f32; 6] = [0.0; 6];

macro_rules! get {
    ($name:ident) => {{
        // SAFETY: the module's export, alive for the process; read whole.
        #[allow(unused_unsafe)]
        let v = unsafe { core::ptr::read_volatile(&raw const $name) };
        v
    }};
}
macro_rules! put {
    ($name:ident, $value:expr) => {{
        let v = $value;
        // SAFETY: as get!.
        #[allow(unused_unsafe)]
        unsafe {
            core::ptr::write_volatile(&raw mut $name, v)
        }
    }};
}

extern "C" {
    /// The frame path's reports (F10 Diagnostics): the [nr] line beside the [xr*] and [fsr3] ones.
    static CyberpunkVR_XrRateLog: i32;
}

fn log(text: &str) {
    cvr_host::log::write(text);
}
fn fault(reason: i32) {
    put!(CyberpunkVR_NrFault, reason);
    put!(CyberpunkVR_NrDisabled, 1);
}

/// The core NGX modules. The per-feature DLLs (nvngx_dlss.dll, ...) are not the dispatcher -- foveated_dlss.rs hooks
/// nvngx_dlss.dll's own evaluate -- and are never touched here.
const NGX_MODULES: [PCWSTR; 2] = [w!("_nvngx.dll"), w!("nvngx.dll")];
const GUARD_FAULT_CREATE: u32 = 0xDEAD_0003;
const GUARD_FAULT_RELEASE: u32 = 0xDEAD_0004;

/// The AMD runtime, in the port's folder, and the model it runs: one of the two is enough (made on the player's PC from
/// their own nvngx_dlssnr.dll; never part of a package).
const AMD_CORE: &str = "amdnr\\amdnr_core.dll";
const AMD_MODELS: [&str; 2] = ["amdnr\\dlssnr-amd\\CC_SMALL_FP8.bin", "amdnr\\dlssnr-amd\\CC_SILVER_AARDWOLD.bin"];
const VENDOR_AMD: u32 = 0x1002;
/// The game runs on a Radeon: the AMD runtime.
fn amd_runtime() -> bool {
    crate::single_pass::game_vendor() == Some(VENDOR_AMD)
}
/// The AMD page instead of the DLSS 5 one: on a Radeon, or (TEST ONLY) with cvr_simulate_amd.txt beside the game's exe, where
/// the GPU's own runtime still does the work.
pub fn amd_page() -> bool {
    static SIMULATED: OnceLock<bool> = OnceLock::new();
    amd_runtime() || *SIMULATED.get_or_init(|| cvr_host::paths::test_marker("cvr_simulate_amd.txt"))
}
/// The settings page's number (0-based) and name.
pub const PAGE: i32 = 10;
pub fn page_name() -> &'static CStr {
    if amd_page() {
        c"AMDNR"
    } else {
        c"DLSS5-NR"
    }
}

/// The AMD runtime's settings file (it reads it again about once a second) and its networks as the page offers them:
/// [Network] Model, [CC_SMALL_FP8_OPTIMIZED] Layers.
const AMD_INI: &str = "amdnr\\dlssnr-amd.ini";
const AMD_NETWORKS: [(PCWSTR, PCWSTR); 3] =
    [(w!("CC_SMALL_FP8"), w!("0")), (w!("CC_SMALL_FP8_OPTIMIZED"), w!("0")), (w!("CC_SMALL_FP8_OPTIMIZED"), w!("2"))];
fn amd_ini() -> Vec<u16> {
    let path = cvr_host::paths::file(cvr_host::paths::Folder::Root, AMD_INI);
    path.as_os_str().to_string_lossy().encode_utf16().chain(Some(0)).collect()
}
/// The network chosen (an index into AMD_NETWORKS; another the file names counts as the first), read once.
static AMD_NETWORK: OnceLock<AtomicI32> = OnceLock::new();
fn amd_network() -> &'static AtomicI32 {
    AMD_NETWORK.get_or_init(|| {
        let ini = amd_ini();
        // SAFETY: NUL-terminated names and a buffer of its own length.
        let read = |section: PCWSTR, key: PCWSTR| unsafe {
            let mut text = [0u16; 64];
            let n = GetPrivateProfileStringW(section, key, w!(""), Some(&mut text), PCWSTR(ini.as_ptr()));
            String::from_utf16_lossy(&text[..n as usize])
        };
        let fast = read(w!("Network"), w!("Model")) == "CC_SMALL_FP8_OPTIMIZED";
        let light = read(w!("CC_SMALL_FP8_OPTIMIZED"), w!("Layers")) == "2";
        AtomicI32::new(if fast { 1 + i32::from(light) } else { 0 })
    })
}
fn set_amd_network(index: i32) {
    let Some((model, layers)) = AMD_NETWORKS.get(index as usize) else { return };
    let ini = amd_ini();
    let file = PCWSTR(ini.as_ptr());
    // SAFETY: NUL-terminated names.
    let written = unsafe {
        WritePrivateProfileStringW(w!("CC_SMALL_FP8_OPTIMIZED"), w!("Layers"), *layers, file)
            .and_then(|()| WritePrivateProfileStringW(w!("Network"), w!("Model"), *model, file))
    };
    if let Err(e) = written {
        log(&format!("[nr] the AMD runtime's {AMD_INI} could not be written: {e}\n"));
    }
    amd_network().store(index, Relaxed);
}
/// The AMD runtime's cvr_amdnr_status (tools/amdnr/amdnr_start.cpp): 0 the GPU not checked yet, 1 its network being built
/// (the seconds so far), 2 running, 3 no network for this GPU or driver.
static AMD_STATUS: AtomicUsize = AtomicUsize::new(0);
fn amd_status() -> Option<(i32, f32)> {
    let f = AMD_STATUS.load(Relaxed);
    if f == 0 {
        return None;
    }
    let mut seconds = 0.0f32;
    // SAFETY: the export of the runtime, loaded for the process's life.
    let state = unsafe { core::mem::transmute::<usize, extern "C" fn(*mut f32) -> i32>(f)(&mut seconds) };
    Some((state, seconds))
}

fn ngx_failed(r: u32) -> bool {
    r & 0xFFF0_0000 == 0xBAD0_0000
}

// ---- NGX's parameter object, by its measured vtable, not the SDK's declaration order --------------------------------
/// A parameter object of NGX's: the core's capability block. MSVC lays a class's overloads out in reverse: the eight
/// setters are void* (0), ID3D12Resource* (1), ID3D11Resource* (2), the two 32-bit integers (3, 4), double (5), float
/// (6), u64 (7), then the getters in the same order (8..15). The runtime reads a resource stored through slot 0 (a
/// pointer-sized value) and an integer through slot 3 -- what the working callers write (OptiScaler's DLSS-NR
/// forwarder); a resource through the typed setter (1) was left unset there.
#[derive(Clone, Copy)]
struct Params(*mut c_void);
impl Params {
    unsafe fn slot(&self, offset: usize) -> usize {
        let vtbl = *(self.0 as *const *const u8);
        *(vtbl.add(offset) as *const usize)
    }
    /// A pointer-sized value: a resource, or null.
    unsafe fn set_ptr(&self, name: &CStr, v: *mut c_void) {
        let f: extern "C" fn(*mut c_void, *const c_char, *mut c_void) = core::mem::transmute(self.slot(0x00));
        f(self.0, name.as_ptr(), v)
    }
    unsafe fn set_uint(&self, name: &CStr, v: u32) {
        let f: extern "C" fn(*mut c_void, *const c_char, u32) = core::mem::transmute(self.slot(0x18));
        f(self.0, name.as_ptr(), v)
    }
    unsafe fn set_float(&self, name: &CStr, v: f32) {
        let f: extern "C" fn(*mut c_void, *const c_char, f32) = core::mem::transmute(self.slot(0x30));
        f(self.0, name.as_ptr(), v)
    }
    /// The float getter (slot 14) into an 8-byte cell: what a getter of another type would write still fits.
    unsafe fn get_float_bits(&self, name: &CStr, out: &mut u64) -> u32 {
        let f: extern "C" fn(*mut c_void, *const c_char, *mut u64) -> u32 = core::mem::transmute(self.slot(0x70));
        f(self.0, name.as_ptr(), out)
    }
}

/// One bound resource of the game's evaluate and its description, the getter called on the foreign object inside the
/// guarded range. NGX's getter returns the stored pointer without a reference, and nothing is released.
unsafe fn read_resource(params: *const c_void, key: &CStr) -> Option<(ID3D12Resource, D3D12_RESOURCE_DESC)> {
    if params.is_null() {
        return None;
    }
    let vtbl = cvr_engine::code::read::<usize>(params as usize)?;
    let getter = cvr_engine::code::read::<usize>(vtbl + 0x48)?;
    let mut out: *mut c_void = core::ptr::null_mut();
    cvr_engine::code::guarded_call4(getter, params.cast_mut(), key.as_ptr().cast_mut().cast(), (&raw mut out).cast(), core::ptr::null_mut())?;
    let r = ID3D12Resource::from_raw_borrowed(&out)?.clone();
    let d = r.GetDesc();
    (d.Width != 0 && d.Height != 0).then_some((r, d))
}

/// Whether a float written through the setter (slot 6) reads back through the getter (slot 14): the block keeps floats
/// where this module writes them (the model's intensity and strengths are floats).
unsafe fn floats_round_trip(p: Params) -> bool {
    const PROBE: f32 = 0.375; // exact in binary
    p.set_float(c"DLSSNR.CvrFloatProbe", PROBE);
    let mut bits = 0u64;
    let r = p.get_float_bits(c"DLSSNR.CvrFloatProbe", &mut bits);
    !ngx_failed(r) && f32::from_bits(bits as u32) == PROBE
}

// ---- the colour codec -----------------------------------------------------------------------------------------------
/// Three descriptors a dispatch (t0, t1, u0), an encode, a decode and (DFR, a moving region) a motion shift a pass, four
/// passes a frame with the x2 pass: reused after 21 frames.
const CODEC_SLOTS: usize = 256;
const CODEC_STRIDE: usize = 3;
/// The codec's root constants (fsr3_shaders::CODEC's K, CodecParams in its order).
const CODEC_CONSTANTS: u32 = 16;
/// The decode's flags: the fork's decode (else the ratio resolve), and the model's size is the area's.
const CODEC_FORK: u32 = 1;
const CODEC_SAME_SIZE: u32 = 2;
/// How far the decode lets the brightness rise: the fork's decode, and the ratio resolve (upstream's value).
const FORK_MAX_LUMA: f32 = 4.0;
const RATIO_MAX_LUMA: f32 = 3.0;
/// Which of the codec's passes a dispatch runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CodecKind {
    Encode,
    Decode,
    /// DFR: a moving region's motion vectors with its move added (fsr3_shaders::NR_MOTION_SHIFT).
    Shift,
}
/// What a dispatch of the codec works on: the area in the eye's image and the model's size, the area's corner, paper white
/// and colour strength, then the decode's edge blend (its ramp in pixels, horizontal and vertical, and the edges it fades
/// in from: dfr::EDGE_*), its flags (CODEC_*) and the brightness limit. The shift takes the vectors' addition in
/// `paper_white`, `color_strength`'s places.
#[derive(Clone, Copy)]
struct CodecParams {
    area: [u32; 2],
    work: [u32; 2],
    offset: [u32; 2],
    paper_white: f32,
    color_strength: f32,
    feather: [f32; 2],
    edges: u32,
    flags: u32,
    max_luma: f32,
}
struct Codec {
    root: ID3D12RootSignature,
    encode: ID3D12PipelineState,
    decode: ID3D12PipelineState,
    /// None when it did not build: a moving region then starts the model's history again instead.
    shift: Option<ID3D12PipelineState>,
    heap: ID3D12DescriptorHeap,
    step: usize,
    ring: usize,
}
impl Codec {
    unsafe fn new(device: &ID3D12Device) -> Option<Self> {
        let ranges = [
            D3D12_DESCRIPTOR_RANGE { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV, NumDescriptors: 2, ..Default::default() },
            D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
                NumDescriptors: 1,
                OffsetInDescriptorsFromTableStart: 2,
                ..Default::default()
            },
        ];
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: CODEC_CONSTANTS },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 2, pDescriptorRanges: ranges.as_ptr() },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let linear = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D12_COMPARISON_FUNC_ALWAYS,
            MaxLOD: D3D12_FLOAT32_MAX,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: 2,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &linear,
            ..Default::default()
        };
        let (mut blob, mut error): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
        if D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, Some(&mut error)).is_err() {
            log("[nr] codec root signature failed\n");
            return None;
        }
        let blob = blob?;
        let Ok(root) = device.CreateRootSignature::<ID3D12RootSignature>(
            0,
            core::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize()),
        ) else {
            log("[nr] codec CreateRootSignature failed\n");
            return None;
        };
        // the HLSL (fsr3_shaders::CODEC), or the codec made from Rust (rust/shaders/passes/src/neural_render.rs) with
        // CVR_SHADER_RUST=1
        let make = |dxil: &'static [u8], source: &str, entry: &str| -> Option<ID3D12PipelineState> {
            let code = cvr_gpu::dxil::pick(dxil, || crate::fsr3_shaders::compile_cs(source, entry, "nr"))?;
            let p = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: core::mem::transmute_copy(&root),
                CS: code.bytecode(),
                ..Default::default()
            };
            device.CreateComputePipelineState::<ID3D12PipelineState>(&p).ok()
        };
        let (Some(encode), Some(decode)) = (
            make(cvr_gpu::dxil::NR_ENCODE_CS, crate::fsr3_shaders::CODEC, "Encode"),
            make(cvr_gpu::dxil::NR_DECODE_CS, crate::fsr3_shaders::CODEC, "Decode"),
        ) else {
            log("[nr] codec PSO failed\n");
            return None;
        };
        let shift = make(cvr_gpu::dxil::NR_MOTION_SHIFT_CS, crate::fsr3_shaders::NR_MOTION_SHIFT, "Shift");
        if shift.is_none() {
            log("[nr] the DFR motion shift did not build: a moving region restarts the history\n");
        }
        let hd = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: (CODEC_SLOTS * CODEC_STRIDE) as u32,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        };
        let Ok(heap) = device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&hd) else {
            log("[nr] codec heap failed\n");
            return None;
        };
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        log("[nr] codec ready\n");
        Some(Codec { root, encode, decode, shift, heap, step, ring: 0 })
    }

    /// One pass, `src` (SRV) -> `dst` (UAV), each viewed in its own format; the caller has them in those states. `shown` is
    /// what the model was given, for the ratio resolve (SRV).
    #[allow(clippy::too_many_arguments)]
    unsafe fn run(
        &mut self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        kind: CodecKind,
        src: &ID3D12Resource,
        src_format: DXGI_FORMAT,
        shown: Option<(&ID3D12Resource, DXGI_FORMAT)>,
        dst: &ID3D12Resource,
        dst_format: DXGI_FORMAT,
        p: CodecParams,
    ) {
        let pipeline = match kind {
            CodecKind::Encode => &self.encode,
            CodecKind::Decode => &self.decode,
            CodecKind::Shift => match &self.shift {
                Some(p) => p,
                None => return,
            },
        };
        let slot = (self.ring % CODEC_SLOTS) * CODEC_STRIDE;
        self.ring = self.ring.wrapping_add(1);
        let mut cpu = self.heap.GetCPUDescriptorHandleForHeapStart();
        let mut gpu = self.heap.GetGPUDescriptorHandleForHeapStart();
        cpu.ptr += slot * self.step;
        gpu.ptr += (slot * self.step) as u64;
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + i * self.step };
        // t1 is never left empty: the source again when there is nothing to put there
        for (i, (resource, format)) in [(src, src_format), shown.unwrap_or((src, src_format))].into_iter().enumerate() {
            let sv = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
            };
            device.CreateShaderResourceView(resource, Some(&sv), at(i));
        }
        let uv = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: dst_format,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV::default() },
        };
        device.CreateUnorderedAccessView(dst, None::<&ID3D12Resource>, Some(&uv), at(2));
        list.SetDescriptorHeaps(&[Some(self.heap.clone())]);
        list.SetComputeRootSignature(&self.root);
        list.SetPipelineState(pipeline);
        let k: [u32; CODEC_CONSTANTS as usize] = [
            p.area[0],
            p.area[1],
            p.work[0],
            p.work[1],
            p.offset[0],
            p.offset[1],
            p.paper_white.to_bits(),
            p.color_strength.to_bits(),
            p.feather[0].to_bits(),
            p.feather[1].to_bits(),
            p.edges,
            p.flags,
            p.max_luma.to_bits(),
            0,
            0,
            0,
        ];
        list.SetComputeRoot32BitConstants(0, CODEC_CONSTANTS, k.as_ptr().cast(), 0);
        list.SetComputeRootDescriptorTable(1, gpu);
        let size = if kind == CodecKind::Encode { p.work } else { p.area };
        list.Dispatch(size[0].div_ceil(8), size[1].div_ceil(8), 1);
    }
}

fn transition(list: &ID3D12GraphicsCommandList, resource: &ID3D12Resource, from: D3D12_RESOURCE_STATES, to: D3D12_RESOURCE_STATES) {
    crate::framegen_generator::barrier(list, Some(resource), from, to);
}
fn uav_barrier(list: &ID3D12GraphicsCommandList, resource: &ID3D12Resource) {
    let pointer = resource.as_raw();
    // SAFETY: the barrier borrows the resource's interface pointer for the call.
    unsafe {
        let b = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER { pResource: core::mem::transmute_copy(&pointer) }),
            },
        };
        list.ResourceBarrier(&[b]);
    }
}

// ---- NGX: its entries once, one NR feature per DLSS handle ---------------------------------------------------------
/// THE RUNTIME DRIVEN DIRECTLY. The core (the driver's _nvngx.dll) gives the parameter blocks -- its capability block,
/// which carries the callbacks a feature is built with (a block from AllocateParameters has none: CreateFeature 0xBAD0000B)
/// -- and the runtime itself, nvngx_dlssnr.dll, is called through the port's helper, nvngx.dll_dlssnr.dll in the port's
/// folder (crates/cvr-nr-forwarder: the runtime takes calls only from a module whose path holds "nvngx.dll"). Through
/// the core's own CreateFeature the runtime is never reached for this game: 0xBAD0000B with NVIDIA's signed runtime too.
#[derive(Clone, Copy, Default)]
struct Ngx {
    /// The core's NVSDK_NGX_D3D12_GetCapabilityParameters and DestroyParameters.
    capability: usize,
    destroy_params: usize,
    /// The helper's cvr_nr_init / create / evaluate / release.
    init: usize,
    create: usize,
    evaluate: usize,
    release: usize,
    /// The runtime's Init_Ext has answered success.
    started: bool,
}

/// The NGX application id the runtime is started with: the generic one the working direct callers pass (OptiScaler's).
const NR_APPLICATION_ID: u64 = 0x2448_0451;
/// The port's helper, in the port's folder.
const FORWARDER: &str = "nvngx.dll_dlssnr.dll";

/// One NR feature, its two textures (the SDR proxy in, the NR result out, both the model's working size) and the one
/// parameter block it was created with: the runtime ties the block to its feature, a fresh one at evaluate is
/// refused (0xBAD00005).
#[derive(Default)]
struct Context {
    handle: usize,
    /// 1: the x2 pass's second NR for this handle, with a history of its own.
    pass: usize,
    /// The Present count of its last pass (or of its creation).
    last: u32,
    feature: usize,
    params: usize,
    color: Option<ID3D12Resource>,
    output: Option<ID3D12Resource>,
    w: u32,
    h: u32,
    format: DXGI_FORMAT,
    broken: bool,
    /// Its first evaluate resets the history.
    fresh: bool,
    /// The Present count it was created in: its first evaluate waits for the next frame (a feature created and
    /// evaluated in one command list is how the working callers hung the GPU).
    created: u32,
    /// Another size or format of its handle and pass is wanted now (the DFR region's, the working size, or the game's output
    /// resized): released once idle, as one no longer wanted.
    superseded: bool,
    /// DFR: where its region was on the eye at its last pass (output pixels from the eye's corner), and the copy its
    /// motion vectors go through when the region has moved since (made at the first move).
    origin: [u32; 2],
    motion: Option<ID3D12Resource>,
}
/// A context no longer wanted (NR off, or the x2 pass off) is released when it has not run for this many Presents: its last
/// pass is that long finished on the GPU, and the video memory (about 0.7 GB each at 2536x2040) is the game's again.
const IDLE_FRAMES: u32 = 240;

/// Four timestamps a pass -- before the encode, before NR, after NR, after the decode -- resolved into a readback ring of
/// 16 frames. Present reads the frame recorded 8 Presents ago, long finished on the GPU, and averages a second of them
/// into CyberpunkVR_NrGpuMs: what the codec and the model cost, apart from the rest of the frame. A slot is a pass:
/// eye + 2 * pass (the x2 pass's second NR is slots 2 and 3).
const TIMER_FRAMES: u32 = 16;
const TIMER_STAMPS: u32 = 4;
const TIMER_SLOTS: usize = 4;
struct Timer {
    heap: ID3D12QueryHeap,
    readback: ID3D12Resource,
    ticks_to_ms: f64,
}
impl Timer {
    fn index(frame: u32, slot: usize, stamp: u32) -> u32 {
        ((frame % TIMER_FRAMES) * TIMER_SLOTS as u32 + slot as u32) * TIMER_STAMPS + stamp
    }
    unsafe fn new(device: &ID3D12Device) -> Option<Self> {
        // the frequency is a queue's; every queue of the adapter counts at the same rate
        let qd = D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() };
        let queue = device.CreateCommandQueue::<ID3D12CommandQueue>(&qd).ok()?;
        let frequency = queue.GetTimestampFrequency().ok().filter(|&f| f != 0)?;
        drop(queue);
        let count = TIMER_FRAMES * TIMER_SLOTS as u32 * TIMER_STAMPS;
        let hd = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: count, NodeMask: 0 };
        let mut heap: Option<ID3D12QueryHeap> = None;
        device.CreateQueryHeap(&hd, &mut heap).ok()?;
        let hp = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
        let rd = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: u64::from(count) * 8,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut readback: Option<ID3D12Resource> = None;
        device.CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut readback).ok()?;
        Some(Timer { heap: heap?, readback: readback?, ticks_to_ms: 1000.0 / frequency as f64 })
    }
    unsafe fn stamp(&self, list: &ID3D12GraphicsCommandList, frame: u32, slot: usize, stamp: u32) {
        list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, Self::index(frame, slot, stamp));
    }
    unsafe fn resolve(&self, list: &ID3D12GraphicsCommandList, frame: u32, slot: usize) {
        let first = Self::index(frame, slot, 0);
        list.ResolveQueryData(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, first, TIMER_STAMPS, &self.readback, u64::from(first) * 8);
        WRITTEN[(frame % TIMER_FRAMES) as usize].fetch_or(1 << slot, Relaxed);
    }
}
/// Per ring frame, a bit per slot whose pass was resolved.
static WRITTEN: [AtomicU8; TIMER_FRAMES as usize] = [const { AtomicU8::new(0) }; TIMER_FRAMES as usize];

struct State {
    ngx: Option<Ngx>,
    contexts: Vec<Context>,
    codec: Option<Codec>,
    codec_tried: bool,
    timer: Option<Timer>,
    timer_tried: bool,
    /// The adapter, for the [nr] line's VRAM (by its LUID: a reference to the game's device would outlive its teardown).
    luid: Option<LUID>,
    adapter: Option<(LUID, IDXGIAdapter3)>,
    // ReadTimes' and CountFrame's windows
    gpu_sum: [f64; 6],
    gpu_count: [u32; 2],
    gpu_window: u64,
    frame_window: u64,
    presents: u32,
    passes: u32,
    most: u32,
    evaluate_logs: u32,
    /// DFR: the foveated NR region's size as applied (a new one once it holds still), and each eye's region size as last
    /// logged (None: the whole eye; a move alone is not logged).
    crop_size: crate::dfr::Settle,
    crop_logged: [Option<Option<[u32; 2]>>; 2],
}
// SAFETY: the NGX handles and D3D12 objects are free-threaded; used under the lock.
unsafe impl Send for State {}
static STATE: Mutex<State> = Mutex::new(State {
    ngx: None,
    contexts: Vec::new(),
    codec: None,
    codec_tried: false,
    timer: None,
    timer_tried: false,
    luid: None,
    adapter: None,
    gpu_sum: [0.0; 6],
    gpu_count: [0; 2],
    gpu_window: 0,
    frame_window: 0,
    presents: 0,
    passes: 0,
    most: 0,
    evaluate_logs: 0,
    crop_size: crate::dfr::Settle::NEW,
    crop_logged: [None; 2],
});
fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}
static PRESENT_FRAME: AtomicU32 = AtomicU32::new(0);
/// The runtime refused RGBA8 textures: RGBA16F from then on.
static PROXY8_REFUSED: AtomicBool = AtomicBool::new(false);
static PASSES_SINCE_PRESENT: AtomicU32 = AtomicU32::new(0);
/// The DFR page's status: each eye's NR area and its whole eye (width, height), left then right; 0 before a pass.
static AREAS_SHOWN: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
/// The DFR page's status: each eye's region moves and the NR histories they restarted (no copy of the vectors could be
/// made), left then right: counted (`DFR_MOVES`) and shown a second at a time.
static DFR_MOVES: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
static DFR_MOVES_SHOWN: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
static DFR_SHIFT_FAILED_LOGGED: AtomicBool = AtomicBool::new(false);

// ---- the detours' originals (MinHook's trampolines) -----------------------------------------------------------------
static mut ORIG_EVALUATE: *mut c_void = core::ptr::null_mut();
static mut ORIG_RELEASE: *mut c_void = core::ptr::null_mut();
static mut ORIG_SHUTDOWN1: *mut c_void = core::ptr::null_mut();
static mut ORIG_SHUTDOWN: *mut c_void = core::ptr::null_mut();
fn original(slot: *const *mut c_void) -> usize {
    // SAFETY: a trampoline slot written once by MinHook before the detour is enabled.
    unsafe { core::ptr::read_volatile(slot) as usize }
}

unsafe fn module() -> Option<windows::Win32::Foundation::HMODULE> {
    NGX_MODULES.iter().find_map(|&name| GetModuleHandleW(name).ok())
}
unsafe fn export(core: windows::Win32::Foundation::HMODULE, name: &CStr) -> usize {
    GetProcAddress(core, windows::core::PCSTR(name.as_ptr().cast())).map_or(0, |f| f as usize)
}

impl State {
    /// The core's parameter entries, the helper and, through it, the runtime: once, or a fault saying which is missing.
    unsafe fn init(&mut self) {
        if self.ngx.is_some() {
            return;
        }
        // the parameter blocks: the driver's core's on an NVIDIA GPU, the AMD runtime's own (once it is loaded, below)
        let amd = amd_runtime();
        let blocks = |core| {
            let entries = (export(core, c"NVSDK_NGX_D3D12_GetCapabilityParameters"), export(core, c"NVSDK_NGX_D3D12_DestroyParameters"));
            (entries.0 != 0 && entries.1 != 0).then_some(entries)
        };
        let core_blocks = if amd { None } else { NGX_MODULES.iter().find_map(|&name| blocks(GetModuleHandleW(name).ok()?)) };
        if !amd && core_blocks.is_none() {
            log("[nr] the NGX core has no GetCapabilityParameters / DestroyParameters\n");
            fault(2);
            return;
        }
        let helper = cvr_host::paths::file(cvr_host::paths::Folder::Root, FORWARDER);
        let wide = |p: &std::path::Path| -> Vec<u16> { p.as_os_str().to_string_lossy().encode_utf16().chain(Some(0)).collect() };
        let module = windows::Win32::System::LibraryLoader::LoadLibraryExW(
            PCWSTR(wide(&helper).as_ptr()),
            None,
            windows::Win32::System::LibraryLoader::LOAD_WITH_ALTERED_SEARCH_PATH,
        );
        let Ok(module) = module else {
            log(&format!("[nr] the port's DLSS 5 helper {} is missing or would not load\n", helper.display()));
            fault(9);
            return;
        };
        let load = export(module, c"cvr_nr_load");
        let (capability, destroy_params) = core_blocks.unwrap_or_default();
        let mut n = Ngx {
            capability,
            destroy_params,
            init: export(module, c"cvr_nr_init"),
            create: export(module, c"cvr_nr_create"),
            evaluate: export(module, c"cvr_nr_evaluate"),
            release: export(module, c"cvr_nr_release"),
            started: false,
        };
        if load == 0 || n.init == 0 || n.create == 0 || n.evaluate == 0 || n.release == 0 {
            log(&format!("[nr] the helper {} lacks its entries (not this release's)\n", helper.display()));
            fault(9);
            return;
        }
        let runtime = if amd {
            Some(cvr_host::paths::file(cvr_host::paths::Folder::Root, AMD_CORE))
        } else {
            std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("nvngx_dlssnr.dll")))
        };
        let Some(runtime) = runtime else {
            fault(1);
            return;
        };
        let path = wide(&runtime);
        if amd {
            // its own log (amdnr\dlssnr-amd.log) with the port's verbose one; it reads the switch as it loads
            let on = if cvr_host::log::verbose() { w!("1") } else { w!("0") };
            let _ = WritePrivateProfileStringW(w!("Log"), w!("Enabled"), on, PCWSTR(amd_ini().as_ptr()));
        }
        let loaded = cvr_engine::code::guarded_call4(load, path.as_ptr().cast_mut().cast(), core::ptr::null_mut(), core::ptr::null_mut(), core::ptr::null_mut())
            .map_or(0, |r| r as usize as u32 as i32);
        match loaded {
            1 => {
                if amd {
                    let core = GetModuleHandleW(PCWSTR(path.as_ptr())).unwrap_or_default();
                    AMD_STATUS.store(export(core, c"cvr_amdnr_status"), Relaxed);
                    let Some(own) = blocks(core) else {
                        log(&format!("[nr] the AMD runtime {} gives no parameter blocks\n", runtime.display()));
                        fault(2);
                        return;
                    };
                    (n.capability, n.destroy_params) = own;
                }
                log(&format!("[nr] the {} runtime {} loaded through the helper {}\n", if amd { "AMD" } else { "DLSS 5" }, runtime.display(), helper.display()));
                self.ngx = Some(n);
                put!(CyberpunkVR_NrInited, 1);
            }
            0 => {
                log(&format!("[nr] the runtime {} would not load\n", runtime.display()));
                fault(if amd { 11 } else { 1 });
            }
            _ => {
                log(&format!("[nr] {} has no NGX D3D12 entries: not a DLSS 5 runtime\n", runtime.display()));
                fault(2);
            }
        }
    }

    fn live(&self) -> i32 {
        self.contexts.iter().filter(|c| c.handle != 0).count() as i32
    }

    unsafe fn destroy_params(&self, params: usize) {
        if let (Some(n), true) = (self.ngx, params != 0) {
            let _ = cvr_engine::code::guarded_call4(n.destroy_params, params as *mut c_void, core::ptr::null_mut(), core::ptr::null_mut(), core::ptr::null_mut());
        }
    }
    unsafe fn release_context(&mut self, index: usize, why: &str) {
        let c = core::mem::take(&mut self.contexts[index]);
        let mut released = 0u32;
        if let (Some(n), true) = (self.ngx, c.feature != 0) {
            // the runtime's own release, through the helper
            released = cvr_engine::code::guarded_call4(n.release, c.feature as *mut c_void, core::ptr::null_mut(), core::ptr::null_mut(), core::ptr::null_mut())
                .map_or(GUARD_FAULT_RELEASE, |r| r as usize as u32);
        }
        self.destroy_params(c.params);
        log(&format!("[nr] context handle {:#x} released ({why}): 0x{released:08X}\n", c.handle));
        put!(CyberpunkVR_NrContexts, self.live());
    }

    unsafe fn vram(&mut self, luid: LUID) -> Option<(f64, f64)> {
        let same = |a: &LUID| a.LowPart == luid.LowPart && a.HighPart == luid.HighPart;
        if !self.adapter.as_ref().is_some_and(|(l, _)| same(l)) {
            self.adapter = None;
            let factory = CreateDXGIFactory1::<IDXGIFactory4>().ok()?;
            let adapter = factory.EnumAdapterByLuid::<IDXGIAdapter3>(luid).ok()?;
            self.adapter = Some((luid, adapter));
        }
        let (_, adapter) = self.adapter.as_ref()?;
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info).ok()?;
        Some((info.CurrentUsage as f64 / 1048576.0, info.Budget as f64 / 1048576.0))
    }

    /// Present thread: the contexts no longer wanted, once their last pass is long done (IDLE_FRAMES).
    unsafe fn release_idle(&mut self, frame: u32) {
        let off = get!(CyberpunkVR_NrEnable) == 0 || get!(CyberpunkVR_NrDisabled) != 0;
        let single = get!(CyberpunkVR_NrDoublePass) == 0;
        for i in 0..self.contexts.len() {
            let c = &self.contexts[i];
            if c.handle != 0 && (off || (single && c.pass != 0) || c.superseded) && frame.wrapping_sub(c.last) > IDLE_FRAMES {
                self.release_context(i, if off { "NR off" } else if c.superseded { "another size wanted" } else { "x2 pass off" });
            }
        }
    }

    /// The NR feature of `handle` and `pass` at this size and texture format: found, or made (its parameter object filled for a native pass -- colour
    /// and output the same size, Upscaling 0: the upscaling contract was refused, 0xBAD00005).
    #[allow(clippy::too_many_arguments)]
    unsafe fn context_for(&mut self, handle: usize, pass: usize, device: &ID3D12Device, list: &ID3D12GraphicsCommandList, w: u32, h: u32, format: DXGI_FORMAT) -> Option<usize> {
        let mut free = None;
        let frame = PRESENT_FRAME.load(Relaxed);
        for (i, c) in self.contexts.iter_mut().enumerate() {
            // The game may still have commands in flight at the old extent: its release retires every context of the
            // handle.
            if c.handle == handle && c.pass == pass && c.w == w && c.h == h && c.format == format {
                c.superseded = false;
                // back after a pause (the DFR region switched off and on again): its history is that old
                if frame.wrapping_sub(c.last) > 2 {
                    c.fresh = true;
                }
                return Some(i);
            }
            if c.handle == 0 && free.is_none() {
                free = Some(i);
            }
        }
        // the other sizes of this handle and pass go once idle
        for c in self.contexts.iter_mut() {
            if c.handle == handle && c.pass == pass {
                c.superseded = true;
            }
        }
        let index = match free {
            Some(i) => i,
            None if self.contexts.len() < 8 => {
                self.contexts.push(Context::default());
                self.contexts.len() - 1
            }
            None => return None,
        };
        let n = self.ngx?;
        let before = self.vram(device.GetAdapterLuid());
        // the core's capability block, one per feature (the block a feature is built with carries its callbacks)
        let mut params: *mut c_void = core::ptr::null_mut();
        let capability: unsafe extern "C" fn(*mut *mut c_void) -> u32 = core::mem::transmute(n.capability);
        let got = capability(&mut params);
        if ngx_failed(got) || params.is_null() {
            log(&format!("[nr] the NGX core gave no capability parameters: 0x{got:08X}\n"));
            fault(2);
            return None;
        }
        static FLOATS_CHECKED: AtomicU8 = AtomicU8::new(0);
        if FLOATS_CHECKED.swap(1, Relaxed) == 0 {
            let ok = floats_round_trip(Params(params));
            log(&format!("[nr] the capability block keeps floats at its setter slot 6: {}\n", if ok { "yes" } else { "NO -- the model's strengths will not reach it" }));
        }
        if !self.ngx.is_some_and(|n| n.started) {
            let data = cvr_host::paths::dir(cvr_host::paths::Folder::Log);
            let data: Vec<u16> = data.as_os_str().to_string_lossy().encode_utf16().chain(Some(0)).collect();
            let r = cvr_engine::code::guarded_call4(n.init, device.as_raw(), params, data.as_ptr().cast_mut().cast(), NR_APPLICATION_ID as usize as *mut c_void)
                .map_or(GUARD_FAULT_CREATE, |r| r as usize as u32);
            log(&format!("[nr] the DLSS 5 runtime's Init_Ext: 0x{r:08X}\n"));
            if r != 1 {
                self.destroy_params(params as usize);
                put!(CyberpunkVR_NrCreateResult, r);
                fault(if r == GUARD_FAULT_CREATE { 5 } else { 10 });
                return None;
            }
            if let Some(ngx) = self.ngx.as_mut() {
                ngx.started = true;
            }
        }
        fill_create_params(Params(params), w, h);
        let mut feature: *mut c_void = core::ptr::null_mut();
        let r = cvr_engine::code::guarded_call4(n.create, list.as_raw(), params, (&raw mut feature).cast(), core::ptr::null_mut())
            .map_or(GUARD_FAULT_CREATE, |r| r as usize as u32);
        put!(CyberpunkVR_NrCreateResult, r);
        if r == GUARD_FAULT_CREATE {
            let last = PRESENT_FRAME.load(Relaxed);
            self.contexts[index] = Context { handle, pass, last, params: params as usize, w, h, format, broken: true, ..Default::default() };
            fault(5);
            log(&format!("[nr] CreateFeature(18) FAULTED (handle {handle:#x})\n"));
            return Some(index);
        }
        if ngx_failed(r) || feature.is_null() {
            self.destroy_params(params as usize);
            // a later Retry issues a fresh create request
            fault(3);
            log(&format!("[nr] CreateFeature(18) failed 0x{r:08X} (handle {handle:#x}, {w}x{h})\n"));
            if r == 0xBAD0_000C {
                log("[nr] 0xBAD0000C = OutOfDate: the display driver predates DLSS 5 NR; a driver with it (616.64 or newer) is needed\n");
            }
            return None;
        }
        let color = texture_of(device, w, h, format, w!("CVR_NR_Proxy"));
        let output = texture_of(device, w, h, format, w!("CVR_NR_Result"));
        if self.codec.is_none() && !self.codec_tried {
            self.codec_tried = true;
            self.codec = Codec::new(device);
        }
        let broken = color.is_none() || output.is_none() || self.codec.is_none();
        let created = PRESENT_FRAME.load(Relaxed);
        self.contexts[index] = Context { handle, pass, last: created, feature: feature as usize, params: params as usize, color, output, w, h, format, broken, fresh: true, created, superseded: false, origin: [0, 0], motion: None };
        put!(CyberpunkVR_NrContexts, self.live());
        let after = self.vram(device.GetAdapterLuid());
        let now = windows::Win32::System::SystemInformation::GetLocalTime();
        let (b, (a, budget)) = (before.map_or(-1.0, |v| v.0), after.unwrap_or((-1.0, -1.0)));
        log(&format!(
            "[nr] {:02}:{:02}:{:02} context {} live: VRAM {b:.0} -> {a:.0} MB of a {budget:.0} MB budget\n",
            now.wHour,
            now.wMinute,
            now.wSecond,
            self.live()
        ));
        log(&format!(
            "[nr] context handle {handle:#x} pass {} feature {:#x}, {w}x{h}{}\n",
            pass + 1,
            feature as usize,
            if broken { " BROKEN" } else { "" }
        ));
        Some(index)
    }
}

/// What the model reads once, when the feature is built: a native pass (input and output one size, no upscaling), the
/// HDR game's flags, and the model's tuning -- the preset, style, intensity and strengths are latched here (set only
/// at evaluate they do nothing), so a change takes the feature made again.
unsafe fn fill_create_params(p: Params, w: u32, h: u32) {
    for (name, v) in [
        (c"Width", w),
        (c"Height", h),
        (c"OutWidth", w),
        (c"OutHeight", h),
        (c"DLSSNR.Width", w),
        (c"DLSSNR.Height", h),
        (c"DLSSNR.InputWidth", w),
        (c"DLSSNR.InputHeight", h),
        (c"DLSSNR.OutputWidth", w),
        (c"DLSSNR.OutputHeight", h),
    ] {
        p.set_uint(name, v);
    }
    p.set_float(c"DLSSNR.ScalingRatio", 1.0);
    p.set_float(c"DLSSNR.Scale", 1.0);
    p.set_uint(c"DLSSNR.Upscaling", 0);
    // the game's DLSS flags (HDR, low-resolution and inverted-depth motion, auto exposure)
    p.set_uint(c"DLSS.Feature.Create.Flags", 0x4B);
    p.set_float(c"DLSS.Pre.Exposure", 1.0);
    p.set_float(c"DLSS.Exposure.Scale", 1.0);
    p.set_uint(c"DLSS.Indicator.Invert.X.Axis", 0);
    p.set_uint(c"DLSS.Indicator.Invert.Y.Axis", 0);
    p.set_uint(c"DLSSNR.Enabled", 1);
    p.set_uint(c"CreationNodeMask", 1);
    p.set_uint(c"VisibilityNodeMask", 1);
    p.set_uint(c"DLSSNR.Hint.Render.Preset", get!(CyberpunkVR_NrPreset).max(0) as u32);
    set_tuning(p);
    // no interface layer is given to the model
    p.set_uint(c"DLSSNR.UICorrection", 0);
}

/// The model's tuning, at creation (where it takes effect) and again at every evaluate.
unsafe fn set_tuning(p: Params) {
    let unit = |v: f32| v.clamp(0.0, 1.0);
    p.set_float(c"DLSSNR.Intensity", unit(get!(CyberpunkVR_NrIntensity)));
    p.set_float(c"DLSSNR.LocalToneStrength", unit(get!(CyberpunkVR_NrLocalTone)));
    p.set_float(c"DLSSNR.LocalStructureStrength", unit(get!(CyberpunkVR_NrLocalStructure)));
    p.set_float(c"DLSSNR.SkinStructureStrength", unit(get!(CyberpunkVR_NrSkinStructure)));
    p.set_uint(c"DLSSNR.UseAutoMask", u32::from(get!(CyberpunkVR_NrAutoMask) != 0));
    p.set_uint(c"DLSSNR.Style", get!(CyberpunkVR_NrStyle).max(0) as u32);
}

unsafe fn texture_of(device: &ID3D12Device, w: u32, h: u32, format: DXGI_FORMAT, name: PCWSTR) -> Option<ID3D12Resource> {
    let hp = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let rd = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(w),
        Height: h,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let mut r: Option<ID3D12Resource> = None;
    device.CreateCommittedResource(&hp, D3D12_HEAP_FLAG_NONE, &rd, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, None, &mut r).ok()?;
    let r = r?;
    let _ = r.SetName(name);
    Some(r)
}

/// The codec reads the eye's output through an SRV and writes it back through a UAV it also loads from. RGBA16F is
/// always a typed-UAV-load format; R11G11B10_FLOAT -- the game's DLSS output on 2.5 -- only where the device says so.
unsafe fn codec_reads(device: &ID3D12Device, format: DXGI_FORMAT) -> bool {
    if format == DXGI_FORMAT_R16G16B16A16_FLOAT {
        return true;
    }
    if format != DXGI_FORMAT_R11G11B10_FLOAT {
        return false;
    }
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        let mut s = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: DXGI_FORMAT_R11G11B10_FLOAT, ..Default::default() };
        let need = D3D12_FORMAT_SUPPORT2_UAV_TYPED_LOAD.0 | D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE.0;
        device
            .CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut s).cast(), core::mem::size_of_val(&s) as u32)
            .is_ok()
            && s.Support1.0 & D3D12_FORMAT_SUPPORT1_SHADER_LOAD.0 != 0
            && s.Support2.0 & need == need
    })
}

/// Where an eye is in the resources its evaluate hands NGX.
pub use crate::dfr::EyeArea;
/// The eye's output, depth and motion areas (in pixels of each resource) and the motion scale its DLSS was given.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct EyeAreas {
    pub color: EyeArea,
    pub output: EyeArea,
    pub depth: EyeArea,
    pub motion: EyeArea,
    pub motion_scale: [f32; 2],
}

/// The working sizes, a side (CyberpunkVR_NrWorkScale).
const WORK_SCALES: [f64; 4] = [1.0, 0.75, 0.5, 0.25];
/// The model's size for an area at a working scale: even, 64 pixels a side at least, never more than the area.
fn work_size(area: [u32; 2], scale: i32) -> [u32; 2] {
    let f = WORK_SCALES[scale.clamp(0, WORK_SCALES.len() as i32 - 1) as usize];
    area.map(|full| if f >= 1.0 || full <= 64 { full } else { (((f64::from(full) * f).round() as u32) & !1).clamp(64, full) })
}

/// One eye's pass.
struct Job<'a> {
    list: &'a ID3D12GraphicsCommandList,
    device: &'a ID3D12Device,
    /// The game's DLSS output; the eye's area at `at`, `area` large (the context's size, unless the working size is below).
    output: &'a ID3D12Resource,
    format: DXGI_FORMAT,
    at: [u32; 2],
    area: [u32; 2],
    motion: &'a ID3D12Resource,
    motion_area: EyeArea,
    depth: &'a ID3D12Resource,
    depth_area: EyeArea,
    /// The eye's DLSS scale, 1 without engine stereo.
    motion_scale: [f32; 2],
    /// The whole eye's motion and output sizes, the motion scale's bases (a DFR region is a crop of the eye: the
    /// vectors' pixels per unit are the eye's).
    motion_span: [u32; 2],
    output_span: [u32; 2],
    /// The decode's edge blend: its ramp in pixels and the edges it fades in from (dfr::EDGE_*); none for the whole eye.
    feather: [f32; 2],
    edges: u32,
    /// DFR: the region's origin on the eye (output pixels from its corner; 0,0 for the whole eye) and the motion vectors'
    /// format, for the copy a moving region's vectors go through.
    origin: [u32; 2],
    motion_format: DXGI_FORMAT,
    /// 0 left (or the one picture), 1 right.
    eye: usize,
    /// The Present count, for the timer's ring.
    frame: u32,
    /// 0 the pass, 1 the x2 pass's second NR (on the first one's result).
    pass: usize,
}

impl State {
    /// Encode the eye into the proxy, NR the proxy into the result, decode that back onto the eye -> false on a fault.
    unsafe fn run(&mut self, index: usize, j: &Job) -> bool {
        let (Some(n), Some(color), Some(result)) = (self.ngx, self.contexts[index].color.clone(), self.contexts[index].output.clone()) else {
            return true;
        };
        let c = &self.contexts[index];
        let (w, h, proxy, feature, params) = (c.w, c.h, c.format, c.feature, Params(c.params as *mut c_void));
        // below 100 % the model's picture is only the change put on the game's (the ratio resolve)
        let same_size = [w, h] == j.area;
        let ratio = !same_size || get!(CyberpunkVR_NrRatioResolve) != 0;
        let codec_params = CodecParams {
            area: j.area,
            work: [w, h],
            offset: j.at,
            paper_white: get!(CyberpunkVR_NrPaperWhite),
            color_strength: 1.0,
            feather: [0.0; 2],
            edges: 0,
            flags: if ratio { 0 } else { CODEC_FORK } | if same_size { CODEC_SAME_SIZE } else { 0 },
            max_luma: if ratio { RATIO_MAX_LUMA } else { FORK_MAX_LUMA },
        };
        let slot = j.eye + 2 * j.pass;
        let stamp = |s: &State, stamp: u32| {
            if let Some(t) = &s.timer {
                t.stamp(j.list, j.frame, slot, stamp);
            }
        };
        let (uav, read) = (D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        stamp(self, 0);
        transition(j.list, j.output, uav, read);
        let Some(codec) = self.codec.as_mut() else { return true };
        codec.run(j.device, j.list, CodecKind::Encode, j.output, j.format, None, &color, proxy, codec_params);
        transition(j.list, j.output, read, uav);
        uav_barrier(j.list, &color);
        stamp(self, 1);

        // A wrong motion scale is moving colour noise: the history reprojects with MVec * scale, in pixels.
        let (render_x, render_y) = (j.motion_scale[0] * j.motion_span[0] as f32, j.motion_scale[1] * j.motion_span[1] as f32);
        let mode = get!(CyberpunkVR_NrMVecScaleMode);
        // the model's pixels per output pixel: 1 at the full working size
        let worked = [w as f32 / j.area[0].max(1) as f32, h as f32 / j.area[1].max(1) as f32];
        let (base_x, base_y) = match mode {
            1 => (render_x, render_y),
            2 => (-render_x, -render_y),
            3 => (j.output_span[0] as f32 * worked[0], j.output_span[1] as f32 * worked[1]),
            _ => (1.0, 1.0),
        };
        let scale = [base_x * get!(CyberpunkVR_NrMotionScaleX), base_y * get!(CyberpunkVR_NrMotionScaleY)];
        // DFR: the region moved on the eye since this context's last pass -> its vectors through the copy with the move
        // added, so the history stays on the scene; without the copy the history starts again
        let fresh = self.contexts[index].fresh;
        let before = self.contexts[index].origin;
        self.contexts[index].origin = j.origin;
        let moved = [j.origin[0] as i32 - before[0] as i32, j.origin[1] as i32 - before[1] as i32];
        // the vectors' pixels per output pixel: the motion image's (the render size) unless the scale is the output's
        let per_output = if mode == 3 {
            worked
        } else {
            [j.motion_span[0] as f32 / j.output_span[0].max(1) as f32, j.motion_span[1] as f32 / j.output_span[1].max(1) as f32]
        };
        let mut reset = fresh;
        let shifted = match (fresh, crate::dfr::motion_shift(moved, per_output, scale)) {
            (false, Some(add)) => {
                let copy = self.shift_motion(index, j, add);
                reset |= copy.is_none();
                if copy.is_none() && !DFR_SHIFT_FAILED_LOGGED.swap(true, Relaxed) {
                    log(&format!(
                        "[nr] DFR: the moving region's motion vectors (format {}) could not be copied: its history starts again at each move\n",
                        j.motion_format.0
                    ));
                }
                copy
            }
            _ => None,
        };
        if j.pass == 0 && !fresh && moved != [0, 0] {
            DFR_MOVES[j.eye].fetch_add(1, Relaxed);
            if shifted.is_none() {
                DFR_MOVES[2 + j.eye].fetch_add(1, Relaxed);
            }
        }

        let p = params;
        p.set_ptr(c"DLSSNR.Color", color.as_raw());
        p.set_ptr(c"DLSSNR.Output", result.as_raw());
        p.set_ptr(c"DLSSNR.MVec", shifted.as_ref().unwrap_or(j.motion).as_raw());
        p.set_ptr(c"DLSSNR.Depth", j.depth.as_raw());
        let d = j.depth_area;
        let m = if shifted.is_some() { EyeArea { left: 0, top: 0, ..j.motion_area } } else { j.motion_area };
        for (name, v) in [
            (c"Width", w),
            (c"Height", h),
            (c"OutWidth", w),
            (c"OutHeight", h),
            (c"DLSSNR.Width", w),
            (c"DLSSNR.Height", h),
            (c"DLSSNR.ColorSubrectBaseX", 0),
            (c"DLSSNR.ColorSubrectBaseY", 0),
            (c"DLSSNR.ColorSubrectWidth", w),
            (c"DLSSNR.ColorSubrectHeight", h),
            (c"DLSSNR.OutputSubrectBaseX", 0),
            (c"DLSSNR.OutputSubrectBaseY", 0),
            (c"DLSSNR.OutputSubrectWidth", w),
            (c"DLSSNR.OutputSubrectHeight", h),
            (c"DLSSNR.DepthSubrectBaseX", d.left),
            (c"DLSSNR.DepthSubrectBaseY", d.top),
            (c"DLSSNR.DepthSubrectWidth", d.width),
            (c"DLSSNR.DepthSubrectHeight", d.height),
            (c"DLSSNR.MVecSubrectBaseX", m.left),
            (c"DLSSNR.MVecSubrectBaseY", m.top),
            (c"DLSSNR.MVecSubrectWidth", m.width),
            (c"DLSSNR.MVecSubrectHeight", m.height),
            (c"DLSSNR.InputWidth", w),
            (c"DLSSNR.InputHeight", h),
            (c"DLSSNR.OutputWidth", w),
            (c"DLSSNR.OutputHeight", h),
        ] {
            p.set_uint(name, v);
        }
        p.set_float(c"DLSSNR.ScalingRatio", 1.0);
        p.set_float(c"DLSSNR.Scale", 1.0);
        p.set_uint(c"DLSSNR.Upscaling", 0);
        p.set_float(c"DLSSNR.MVecScaleX", scale[0]);
        p.set_float(c"DLSSNR.MVecScaleY", scale[1]);
        p.set_uint(c"DLSSNR.DepthInverted", u32::from(get!(CyberpunkVR_NrDepthConversion) != 1));
        p.set_uint(c"DLSSNR.Enabled", 1);
        p.set_uint(c"DLSSNR.Reset", u32::from(get!(CyberpunkVR_NrReset) != 0 || reset));
        self.contexts[index].fresh = false;
        set_tuning(p);
        p.set_uint(c"DLSSNR.UICorrection", 0);
        // set last, as the add-on does; without them the runtime refused the evaluate (0xBAD00005)
        p.set_uint(c"DLSS.Indicator.Invert.X.Axis", 0);
        p.set_uint(c"DLSS.Indicator.Invert.Y.Axis", 0);

        // the runtime's own evaluate, through the helper
        let r = cvr_engine::code::guarded_call4(n.evaluate, j.list.as_raw(), feature as *mut c_void, params.0, core::ptr::null_mut());
        if let Some(copy) = &shifted {
            transition(j.list, copy, read, uav);
        }
        let Some(r) = r.map(|r| r as usize as u32) else { return false };
        stamp(self, 2);
        put!(CyberpunkVR_NrLastResult, r);
        if self.evaluate_logs < 6 {
            self.evaluate_logs += 1;
            log(&format!(
                "[nr] evaluate handle {:#x} -> 0x{r:08X} ({w}x{h} for {}x{} at {},{}; motion {}x{} at {},{} scale {:.4},{:.4})\n",
                self.contexts[index].handle, j.area[0], j.area[1], j.at[0], j.at[1], m.width, m.height, m.left, m.top, j.motion_scale[0], j.motion_scale[1]
            ));
        }
        if ngx_failed(r) {
            if proxy != DXGI_FORMAT_R16G16B16A16_FLOAT && fresh && !PROXY8_REFUSED.swap(true, Relaxed) {
                log("[nr] the runtime refused the RGBA8 textures: RGBA16F from now on\n");
            }
            return true;
        }
        transition(j.list, &result, uav, read);
        transition(j.list, &color, uav, read);
        // the blend onto the game's picture: the colour strength, times the intensity above 1 (the bridge's push past the
        // model's own strength), nothing at intensity 0
        let intensity = get!(CyberpunkVR_NrIntensity).clamp(0.0, 2.0);
        let blend = get!(CyberpunkVR_NrColorStrength).clamp(0.0, 1.0) * if intensity <= 0.0 { 0.0 } else { intensity.max(1.0) };
        if let Some(codec) = self.codec.as_mut() {
            let p = CodecParams { color_strength: blend, feather: j.feather, edges: j.edges, ..codec_params };
            codec.run(j.device, j.list, CodecKind::Decode, &result, proxy, Some((&color, proxy)), j.output, j.format, p);
        }
        transition(j.list, &color, read, uav);
        transition(j.list, &result, read, uav);
        stamp(self, 3);
        if let Some(t) = &self.timer {
            t.resolve(j.list, j.frame, slot);
        }
        true
    }

    /// DFR: the region's motion vectors copied with `add` (dfr::motion_shift) into its context's copy, left readable for
    /// the model; None when there is no copy to make (a format the shift does not write, no shader, no memory): the
    /// caller then starts the history again.
    unsafe fn shift_motion(&mut self, index: usize, j: &Job, add: [f32; 2]) -> Option<ID3D12Resource> {
        // the game's vectors read as the model reads them (a typeless image as float), into a float copy of their own
        let source = match j.motion_format {
            DXGI_FORMAT_R16G16_TYPELESS => DXGI_FORMAT_R16G16_FLOAT,
            DXGI_FORMAT_R32G32_TYPELESS => DXGI_FORMAT_R32G32_FLOAT,
            DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
            DXGI_FORMAT_R32G32B32A32_TYPELESS => DXGI_FORMAT_R32G32B32A32_FLOAT,
            f @ (DXGI_FORMAT_R16G16_FLOAT
            | DXGI_FORMAT_R32G32_FLOAT
            | DXGI_FORMAT_R16G16_SNORM
            | DXGI_FORMAT_R16G16_UNORM
            | DXGI_FORMAT_R16G16B16A16_FLOAT
            | DXGI_FORMAT_R16G16B16A16_SNORM
            | DXGI_FORMAT_R32G32B32A32_FLOAT) => f,
            _ => return None,
        };
        let format = DXGI_FORMAT_R32G32_FLOAT;
        if !self.codec.as_ref().is_some_and(|c| c.shift.is_some()) {
            return None;
        }
        let m = j.motion_area;
        if self.contexts[index].motion.is_none() {
            // a little larger than the region's vectors: at the image's edge their area can come out a pixel larger
            self.contexts[index].motion = texture_of(j.device, m.width + 2, m.height + 2, format, w!("CVR_NR_Motion"));
        }
        let copy = self.contexts[index].motion.clone()?;
        let cd = copy.GetDesc();
        // never replaced while a frame in flight may still read it: the history starts again instead
        if cd.Format != format || cd.Width < u64::from(m.width) || cd.Height < m.height {
            return None;
        }
        let codec = self.codec.as_mut()?;
        let size = [m.width, m.height];
        let p = CodecParams {
            area: size,
            work: size,
            offset: [m.left, m.top],
            paper_white: add[0],
            color_strength: add[1],
            feather: [0.0; 2],
            edges: 0,
            flags: 0,
            max_luma: 1.0,
        };
        codec.run(j.device, j.list, CodecKind::Shift, j.motion, source, None, &copy, format, p);
        transition(j.list, &copy, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        Some(copy)
    }

    /// Present thread: the passes recorded 8 Presents ago, summed and published once a second.
    unsafe fn read_times(&mut self, present: u32) {
        let Some(t) = &self.timer else { return };
        let frame = present.wrapping_sub(8);
        let slots = WRITTEN[(frame % TIMER_FRAMES) as usize].swap(0, Relaxed);
        if slots != 0 {
            let first = Timer::index(frame, 0, 0) as usize;
            let range = D3D12_RANGE { Begin: first * 8, End: (first + TIMER_SLOTS * TIMER_STAMPS as usize) * 8 };
            let mut data = core::ptr::null_mut();
            if t.readback.Map(0, Some(&range), Some(&mut data)).is_ok() && !data.is_null() {
                let all = core::slice::from_raw_parts((data as *const u64).add(first), TIMER_SLOTS * TIMER_STAMPS as usize);
                // per pass: with the x2 pass on, an eye's two passes are averaged (each costs about the same)
                for slot in 0..TIMER_SLOTS {
                    let eye = slot & 1;
                    let s = &all[slot * TIMER_STAMPS as usize..(slot + 1) * TIMER_STAMPS as usize];
                    if slots & (1 << slot) == 0 || s[1] < s[0] || s[2] < s[1] || s[3] < s[2] {
                        continue;
                    }
                    for phase in 0..3 {
                        self.gpu_sum[eye * 3 + phase] += (s[phase + 1] - s[phase]) as f64 * t.ticks_to_ms;
                    }
                    self.gpu_count[eye] += 1;
                }
                t.readback.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
            }
        }
        let now = windows::Win32::System::SystemInformation::GetTickCount64();
        if self.gpu_window == 0 {
            self.gpu_window = now;
        }
        if now - self.gpu_window < 1000 {
            return;
        }
        let mut ms = [0.0f32; 6];
        for (i, v) in ms.iter_mut().enumerate() {
            let n = self.gpu_count[i / 3];
            *v = if n != 0 { (self.gpu_sum[i] / f64::from(n)) as f32 } else { 0.0 };
            self.gpu_sum[i] = 0.0;
        }
        put!(CyberpunkVR_NrGpuMs, ms);
        self.gpu_count = [0; 2];
        self.gpu_window = now;
    }

    /// Present thread: the game's Presents and the NR passes between them, published once a second -- passes per second,
    /// Presents per second, the mean and the most passes one frame had (two a frame is one per eye).
    unsafe fn count_frame(&mut self) {
        let n = PASSES_SINCE_PRESENT.swap(0, Relaxed);
        self.presents += 1;
        self.passes += n;
        self.most = self.most.max(n);
        let now = windows::Win32::System::SystemInformation::GetTickCount64();
        if self.frame_window == 0 {
            self.frame_window = now;
        }
        if now - self.frame_window < 1000 {
            return;
        }
        let seconds = (now - self.frame_window) as f64 / 1000.0;
        let stats = [
            (f64::from(self.presents) / seconds) as f32,
            (f64::from(self.passes) / f64::from(self.presents)) as f32,
            self.most as f32,
        ];
        put!(CyberpunkVR_NrPassesPerSec, (f64::from(self.passes) / seconds) as f32);
        for (shown, counted) in DFR_MOVES_SHOWN.iter().zip(&DFR_MOVES) {
            shown.store(counted.swap(0, Relaxed), Relaxed);
        }
        put!(CyberpunkVR_NrFrameStats, stats);
        // next to the [xr*] and [fsr3] lines, to weigh NR against the headset's flow: off unless that report is ticked
        if core::ptr::read_volatile(&raw const CyberpunkVR_XrRateLog) != 0 && get!(CyberpunkVR_NrEnable) != 0 {
            let (used, budget) = match self.luid {
                Some(l) => self.vram(l).unwrap_or((-1.0, -1.0)),
                None => (-1.0, -1.0),
            };
            let g = get!(CyberpunkVR_NrGpuMs);
            log(&format!(
                "[nr] game frames {:.1}/s, NR passes {:.1}/s ({:.2} a frame, most {}) | GPU per pass: left {:.2} ms = encode {:.2} + model {:.2} + decode {:.2}, right {:.2} ms = {:.2} + {:.2} + {:.2} | fault {} | contexts {}, VRAM {used:.0} of {budget:.0} MB\n",
                stats[0],
                get!(CyberpunkVR_NrPassesPerSec),
                stats[1],
                self.most,
                g[0] + g[1] + g[2],
                g[0],
                g[1],
                g[2],
                g[3] + g[4] + g[5],
                g[3],
                g[4],
                g[5],
                get!(CyberpunkVR_NrFault),
                get!(CyberpunkVR_NrContexts)
            ));
        }
        self.frame_window = now;
        self.presents = 0;
        self.passes = 0;
        self.most = 0;
    }

    fn teardown(&mut self, why: &str) {
        for i in 0..self.contexts.len() {
            if self.contexts[i].handle != 0 {
                // SAFETY: the contexts' own NGX objects.
                unsafe { self.release_context(i, why) };
            }
        }
        self.ngx = None;
        put!(CyberpunkVR_NrInited, 0);
    }
}

/// One picture the game has just upscaled in `list`, still recording: what the neural render works on.
struct Upscaled<'a> {
    list: &'a ID3D12GraphicsCommandList,
    /// The upscaler's context, one per eye (the DLSS handle; FSR's one context plus the eye): whose NR features these are.
    handle: usize,
    /// None: the one picture, without engine stereo.
    eye: Option<usize>,
    output: ID3D12Resource,
    motion: ID3D12Resource,
    depth: ID3D12Resource,
    areas: EyeAreas,
}

/// On, not stopped by a fault, and past its start-up checks.
fn running() -> bool {
    get!(CyberpunkVR_NrEnable) != 0 && get!(CyberpunkVR_NrDisabled) == 0 && get!(CyberpunkVR_NrArmed) != 0
}

/// After the game's FSR 3.1 / FSR 4 dispatch on its upscale context `context` (upscaler_views.rs): the NR of each eye it
/// drew.
///
/// # Safety
/// `description` is the dispatch's, which has returned success; its list is still recording.
pub unsafe fn after_fsr(description: *const u64, context: usize) {
    if !running() {
        return;
    }
    let Some(u) = crate::foveated_fsr::upscaled(description) else { return };
    let _commands = cvr_host::probe::Internal::new();
    let (pixel, compute) = (D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
    let guides = [(&u.depth, u.pixel_only[0]), (&u.motion, u.pixel_only[1])];
    for (guide, _) in guides.iter().filter(|g| g.1) {
        transition(&u.list, guide, pixel, compute);
    }
    for (eye, areas) in &u.eyes {
        after_upscale(&Upscaled {
            list: &u.list,
            handle: context + eye.unwrap_or(0),
            eye: *eye,
            output: u.output.clone(),
            motion: u.motion.clone(),
            depth: u.depth.clone(),
            areas: *areas,
        });
    }
    for (guide, _) in guides.iter().filter(|g| g.1) {
        transition(&u.list, guide, compute, pixel);
    }
}
/// The game destroys its FSR context: its eyes' NR goes first, as with a DLSS feature.
pub fn fsr_destroyed(context: usize) {
    // SAFETY: the contexts' own NGX objects.
    unsafe {
        release_handle(context, "the game destroyed its FSR context");
        release_handle(context + 1, "the game destroyed its FSR context");
    }
}
unsafe fn release_handle(handle: usize, why: &str) {
    let mut s = state();
    for i in 0..s.contexts.len() {
        if s.contexts[i].handle == handle {
            s.release_context(i, why);
        }
    }
}

/// After the game's DLSS evaluate: this eye's NR, when the evaluate is one this can read.
unsafe fn after_evaluate(list: *mut c_void, handle: *const c_void, params: *const c_void) {
    let eye = crate::engine_stereo_dlss::cvr_engine_stereo_dlss_evaluating_eye();
    let areas = if eye >= 0 { crate::engine_stereo_dlss::evaluating_areas() } else { None };
    let per_eye = areas.is_some();
    // UNDER ENGINE STEREO, AN EYE'S EVALUATE OR NONE. One outside an eye's (the engine drawing one picture: a menu, a
    // load) had NR make a feature for the whole side-by-side output beside the two eyes' (main, 2026-11-02, a launch
    // that ended in GPU timeouts). Only without engine stereo is the whole output the one picture.
    if !per_eye && crate::engine_stereo::cvr_engine_stereo_enabled() {
        return;
    }
    let (Some((output, od)), Some((motion, md)), Some((depth, dd))) =
        (read_resource(params, c"Output"), read_resource(params, c"MotionVectors"), read_resource(params, c"Depth"))
    else {
        return;
    };
    let whole = |d: &D3D12_RESOURCE_DESC| EyeArea { left: 0, top: 0, width: d.Width as u32, height: d.Height };
    let areas = areas.unwrap_or(EyeAreas { color: EyeArea::default(), output: whole(&od), motion: whole(&md), depth: whole(&dd), motion_scale: [1.0; 2] });
    let Some(list) = ID3D12GraphicsCommandList::from_raw_borrowed(&list) else { return };
    after_upscale(&Upscaled { list, handle: handle as usize, eye: per_eye.then_some(usize::from(eye == 1)), output, motion, depth, areas });
}

/// The NR of one upscaled picture.
unsafe fn after_upscale(u: &Upscaled) {
    let Upscaled { list, handle, output, motion, depth, areas, .. } = u;
    let (handle, per_eye, eye) = (*handle, u.eye.is_some(), u.eye.unwrap_or(0));
    let (od, md, dd) = (output.GetDesc(), motion.GetDesc(), depth.GetDesc());
    let inside = |a: &EyeArea, d: &D3D12_RESOURCE_DESC| {
        a.width != 0 && a.height != 0 && u64::from(a.left + a.width) <= d.Width && a.top + a.height <= d.Height
    };
    if !inside(&areas.output, &od) || !inside(&areas.motion, &md) || !inside(&areas.depth, &dd) {
        return;
    }
    let frame = PRESENT_FRAME.load(Relaxed);
    if get!(CyberpunkVR_NrAlternateEyes) != 0 && per_eye && (eye == 1) != (frame & 1 != 0) {
        return;
    }
    let mut device: Option<ID3D12Device> = None;
    if output.GetDevice(&mut device).is_err() {
        return;
    }
    let Some(device) = device else { return };
    let mut s = state();
    if s.luid.is_none() {
        s.luid = Some(device.GetAdapterLuid());
    }
    if !codec_reads(&device, od.Format) {
        log(&format!("[nr] the upscaler's output is format {}: the codec cannot read and write it\n", od.Format.0));
        fault(7);
        return;
    }
    s.init();
    if s.ngx.is_none() {
        return;
    }
    // DFR: the foveated NR region (the DFR page), where the eye looks or on its lens axis; the rest of the eye keeps the
    // game's picture
    let fork = cvr_settings::fork_controls::current();
    let size = s.crop_size.update([fork.dfr_nr_width, fork.dfr_nr_height], windows::Win32::System::SystemInformation::GetTickCount64());
    let axis = if per_eye { crate::eye_gaze::dfr_centre(eye, crate::foveated::eye_axis(eye)).0 } else { [0.5, 0.5] };
    let crop = if fork.dfr_nr != 0 { crate::dfr::nr_crop(areas.output, areas.depth, areas.motion, size, axis) } else { None };
    let (out, depth_area, motion_area, feather, edges) = match crop {
        Some(c) => (c.output, c.depth, c.motion, crate::dfr::feather_px(c.output, fork.dfr_nr_feather), c.interior),
        None => (areas.output, areas.depth, areas.motion, [0.0; 2], 0),
    };
    if s.crop_logged[eye] != Some(crop.map(|c| [c.output.width, c.output.height])) {
        s.crop_logged[eye] = Some(crop.map(|c| [c.output.width, c.output.height]));
        log(&match crop {
            Some(c) => format!(
                "[nr] DFR: the {} eye's NR on {}x{} at {},{} of its {}x{} (depth {}x{} at {},{}, motion {}x{} at {},{} format {}, edges {:#x}, blend {:.0} %, {})\n",
                if eye == 0 { "left" } else { "right" },
                c.output.width,
                c.output.height,
                c.output.left - areas.output.left,
                c.output.top - areas.output.top,
                areas.output.width,
                areas.output.height,
                c.depth.width,
                c.depth.height,
                c.depth.left,
                c.depth.top,
                c.motion.width,
                c.motion.height,
                c.motion.left,
                c.motion.top,
                md.Format.0,
                c.interior,
                fork.dfr_nr_feather,
                if fork.dfr_nr_gaze != 0 { "follows the gaze" } else { "on the lens axis" }
            ),
            None => format!("[nr] DFR: the {} eye's NR on the whole eye\n", if eye == 0 { "left" } else { "right" }),
        });
    }
    for (k, v) in [out.width, out.height, areas.output.width, areas.output.height].into_iter().enumerate() {
        AREAS_SHOWN[eye * 4 + k].store(v, Relaxed);
    }
    let [w, h] = work_size([out.width, out.height], get!(CyberpunkVR_NrWorkScale));
    let proxy = if get!(CyberpunkVR_NrProxy8) != 0 && !PROXY8_REFUSED.load(Relaxed) { DXGI_FORMAT_R8G8B8A8_UNORM } else { DXGI_FORMAT_R16G16B16A16_FLOAT };
    // One pass, or two with the x2 pass: the second encodes the eye as the first decoded it, in the same command list, so
    // both are done before the eye's capture and frame generation. It runs only after a first pass that worked.
    let passes = if get!(CyberpunkVR_NrDoublePass) != 0 { 2 } else { 1 };
    for pass in 0..passes {
        let Some(index) = s.context_for(handle, pass, &device, list, w, h, proxy) else { return };
        let c = &mut s.contexts[index];
        c.last = frame;
        // made in this frame: its set-up goes through the game's submit first, the first evaluate is the next frame's
        if c.broken || c.w != w || c.h != h || c.created == frame {
            return;
        }
        if s.timer.is_none() && !s.timer_tried {
            s.timer_tried = true;
            s.timer = Timer::new(&device);
        }
        let job = Job {
            list,
            device: &device,
            output,
            format: od.Format,
            at: [out.left, out.top],
            area: [out.width, out.height],
            motion,
            motion_area,
            depth,
            depth_area,
            motion_scale: areas.motion_scale,
            motion_span: [areas.motion.width, areas.motion.height],
            output_span: [areas.output.width, areas.output.height],
            feather,
            edges,
            origin: [out.left - areas.output.left, out.top - areas.output.top],
            motion_format: md.Format,
            eye,
            frame,
            pass,
        };
        if !s.run(index, &job) {
            log(&format!("[nr] evaluate FAULTED (pass {}) -- NR stopped\n", pass + 1));
            fault(6);
            return;
        }
        if ngx_failed(get!(CyberpunkVR_NrLastResult)) {
            return;
        }
        let mut evals = get!(CyberpunkVR_NrEvals);
        evals[eye] = evals[eye].wrapping_add(1);
        put!(CyberpunkVR_NrEvals, evals);
        PASSES_SINCE_PRESENT.fetch_add(1, Relaxed);
    }
}

// ---- the detours ----------------------------------------------------------------------------------------------------
unsafe extern "C" fn hooked_evaluate(list: *mut c_void, handle: *const c_void, params: *const c_void, callback: *mut c_void) -> u32 {
    let f: unsafe extern "C" fn(*mut c_void, *const c_void, *const c_void, *mut c_void) -> u32 =
        core::mem::transmute(original(&raw const ORIG_EVALUATE));
    let r = f(list, handle, params, callback);
    if get!(CyberpunkVR_NrEnable) != 0
        && get!(CyberpunkVR_NrDisabled) == 0
        && !ngx_failed(r)
        && !list.is_null()
        && !params.is_null()
    {
        after_evaluate(list, handle, params);
    }
    r
}
/// The game's NGX teardown: NR's goes first.
unsafe extern "C" fn hooked_release(handle: *mut c_void) -> u32 {
    if !handle.is_null() {
        release_handle(handle as usize, "the game released its DLSS feature");
    }
    let f: unsafe extern "C" fn(*mut c_void) -> u32 = core::mem::transmute(original(&raw const ORIG_RELEASE));
    f(handle)
}
unsafe extern "C" fn hooked_shutdown1(device: *mut c_void) -> u32 {
    state().teardown("game shuts NGX down");
    let f: unsafe extern "C" fn(*mut c_void) -> u32 = core::mem::transmute(original(&raw const ORIG_SHUTDOWN1));
    f(device)
}
unsafe extern "C" fn hooked_shutdown() -> u32 {
    state().teardown("game shuts NGX down");
    let f: unsafe extern "C" fn() -> u32 = core::mem::transmute(original(&raw const ORIG_SHUTDOWN));
    f()
}

/// Whether a PE file carries an Authenticode signature: its certificate table (data directory 4, IMAGE_DIRECTORY_ENTRY_
/// SECURITY) is not empty. None when the headers cannot be read.
fn pe_has_signature(path: &std::path::Path) -> Option<bool> {
    use std::io::Read;
    let mut head = [0u8; 4096];
    let n = std::fs::File::open(path).ok()?.read(&mut head).ok()?;
    let at = |o: usize, len: usize| head.get(o..o + len).filter(|_| o + len <= n);
    let u16_at = |o: usize| at(o, 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |o: usize| at(o, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if u16_at(0)? != 0x5A4D {
        return None;
    }
    let pe = u32_at(0x3C)? as usize;
    if u32_at(pe)? != 0x0000_4550 {
        return None;
    }
    let optional = pe + 24;
    // PE32+ (0x20B): the data directories from +112; PE32 (0x10B): from +96
    let directories = match u16_at(optional)? {
        0x20B => optional + 112,
        0x10B => optional + 96,
        _ => return None,
    };
    let security_size = u32_at(directories + 4 * 8 + 4)?;
    Some(security_size != 0)
}

/// THE MODEL'S RUNTIME, nvngx_dlssnr.dll beside the game's exe (bin\x64), and the port's helper that calls it
/// (cyberpunkvrport\nvngx.dll_dlssnr.dll): both there, checked once a switch-on before the hooks go in. The runtime is
/// loaded by the helper itself, not by the driver's signed loader, so a build NVIDIA did not sign loads too; whether it
/// is signed is only logged.
fn runtime_check() -> Result<(), i32> {
    let in_port = |name: &str| cvr_host::paths::file(cvr_host::paths::Folder::Root, name);
    let helper_there = || {
        let helper = in_port(FORWARDER);
        if std::fs::metadata(&helper).is_err() {
            log(&format!("[neural-render] the port's DLSS 5 helper {} is missing\n", helper.display()));
            return Err(9);
        }
        Ok(())
    };
    if amd_runtime() {
        if std::fs::metadata(in_port(AMD_CORE)).is_err() {
            log(&format!("[neural-render] the AMD runtime {} is missing\n", in_port(AMD_CORE).display()));
            return Err(11);
        }
        if !AMD_MODELS.iter().any(|m| std::fs::metadata(in_port(m)).is_ok()) {
            log(&format!("[neural-render] no model for the AMD runtime: {} is missing\n", in_port(AMD_MODELS[0]).display()));
            return Err(12);
        }
        return helper_there();
    }
    let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) else { return Ok(()) };
    let path = dir.join("nvngx_dlssnr.dll");
    let Ok(m) = std::fs::metadata(&path) else {
        log(&format!("[neural-render] no DLSS 5 runtime: {} is missing (nvngx_dlssnr.dll from a game or driver package that ships DLSS 5 goes there)\n", path.display()));
        return Err(1);
    };
    let signed = pe_has_signature(&path);
    log(&format!(
        "[neural-render] the DLSS 5 runtime {} ({:.1} MB, {})\n",
        path.display(),
        m.len() as f64 / 1048576.0,
        match signed {
            Some(true) => "signed by NVIDIA",
            Some(false) => "not signed",
            None => "unreadable headers",
        }
    ));
    helper_there()
}

/// The NGX hooks, lifecycle first (before any evaluation can make a context), as one chain: all in, or NR faults.
unsafe fn arm() {
    // no NGX on a Radeon: the pictures come from the FSR hooks, in since the start
    if amd_runtime() {
        log("[neural-render] a Radeon: NR follows the game's FSR 3.1 / FSR 4\n");
        put!(CyberpunkVR_NrArmed, 1);
        return;
    }
    let Some(core) = module() else { return };
    let evaluate = export(core, c"NVSDK_NGX_D3D12_EvaluateFeature");
    let release = export(core, c"NVSDK_NGX_D3D12_ReleaseFeature");
    // NGX not loaded yet: the next Present tries again
    if evaluate == 0 {
        return;
    }
    if release == 0 {
        fault(8);
        return;
    }
    let detour = |name: &'static str, target: usize, detour: *const c_void, original: *mut *mut c_void| cvr_engine::hooks::Detour {
        name,
        target,
        absolute: true,
        detour,
        original,
        expect: None,
    };
    let mut detours = vec![detour("NVSDK_NGX_D3D12_ReleaseFeature", release, hooked_release as *const c_void, &raw mut ORIG_RELEASE)];
    let shutdown1 = export(core, c"NVSDK_NGX_D3D12_Shutdown1");
    if shutdown1 != 0 {
        detours.push(detour("NVSDK_NGX_D3D12_Shutdown1", shutdown1, hooked_shutdown1 as *const c_void, &raw mut ORIG_SHUTDOWN1));
    }
    let shutdown = export(core, c"NVSDK_NGX_D3D12_Shutdown");
    if shutdown != 0 {
        detours.push(detour("NVSDK_NGX_D3D12_Shutdown", shutdown, hooked_shutdown as *const c_void, &raw mut ORIG_SHUTDOWN));
    }
    detours.push(detour("NVSDK_NGX_D3D12_EvaluateFeature", evaluate, hooked_evaluate as *const c_void, &raw mut ORIG_EVALUATE));
    match cvr_engine::hooks::install_chain_on_any_build("neural-render", &detours) {
        Ok(()) => {
            for d in &detours {
                log(&format!("[neural-render] hooked {} at {:#x}\n", d.name, d.target));
            }
            put!(CyberpunkVR_NrArmed, 1);
        }
        Err(e) => {
            log(&format!("[neural-render] the NGX hooks did not go in: {e}\n"));
            fault(8);
        }
    }
}

/// cvr::neural_render::OnPresent: once per Present -- the frame the alternate-eyes mode counts, the GPU times and the
/// pass counts, and the NGX hooks put in once the switch is on.
pub fn on_present() {
    let (armed, enabled) = (get!(CyberpunkVR_NrArmed) != 0, get!(CyberpunkVR_NrEnable) != 0);
    if !armed && !enabled {
        return;
    }
    let frame = PRESENT_FRAME.fetch_add(1, Relaxed).wrapping_add(1);
    {
        let mut s = state();
        // SAFETY: the module's timer and counters.
        unsafe {
            s.read_times(frame);
            s.count_frame();
            s.release_idle(frame);
        }
    }
    if enabled && !armed && get!(CyberpunkVR_NrDisabled) == 0 {
        static ASKED: AtomicU8 = AtomicU8::new(0);
        if ASKED.swap(1, Relaxed) == 0 {
            if let Err(reason) = runtime_check() {
                ASKED.store(0, Relaxed); // asked again after the menu's Retry
                fault(reason);
                return;
            }
        }
        // SAFETY: NGX's exports, hooked once.
        unsafe { arm() };
    }
}

/// The switch as the page's checkbox sets it, a fault cleared as its Retry does (the dev command `nr`).
pub fn dev_switch(on: bool) {
    if on {
        put!(CyberpunkVR_NrFault, 0);
        put!(CyberpunkVR_NrDisabled, 0);
    }
    put!(CyberpunkVR_NrEnable, i32::from(on));
}
/// The state as the page shows it, one line (the dev command `nr`).
pub fn status() -> String {
    format!(
        "enable {} armed {} inited {} contexts {} disabled {} fault {} create 0x{:08X} last 0x{:08X} evals {:?} passes/s {:.1}",
        get!(CyberpunkVR_NrEnable),
        get!(CyberpunkVR_NrArmed),
        get!(CyberpunkVR_NrInited),
        get!(CyberpunkVR_NrContexts),
        get!(CyberpunkVR_NrDisabled),
        get!(CyberpunkVR_NrFault),
        get!(CyberpunkVR_NrCreateResult),
        get!(CyberpunkVR_NrLastResult),
        get!(CyberpunkVR_NrEvals),
        get!(CyberpunkVR_NrPassesPerSec)
    )
}

/// What the DFR page shows of the neural render: whether it runs, each eye's NR area and its whole eye (width, height;
/// 0 before a pass) and each eye's GPU time a pass (encode, model and decode), left then right.
pub struct DfrStatus {
    pub enabled: bool,
    pub running: bool,
    pub areas: [[u32; 4]; 2],
    pub gpu_ms: [f32; 2],
    /// In the last second, each eye's region moves and the NR histories they restarted.
    pub moves: [u32; 2],
    pub restarts: [u32; 2],
}
pub fn dfr_status() -> DfrStatus {
    let a = |i: usize| AREAS_SHOWN[i].load(Relaxed);
    let g = get!(CyberpunkVR_NrGpuMs);
    DfrStatus {
        enabled: get!(CyberpunkVR_NrEnable) != 0,
        running: get!(CyberpunkVR_NrInited) != 0 && get!(CyberpunkVR_NrDisabled) == 0,
        areas: [[a(0), a(1), a(2), a(3)], [a(4), a(5), a(6), a(7)]],
        gpu_ms: [g[0] + g[1] + g[2], g[3] + g[4] + g[5]],
        moves: [DFR_MOVES_SHOWN[0].load(Relaxed), DFR_MOVES_SHOWN[1].load(Relaxed)],
        restarts: [DFR_MOVES_SHOWN[2].load(Relaxed), DFR_MOVES_SHOWN[3].load(Relaxed)],
    }
}

/// The STEREO page's DLSS 5 NEURAL RENDERING section (main's DrawNeuralRenderControls).
pub fn draw_controls() {
    use crate::ui;
    use cvr_crt::Arg;
    let checkbox = |label: &CStr, value: *mut i32| {
        // SAFETY: the module's export.
        let mut on = unsafe { core::ptr::read_volatile(value) } != 0;
        if ui::checkbox(label, &mut on) {
            // SAFETY: as above.
            unsafe { core::ptr::write_volatile(value, i32::from(on)) };
        }
    };
    let slider = |label: &CStr, value: *mut f32, min: f32, max: f32, fmt: &CStr| {
        // SAFETY: the module's export.
        let mut v = unsafe { core::ptr::read_volatile(value) };
        if ui::slider_float(label, &mut v, min, max, fmt) {
            // SAFETY: as above.
            unsafe { core::ptr::write_volatile(value, v) };
        }
    };
    let combo = |label: &CStr, value: *mut i32, items: &[&CStr]| {
        // SAFETY: the module's export.
        let mut v = unsafe { core::ptr::read_volatile(value) };
        if ui::combo(label, &mut v, items) {
            // SAFETY: as above.
            unsafe { core::ptr::write_volatile(value, v) };
        }
    };
    let amd = amd_page();
    if amd {
        // No Radeon has run it yet: whoever tries it is told first, in every language alike.
        ui::text_colored([1.0, 0.4, 0.4, 1.0], c"EXPERIMENTAL NOT TESTED", &[]);
    }
    crate::vr_widgets::section(if amd { c"AMD NEURAL RENDERING" } else { c"DLSS 5 NEURAL RENDERING" });
    ui::text_wrapped(
        if amd {
            c"Turn FSR 3 or FSR 4 on in the game's graphics settings, then tick AMD Neural Render here. Experimental. Needs a Radeon RX 7000 or RX 9000 and the model made on this PC from your own nvngx_dlssnr.dll. Starts off at every launch."
        } else {
            c"Turn DLSS on in the game's graphics settings, then tick DLSS 5 Neural Render here. Needs an RTX GPU, an NVIDIA driver with DLSS 5 (616.64 or newer) and nvngx_dlssnr.dll, NVIDIA's DLSS 5 runtime, in bin\\x64. Starts off at every launch."
        },
        &[],
    );
    ui::separator();
    checkbox(if amd { c"AMD Neural Render" } else { c"DLSS 5 Neural Render" }, &raw mut CyberpunkVR_NrEnable);
    ui::tooltip(if amd {
        c"Runs the neural render pass on both eyes and puts its picture in the headset.\nOff = the game's own FSR picture, untouched."
    } else {
        c"Runs the neural render pass on both eyes and puts its picture in the headset.\nOff = the game's own DLSS picture, untouched."
    });
    const FAULTS: [&CStr; 13] = [
        c"",
        c"nvngx_dlssnr.dll (the DLSS 5 runtime) is not in the game's bin\\x64 folder.",
        c"An NGX function is missing.",
        c"The installed NGX runtime does not expose DLSS 5 NR for this game.",
        c"NGX crashed while starting.",
        c"Creating the neural render crashed.",
        c"The neural render pass crashed.",
        c"The game's DLSS picture is in a format this cannot read.",
        c"The DLSS hook could not be put in.",
        c"The port's DLSS 5 helper (cyberpunkvrport\\nvngx.dll_dlssnr.dll) is missing: install the release again.",
        c"The DLSS 5 runtime would not start on this GPU and driver.",
        c"The AMD runtime (cyberpunkvrport\\amdnr) is missing: install the port's AMDNR package.",
        c"The neural model is missing: make it from your own nvngx_dlssnr.dll with make_model.bat in cyberpunkvrport\\amdnr.",
    ];
    let (red, amber, green) = ([1.0, 0.4, 0.4, 1.0], [1.0, 0.8, 0.35, 1.0], [0.45, 0.9, 0.5, 1.0]);
    if get!(CyberpunkVR_NrDisabled) != 0 {
        let f = get!(CyberpunkVR_NrFault);
        let mut reason: &CStr = if f > 0 && (f as usize) < FAULTS.len() { FAULTS[f as usize] } else { c"NGX error." };
        // 5fa0c8b57: the driver's own refusal named
        if f == 3 && get!(CyberpunkVR_NrCreateResult) == 0xBAD0_000C {
            reason = c"the NVIDIA driver is too old for DLSS 5 (NGX: out of date). Update it to a driver with DLSS 5 (616.64 or newer).";
        }
        ui::text_colored(red, c"Stopped: %s", &[Arg::S(reason.as_ptr())]);
        if ui::button(c"Retry") {
            put!(CyberpunkVR_NrFault, 0);
            put!(CyberpunkVR_NrDisabled, 0);
        }
    } else if get!(CyberpunkVR_NrEnable) == 0 {
        ui::text_disabled(c"Off.", &[]);
    } else if get!(CyberpunkVR_NrArmed) == 0 {
        ui::text_colored(amber, if amd { c"Waiting for the game's FSR 3 or FSR 4." } else { c"Waiting for the game's DLSS." }, &[]);
    } else if get!(CyberpunkVR_NrInited) == 0 {
        ui::text_colored(amber, if amd { c"Waiting for the game's FSR 3 or FSR 4." } else { c"Waiting for the first DLSS frame." }, &[]);
    } else {
        let n = get!(CyberpunkVR_NrContexts);
        ui::text_colored(green, c"Running: %d eye context%s", &[Arg::I(n), Arg::S(if n == 1 { c"".as_ptr() } else { c"s".as_ptr() })]);
        match amd_status() {
            Some((0, _)) => ui::text_colored(amber, c"The AMD runtime is checking the GPU: the game's own picture until then.", &[]),
            Some((1, seconds)) => ui::text_colored(
                amber,
                c"The AMD runtime is building the network (%d s): the game's own picture until then.",
                &[Arg::I(seconds as i32)],
            ),
            Some((3, _)) => ui::text_colored(red, c"The AMD runtime has no network for this GPU or driver: the game's own picture stays.", &[]),
            _ => {}
        }
    }
    if get!(CyberpunkVR_NrEnable) == 0 {
        return;
    }
    let evals = get!(CyberpunkVR_NrEvals);
    ui::text_disabled(
        c"passes/s %.1f   left %u  right %u   last 0x%08X   create 0x%08X",
        &[
            Arg::F(get!(CyberpunkVR_NrPassesPerSec).into()),
            Arg::U(evals[0].into()),
            Arg::U(evals[1].into()),
            Arg::U(get!(CyberpunkVR_NrLastResult).into()),
            Arg::U(get!(CyberpunkVR_NrCreateResult).into()),
        ],
    );
    let stats = get!(CyberpunkVR_NrFrameStats);
    ui::text(
        c"Game frames/s %.1f   NR passes per frame %.2f (most %.0f)",
        &[Arg::F(stats[0].into()), Arg::F(stats[1].into()), Arg::F(stats[2].into())],
    );
    ui::tooltip(c"The game's Presents per second, and how many neural render passes ran between two of them:\n2 = one per eye, as it should be.");
    let g = get!(CyberpunkVR_NrGpuMs);
    ui::text(
        c"GPU ms  left: encode %.2f  NR %.2f  decode %.2f   right: encode %.2f  NR %.2f  decode %.2f",
        &g.map(|v| Arg::F(v.into())),
    );
    ui::tooltip(c"The GPU time of each eye's pass, averaged over a second: the colour encode, the neural\nrender model itself and the decode back onto the eye.");
    checkbox(c"Alternate eyes (one eye per frame)", &raw mut CyberpunkVR_NrAlternateEyes);
    ui::tooltip(c"Half the work: the left eye on even frames, the right on odd, the other eye showing\nthe game's own picture. Each eye's history updates at half rate and may shimmer.");
    checkbox(c"x2 pass (experimental)", &raw mut CyberpunkVR_NrDoublePass);
    ui::tooltip(c"Runs the neural render twice on each eye, the second pass on the first one's picture,\nbefore the frame goes on to frame generation: 4 passes per frame. Twice the GPU time and\nabout twice the video memory (a second neural render per eye). Off at every start.");
    combo(c"Working size", &raw mut CyberpunkVR_NrWorkScale, &[c"100 % (default)", c"75 %", c"50 %", c"25 %"]);
    ui::tooltip(c"The size the model works at, a side. Smaller = much less GPU time and video memory: 75 %% is\nabout half the pixels, 50 %% a quarter. Below 100 %% the model's change goes onto the game's\nfull-size picture, so its detail stays.");
    checkbox(c"8-bit model textures", &raw mut CyberpunkVR_NrProxy8);
    ui::tooltip(c"Half the memory and bandwidth for the picture the model reads and writes. Off = 16-bit.");

    crate::vr_widgets::section(c"MODEL");
    // the AMD runtime has no presets, but networks of its own
    if amd {
        let mut v = amd_network().load(Relaxed);
        if ui::combo(c"Network", &mut v, &[c"Full", c"Faster", c"Fastest (RX 9000)"]) {
            set_amd_network(v);
        }
        ui::tooltip(c"Full = the DLSS 5 network itself. Faster = a lighter version, its picture very close to it.\nFastest = lighter still, on an RX 9000; an RX 7000 runs Faster. A change builds the network\nagain: a few seconds of the game's own picture.");
    } else {
        combo(
            c"NR preset",
            &raw mut CyberpunkVR_NrPreset,
            &[c"Default", c"Preset #1", c"Preset #2", c"Preset #3", c"Preset #4", c"Preset #5", c"Preset #6"],
        );
        ui::tooltip(c"Applied when the neural render is created: turn it off and on again.");
    }
    combo(c"NR style", &raw mut CyberpunkVR_NrStyle, &[c"Natural", c"Cinematic", c"Style 2"]);
    slider(c"NR intensity", &raw mut CyberpunkVR_NrIntensity, 0.0, 2.0, c"%.2f");
    ui::tooltip(c"Up to 1: the model's own strength. Above 1: the change the model makes is pushed further\n(as the DLSS5 Visual Enhancer does). 0 = the game's picture.");
    slider(c"Local tone strength", &raw mut CyberpunkVR_NrLocalTone, 0.0, 1.0, c"%.2f");
    slider(c"Local structure strength", &raw mut CyberpunkVR_NrLocalStructure, 0.0, 1.0, c"%.2f");
    checkbox(c"Automatic mask", &raw mut CyberpunkVR_NrAutoMask);
    ui::tooltip(c"The model finds the skin in the picture itself and gives it its own structure strength.");
    ui::begin_disabled(get!(CyberpunkVR_NrAutoMask) == 0);
    slider(c"Skin structure strength", &raw mut CyberpunkVR_NrSkinStructure, 0.0, 1.0, c"%.2f");
    ui::end_disabled();
    // ImGuiHoveredFlags_AllowWhenDisabled
    if ui::is_item_hovered_flags(1 << 10) {
        ui::set_tooltip(c"The structure strength on skin. Needs the automatic mask.", &[]);
    }

    crate::vr_widgets::section(c"MOTION / DEPTH");
    combo(
        c"Motion scale",
        &raw mut CyberpunkVR_NrMVecScaleMode,
        &[c"As given", c"As DLSS (render size)", c"As DLSS, inverted", c"Output size"],
    );
    ui::tooltip(c"How the game's motion vectors become pixels for the model. A wrong one is moving colour\nnoise; \"As DLSS\" is what the game's own DLSS gets.");
    slider(c"Motion scale X", &raw mut CyberpunkVR_NrMotionScaleX, -2.0, 2.0, c"%.3f");
    slider(c"Motion scale Y", &raw mut CyberpunkVR_NrMotionScaleY, -2.0, 2.0, c"%.3f");
    combo(c"Depth", &raw mut CyberpunkVR_NrDepthConversion, &[c"Game (reversed)", c"Not inverted", c"Inverted"]);
    checkbox(c"Reset the history every frame", &raw mut CyberpunkVR_NrReset);
    ui::tooltip(c"Diagnostic: no temporal accumulation. Moving noise that stops with this on is the motion\nscale; noise that stays is the colour input.");

    crate::vr_widgets::section(c"COLOUR");
    slider(c"Colour strength", &raw mut CyberpunkVR_NrColorStrength, 0.0, 1.0, c"%.2f");
    ui::tooltip(c"How much of the neural render's picture replaces the game's: 0 = none, 1 = all.");
    ui::begin_disabled(get!(CyberpunkVR_NrWorkScale) != 0);
    checkbox(c"Keep the game's detail (ratio resolve)", &raw mut CyberpunkVR_NrRatioResolve);
    ui::end_disabled();
    ui::tooltip(c"Puts the model's change on the game's picture instead of showing the model's picture.\nAlways on below 100 %% working size.");
    slider(c"Scene paper white", &raw mut CyberpunkVR_NrPaperWhite, 0.1, 4.0, c"%.2f");
    ui::tooltip(c"The scene brightness taken as white when the HDR picture is mapped for the model.");
}

#[cfg(test)]
mod tests {
    #[test]
    fn ngx_failures_are_the_bad_range() {
        assert!(super::ngx_failed(0xBAD0_0005));
        assert!(super::ngx_failed(0xBAD0_000C));
        assert!(!super::ngx_failed(1));
        assert!(!super::ngx_failed(0xDEAD_0003));
    }
    #[test]
    fn the_working_size_is_even_and_never_above_the_area() {
        use super::work_size;
        assert_eq!(work_size([1701, 999], 0), [1701, 999]);
        assert_eq!(work_size([2536, 2040], 1), [1902, 1530]);
        assert_eq!(work_size([2536, 2040], 2), [1268, 1020]);
        assert_eq!(work_size([100, 60], 3), [64, 60]);
        assert_eq!(work_size([1000, 1000], 9), [250, 250]);
    }
    #[test]
    fn timer_ring_indices() {
        use super::Timer;
        assert_eq!(Timer::index(0, 0, 0), 0);
        assert_eq!(Timer::index(0, 1, 3), 7);
        assert_eq!(Timer::index(0, 3, 3), 15);
        assert_eq!(Timer::index(1, 0, 0), 16);
        assert_eq!(Timer::index(16, 0, 0), 0);
        assert_eq!(Timer::index(15, 3, 3), 16 * 4 * 4 - 1);
    }
}
