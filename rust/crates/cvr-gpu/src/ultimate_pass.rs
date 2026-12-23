//! THE ULTIMATE PAGE'S LOOK, one eye at a time: an eye's picture copied out of the presented backbuffer, its colours
//! worked on and drawn into the capture the headset gets -- CAS with it (the sharpening sharpen_pass.rs would do), so an
//! eye still costs one full-size draw. In order: CAS, debanding, the scene's colour cast taken out, local contrast, the
//! LUT, exposure, contrast (fixed, and around the scene's own brightness), saturation, bloom, black level, gamma,
//! dithering. Everything on the encoded (display) values, as graders and their LUTs work.
//!
//! What needs the surroundings of a pixel reads a small blurred chain made from the same eye (a quarter of the size and
//! below, compute), so nothing crosses from one eye into the other; what needs the whole scene reads its mean colour,
//! measured on the first eye only and eased over time, so both eyes are always treated alike.
use core::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cvr_host::log;
use windows::core::Interface;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::lut_file::Lut;
use crate::sharpen_pass::{blob_text, color_view_format, compile, is_srgb, strength, transition, VERTEX_SHADER};

const PIXEL_SHADER: &str = r#"
cbuffer LookCB : register(b0) {
    float casSharpness, casShare, srgbTarget, exposure;
    float contrast, adaptive, invGamma, black;
    float saturation, vibrance, localContrast, neutral;
    float bloom, lutShare, lutSize, deband;
    float dither, blurred, unused0, unused1;
};
Texture2D<float4> g_source : register(t0);
Texture3D<float4> g_lut : register(t1);
Texture2D<float4> g_blur : register(t2);
StructuredBuffer<float4> g_scene : register(t3);
SamplerState g_linear : register(s0);

static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);

float Noise(float2 p) { return frac(52.9829189 * frac(dot(p, float2(0.06711056, 0.00583715)))); }

// An S-curve through (0,0), (pivot,pivot) and (1,1), its slope at the pivot k.
float3 Curve(float3 c, float pivot, float k) {
    float3 low = pivot * pow(saturate(c / pivot), k);
    float3 high = 1.0 - (1.0 - pivot) * pow(saturate((1.0 - c) / (1.0 - pivot)), k);
    return float3(c.r < pivot ? low.r : high.r, c.g < pivot ? low.g : high.g, c.b < pivot ? low.b : high.b);
}
float3 Grade(float3 c) {
    float3 uvw = c * ((lutSize - 1.0) / lutSize) + 0.5 / lutSize;
    return lerp(c, g_lut.SampleLevel(g_linear, uvw, 0).rgb, lutShare);
}

float4 PSMain(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target {
    uint w, h;
    g_source.GetDimensions(w, h);
    const int2 at = int2(position.xy);
    const int2 last = int2(w, h) - 1;
    #define TAP(dx, dy) g_source.Load(int3(clamp(at + int2(dx, dy), int2(0, 0), last), 0)).rgb
    const float3 source = TAP(0, 0);
    float3 c = source;
    if (casShare > 0.0) {
        float3 a = TAP(-1, -1), b = TAP(0, -1), d = TAP(1, -1);
        float3 e = TAP(-1, 0), f = TAP(1, 0);
        float3 g = TAP(-1, 1), i = TAP(0, 1), j = TAP(1, 1);
        float3 mn = min(min(min(e, c), min(f, b)), i);
        mn += min(mn, min(min(a, d), min(g, j)));
        float3 mx = max(max(max(e, c), max(f, b)), i);
        mx += max(mx, max(max(a, d), max(g, j)));
        float3 amp = sqrt(saturate(min(mn, 2.0 - mx) * rcp(max(mx, 1e-5))));
        float3 wt = amp * (-1.0 / (8.0 - 3.0 * saturate(casSharpness)));
        float3 sharp = saturate((b * wt + e * wt + f * wt + i * wt + c) * rcp(1.0 + 4.0 * wt));
        c = saturate(lerp(c, sharp, casShare));
    }
    if (deband > 0.0) {
        // A step smaller than two codes between a pixel and all four of its far neighbours is a band, not a detail.
        float angle = 6.2831853 * Noise(position.xy), reach = 6.0 + 18.0 * Noise(position.yx + 17.0);
        int2 o = int2(round(reach * float2(cos(angle), sin(angle))));
        float3 p = TAP(o.x, o.y), q = TAP(-o.x, -o.y), r = TAP(-o.y, o.x), s = TAP(o.y, -o.x);
        float3 off = max(max(abs(p - source), abs(q - source)), max(abs(r - source), abs(s - source)));
        if (max(off.r, max(off.g, off.b)) < 2.5 / 255.0) c += (p + q + r + s) * 0.25 - source;
    }
    float4 blur = 0.0;
    float3 scene = 0.5;
    if (blurred > 0.0) {
        blur = g_blur.SampleLevel(g_linear, uv, 0);
        scene = g_scene[0].rgb;
    }
    if (neutral > 0.0) {
        c *= lerp(1.0, clamp(dot(scene, LUMA) / max(scene, 0.02), 0.6, 1.6), neutral);
    }
    if (localContrast > 0.0) {
        float ratio = (dot(source, LUMA) + 0.05) / (dot(blur.rgb, LUMA) + 0.05);
        c *= pow(clamp(ratio, 0.5, 2.0), localContrast);
    }
    c = saturate(c);
    if (lutSize > 0.0) c = saturate(Grade(c));
    c = saturate(c * exposure);
    if (contrast != 1.0) c = Curve(c, 0.5, contrast);
    if (adaptive != 1.0) {
        float3 seen = scene;
        if (lutSize > 0.0) seen = Grade(saturate(scene));
        c = Curve(c, clamp(dot(seen, LUMA), 0.15, 0.6), adaptive);
    }
    float spread = max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b));
    float strength = saturation * (1.0 + vibrance * (1.0 - spread));
    if (strength != 1.0) {
        float grey = dot(c, LUMA);
        c = saturate(grey + (c - grey) * strength);
    }
    if (bloom > 0.0) {
        float3 glow = blur.rgb / max(max(blur.r, max(blur.g, blur.b)), 0.05) * (blur.a * bloom);
        c = 1.0 - (1.0 - c) * (1.0 - saturate(glow));
    }
    c = saturate(c * (1.0 - black) + black);
    if (invGamma != 1.0) c = pow(c, invGamma);
    if (dither > 0.0) c = saturate(c + (Noise(position.xy) - 0.5) / 255.0);
    if (srgbTarget > 0.5) {
        c = float3(c.r <= 0.04045 ? c.r / 12.92 : pow((c.r + 0.055) / 1.055, 2.4),
                   c.g <= 0.04045 ? c.g / 12.92 : pow((c.g + 0.055) / 1.055, 2.4),
                   c.b <= 0.04045 ? c.b / 12.92 : pow((c.b + 0.055) / 1.055, 2.4));
    }
    return float4(c, 1.0);
}
"#;

/// The chain: `FirstCS` the eye at a quarter of its size, the share of it over the bloom's threshold in alpha; `DownCS`
/// and `UpCS` a dual filter's halves; `SceneCS` the scene's mean colour from the smallest level.
const CHAIN_SHADERS: &str = r#"
cbuffer ChainCB : register(b0) {
    uint2 size;      // the output's
    float threshold; // FirstCS
    float ease;      // SceneCS: the share of the new measure
};
Texture2D<float4> g_from : register(t0);
Texture2D<float4> g_same : register(t1);
SamplerState g_linear : register(s0);
RWTexture2D<float4> g_out : register(u0);

float2 Texel() { uint w, h; g_from.GetDimensions(w, h); return 1.0 / float2(w, h); }
#define S(p) g_from.SampleLevel(g_linear, p, 0)

[numthreads(8, 8, 1)]
void FirstCS(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float2 uv = (id.xy + 0.5) / size, t = Texel();
    float4 sum = 0.0;
    for (int i = 0; i < 4; i++) {
        float3 c = S(uv + t * float2((i & 1) ? 1.0 : -1.0, (i & 2) ? 1.0 : -1.0)).rgb;
        sum += float4(c, saturate((max(c.r, max(c.g, c.b)) - threshold) / (1.0 - threshold)));
    }
    g_out[id.xy] = sum * 0.25;
}
[numthreads(8, 8, 1)]
void DownCS(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float2 uv = (id.xy + 0.5) / size, t = Texel();
    g_out[id.xy] = (S(uv) * 4.0 + S(uv - t) + S(uv + t) + S(uv + float2(t.x, -t.y)) + S(uv + float2(-t.x, t.y))) / 8.0;
}
[numthreads(8, 8, 1)]
void UpCS(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float2 uv = (id.xy + 0.5) / size, t = Texel() * 0.5;
    float4 wide = S(uv + float2(-2.0 * t.x, 0.0)) + S(uv + float2(2.0 * t.x, 0.0)) + S(uv + float2(0.0, -2.0 * t.y)) + S(uv + float2(0.0, 2.0 * t.y));
    wide += 2.0 * (S(uv + t) + S(uv - t) + S(uv + float2(t.x, -t.y)) + S(uv + float2(-t.x, t.y)));
    g_out[id.xy] = lerp(g_same.Load(int3(id.xy, 0)), wide / 12.0, 0.6);
}
"#;
const SCENE_SHADER: &str = r#"
cbuffer ChainCB : register(b0) {
    uint2 size;
    float threshold;
    float ease;
};
Texture2D<float4> g_from : register(t0);
SamplerState g_linear : register(s0);
RWStructuredBuffer<float4> g_scene : register(u0);

[numthreads(1, 1, 1)]
void SceneCS() {
    // The middle of the eye: its edges are the headset's black hidden area.
    float3 sum = 0.0;
    for (int y = 0; y < 16; y++)
        for (int x = 0; x < 16; x++)
            sum += g_from.SampleLevel(g_linear, 0.15 + 0.7 * (float2(x, y) + 0.5) / 16.0, 0).rgb;
    float3 mean = sum / 256.0;
    if (ease < 1.0) mean = lerp(g_scene[0].rgb, mean, ease);
    g_scene[0] = float4(mean, 1.0);
}
"#;

/// What the pass does to an eye; `Look::NONE` gives the picture back as it was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The sharpening's emphasis and amount, as sharpen_pass.rs takes them.
    pub cas_sharpness: f32,
    pub cas_amount: f32,
    /// Stops.
    pub exposure: f32,
    /// Shares: 0 nothing, 1 the whole effect; contrast and black -1 to 1, saturation and gamma 1 as they are.
    pub contrast: f32,
    pub adaptive_contrast: f32,
    pub gamma: f32,
    pub black: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub local_contrast: f32,
    pub neutral: f32,
    pub bloom: f32,
    pub bloom_threshold: f32,
    pub lut: f32,
    pub deband: bool,
    pub dither: bool,
}
impl Look {
    pub const NONE: Look = Look {
        cas_sharpness: 0.0,
        cas_amount: 0.0,
        exposure: 0.0,
        contrast: 0.0,
        adaptive_contrast: 0.0,
        gamma: 1.0,
        black: 0.0,
        saturation: 1.0,
        vibrance: 0.0,
        local_contrast: 0.0,
        neutral: 0.0,
        bloom: 0.0,
        bloom_threshold: 0.7,
        lut: 0.0,
        deband: false,
        dither: false,
    };
    /// Whether the blurred chain and the scene's mean are read.
    fn blurred(&self) -> bool {
        self.adaptive_contrast > 0.0 || self.local_contrast > 0.0 || self.neutral > 0.0 || self.bloom > 0.0
    }
    /// LookCB's values.
    fn constants(&self, srgb: bool, lut_size: usize) -> [f32; CONSTANTS] {
        let (cas_sharpness, cas_share) = strength(self.cas_sharpness, self.cas_amount);
        let on = |b: bool| if b { 1.0 } else { 0.0 };
        [
            cas_sharpness,
            cas_share,
            on(srgb),
            // stops are of light; the picture is encoded
            (self.exposure / 2.2).exp2(),
            1.0 + self.contrast,
            1.0 + 0.5 * self.adaptive_contrast,
            1.0 / self.gamma,
            self.black,
            self.saturation,
            self.vibrance,
            0.6 * self.local_contrast,
            0.7 * self.neutral,
            self.bloom,
            self.lut,
            if self.lut > 0.0 { lut_size as f32 } else { 0.0 },
            on(self.deband),
            on(self.dither),
            on(self.blurred()),
            0.0,
            0.0,
        ]
    }
}

const CONSTANTS: usize = 20;
/// The chain's levels: a quarter, an eighth, a 16th and a 32nd of the eye on the way down, a 16th and an eighth back up.
const LEVELS: [u32; 6] = [4, 8, 16, 32, 16, 8];
/// Each dispatch of the chain: its shader, the level it reads (`EYE`: the eye's copy), the level it blends with, and the
/// level it writes.
const EYE: usize = usize::MAX;
const CHAIN: [(usize, usize, usize, usize); 6] = [(0, EYE, EYE, 0), (1, 0, 0, 1), (1, 1, 1, 2), (1, 2, 2, 3), (2, 3, 2, 4), (2, 4, 1, 5)];
/// The blurred picture the final draw reads, and the level the scene is measured on.
const BLUR: usize = 5;
const SMALLEST: usize = 3;
/// The heap: the draw's four views, then three for each dispatch (the scene's last).
const DRAW_VIEWS: u32 = 4;
const DISPATCH_VIEWS: u32 = 3;
const VIEWS: u32 = DRAW_VIEWS + DISPATCH_VIEWS * (CHAIN.len() as u32 + 1);
const READ: D3D12_RESOURCE_STATES =
    D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0);
/// How fast the scene's measure follows it (seconds), and the pause after which it starts again.
const SCENE_EASE: f32 = 0.8;
const SCENE_GAP: f32 = 1.0;
const CHAIN_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
const LUT_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_UNORM;

struct Pipelines {
    draw_root: ID3D12RootSignature,
    draw: ID3D12PipelineState,
    chain_root: ID3D12RootSignature,
    /// FirstCS, DownCS, UpCS, SceneCS.
    chain: [ID3D12PipelineState; 4],
}
struct State {
    device: ID3D12Device,
    color_format: DXGI_FORMAT,
    width: u32,
    height: u32,
    pipelines: Pipelines,
    rtv_heap: ID3D12DescriptorHeap,
    /// The eye's copy (rests in COPY_DEST), the chain (rests in READ), the scene's mean (a buffer).
    scratch: ID3D12Resource,
    levels: Vec<ID3D12Resource>,
    scene: ID3D12Resource,
    scene_at: Option<Instant>,
    /// The views, made again with each LUT; its texture, and the file's colours it holds.
    heap: ID3D12DescriptorHeap,
    lut: Option<(Arc<Lut>, ID3D12Resource)>,
}
// SAFETY: free-threaded D3D12 objects, used under the pass's mutex.
unsafe impl Send for State {}

fn level_size(width: u32, height: u32, level: usize) -> (u32, u32) {
    ((width / LEVELS[level]).max(1), (height / LEVELS[level]).max(1))
}

fn root_signature(device: &ID3D12Device, constants: u32, srvs: u32, uavs: u32, flags: D3D12_ROOT_SIGNATURE_FLAGS) -> Option<ID3D12RootSignature> {
    let range = |kind, count, offset| D3D12_DESCRIPTOR_RANGE {
        RangeType: kind,
        NumDescriptors: count,
        OffsetInDescriptorsFromTableStart: offset,
        ..Default::default()
    };
    let ranges = [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, srvs, 0), range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, uavs, srvs)];
    let parameters = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: constants },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: if uavs != 0 { 2 } else { 1 },
                    pDescriptorRanges: ranges.as_ptr(),
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
    ];
    let sampler = D3D12_STATIC_SAMPLER_DESC {
        Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        MaxLOD: D3D12_FLOAT32_MAX,
        ..Default::default()
    };
    let desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: 2,
        pParameters: parameters.as_ptr(),
        NumStaticSamplers: 1,
        pStaticSamplers: &sampler,
        Flags: flags,
    };
    let (mut blob, mut errors): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    // SAFETY: the descriptions above outlive the calls.
    unsafe {
        if D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, Some(&mut errors)).is_err() {
            log!("[ultimate] root signature: {}\n", blob_text(&errors));
            return None;
        }
        let blob = blob?;
        device.CreateRootSignature(0, core::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())).ok()
    }
}
pub(crate) fn bytecode(b: &ID3DBlob) -> D3D12_SHADER_BYTECODE {
    // SAFETY: the blob's own buffer.
    unsafe { D3D12_SHADER_BYTECODE { pShaderBytecode: b.GetBufferPointer(), BytecodeLength: b.GetBufferSize() } }
}
fn pipelines(device: &ID3D12Device, color_format: DXGI_FORMAT) -> Option<Pipelines> {
    let draw_root = root_signature(device, CONSTANTS as u32, DRAW_VIEWS, 0, D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT)?;
    let chain_root = root_signature(device, 4, 2, 1, D3D12_ROOT_SIGNATURE_FLAG_NONE)?;
    let vs = compile(VERTEX_SHADER, c"VSMain", c"vs_5_0")?;
    let ps = compile(PIXEL_SHADER, c"PSMain", c"ps_5_0")?;
    let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        // SAFETY: borrowed for the call, without a reference of its own.
        pRootSignature: unsafe { core::mem::transmute_copy(&draw_root) },
        VS: bytecode(&vs),
        PS: bytecode(&ps),
        PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        NumRenderTargets: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        SampleMask: u32::MAX,
        ..Default::default()
    };
    desc.RTVFormats[0] = color_format;
    desc.RasterizerState.FillMode = D3D12_FILL_MODE_SOLID;
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
    // SAFETY: the description and its shaders outlive the call.
    let draw = unsafe { device.CreateGraphicsPipelineState(&desc) }.ok()?;
    let compute = |source: &str, entry| -> Option<ID3D12PipelineState> {
        let cs = compile(source, entry, c"cs_5_0")?;
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            // SAFETY: as above.
            pRootSignature: unsafe { core::mem::transmute_copy(&chain_root) },
            CS: bytecode(&cs),
            ..Default::default()
        };
        // SAFETY: as above.
        unsafe { device.CreateComputePipelineState(&desc) }.ok()
    };
    let chain = [
        compute(CHAIN_SHADERS, c"FirstCS")?,
        compute(CHAIN_SHADERS, c"DownCS")?,
        compute(CHAIN_SHADERS, c"UpCS")?,
        compute(SCENE_SHADER, c"SceneCS")?,
    ];
    Some(Pipelines { draw_root, draw, chain_root, chain })
}

pub(crate) fn resource(device: &ID3D12Device, heap: D3D12_HEAP_TYPE, desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES) -> Option<ID3D12Resource> {
    resource_cleared_to(device, heap, desc, state, None)
}
/// With the value its clears use: the fast one, and without the debug layer's remark.
pub(crate) fn resource_cleared_to(device: &ID3D12Device, heap: D3D12_HEAP_TYPE, desc: &D3D12_RESOURCE_DESC, state: D3D12_RESOURCE_STATES, clear: Option<(DXGI_FORMAT, [f32; 4])>) -> Option<ID3D12Resource> {
    let clear = clear.map(|(format, color)| D3D12_CLEAR_VALUE { Format: format, Anonymous: D3D12_CLEAR_VALUE_0 { Color: color } });
    let heap = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
    let mut made = None;
    // SAFETY: the descriptions outlive the call.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, clear.as_ref().map(core::ptr::from_ref), &mut made) }.ok()?;
    made
}
pub(crate) fn texture_desc(format: DXGI_FORMAT, width: u32, height: u32, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: width.into(),
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: flags,
        ..Default::default()
    }
}
pub(crate) fn buffer_desc(size: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    }
}
pub(crate) fn heap(device: &ID3D12Device, kind: D3D12_DESCRIPTOR_HEAP_TYPE, count: u32, flags: D3D12_DESCRIPTOR_HEAP_FLAGS) -> Option<ID3D12DescriptorHeap> {
    // SAFETY: the description on the stack.
    unsafe { device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: kind, NumDescriptors: count, Flags: flags, NodeMask: 0 }) }.ok()
}

/// The views of the pass's textures (`VIEWS`), the LUT's a null one without it.
fn views(
    device: &ID3D12Device,
    scratch: &ID3D12Resource,
    levels: &[ID3D12Resource],
    scene: &ID3D12Resource,
    lut: Option<&ID3D12Resource>,
) -> Option<ID3D12DescriptorHeap> {
    let views = heap(device, D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, VIEWS, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE)?;
    // SAFETY (whole body): live resources, views into the heap made above, descriptions outliving their calls.
    unsafe {
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let start = views.GetCPUDescriptorHandleForHeapStart().ptr;
        let at = |n: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + n as usize * step };
        let picture = |n: u32, r: &ID3D12Resource| {
            let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: r.GetDesc().Format,
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
            };
            device.CreateShaderResourceView(r, Some(&view), at(n));
        };
        picture(0, scratch);
        let cube = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: LUT_FORMAT,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE3D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture3D: D3D12_TEX3D_SRV { MipLevels: 1, ..Default::default() } },
        };
        device.CreateShaderResourceView(lut, Some(&cube), at(1));
        picture(2, &levels[BLUR]);
        let mean = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_UNKNOWN,
            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_SRV { NumElements: 1, StructureByteStride: 16, ..Default::default() },
            },
        };
        device.CreateShaderResourceView(scene, Some(&mean), at(3));
        let level = |n: usize| if n == EYE { scratch } else { &levels[n] };
        let mut n = DRAW_VIEWS;
        for (_, from, same, to) in CHAIN {
            picture(n, level(from));
            picture(n + 1, level(same));
            let out = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: CHAIN_FORMAT,
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV::default() },
            };
            device.CreateUnorderedAccessView(&levels[to], None, Some(&out), at(n + 2));
            n += DISPATCH_VIEWS;
        }
        picture(n, &levels[SMALLEST]);
        picture(n + 1, &levels[SMALLEST]);
        let mean = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_UNKNOWN,
            ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_UAV { NumElements: 1, StructureByteStride: 16, ..Default::default() },
            },
        };
        device.CreateUnorderedAccessView(scene, None, Some(&mean), at(n + 2));
    }
    Some(views)
}

fn build(device: &ID3D12Device, color_format: DXGI_FORMAT, width: u32, height: u32) -> Option<State> {
    let pipelines = pipelines(device, color_format)?;
    let rtv_heap = heap(device, D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, D3D12_DESCRIPTOR_HEAP_FLAG_NONE)?;
    let texture = |format, w, h, flags, state| resource(device, D3D12_HEAP_TYPE_DEFAULT, &texture_desc(format, w, h, flags), state);
    let scratch = texture(color_view_format(color_format), width, height, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST)?;
    let levels = (0..LEVELS.len())
        .map(|n| {
            let (w, h) = level_size(width, height, n);
            texture(CHAIN_FORMAT, w, h, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, READ)
        })
        .collect::<Option<Vec<_>>>()?;
    let scene = buffer_desc(16, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    let scene = resource(device, D3D12_HEAP_TYPE_DEFAULT, &scene, D3D12_RESOURCE_STATE_COMMON)?;
    let heap = views(device, &scratch, &levels, &scene, None)?;
    log!("[ultimate] the look's pass made: {width}x{height} an eye, format {}\n", color_format.0);
    Some(State { device: device.clone(), color_format, width, height, pipelines, rtv_heap, scratch, levels, scene, scene_at: None, heap, lut: None })
}

/// The filled buffer a LUT's texture is copied from, and where its texels lie in it.
type Upload = (ID3D12Resource, D3D12_PLACED_SUBRESOURCE_FOOTPRINT);
/// The LUT's texture (in COPY_DEST) and its upload.
fn lut_texture(device: &ID3D12Device, lut: &Lut) -> Option<(ID3D12Resource, Upload)> {
    let n = lut.size as u32;
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D,
        DepthOrArraySize: n as u16,
        ..texture_desc(LUT_FORMAT, n, n, D3D12_RESOURCE_FLAG_NONE)
    };
    let cube = resource(device, D3D12_HEAP_TYPE_DEFAULT, &desc, D3D12_RESOURCE_STATE_COPY_DEST)?;
    let (mut layout, mut total) = (D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(), 0u64);
    // SAFETY: out-parameters on the stack.
    unsafe { device.GetCopyableFootprints(&desc, 0, 1, 0, Some(&mut layout), None, None, Some(&mut total)) };
    let upload = resource(device, D3D12_HEAP_TYPE_UPLOAD, &buffer_desc(total, D3D12_RESOURCE_FLAG_NONE), D3D12_RESOURCE_STATE_GENERIC_READ)?;
    let pitch = layout.Footprint.RowPitch as usize;
    // SAFETY: the buffer mapped whole; each row of the cube written within its pitch, inside `total`.
    unsafe {
        let mut p: *mut c_void = core::ptr::null_mut();
        upload.Map(0, None, Some(&mut p)).ok()?;
        for (row, texels) in lut.texels.chunks_exact(lut.size).enumerate() {
            let to = p.cast::<u8>().add(layout.Offset as usize + row * pitch);
            core::ptr::copy_nonoverlapping(texels.as_ptr().cast::<u8>(), to, texels.len() * 8);
        }
        upload.Unmap(0, None);
    }
    Some((cube, (upload, layout)))
}

pub(crate) fn location(r: &ID3D12Resource, footprint: Option<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>) -> D3D12_TEXTURE_COPY_LOCATION {
    // SAFETY: a borrowed reference for the copy's recording, not released by it.
    let resource = unsafe { core::mem::transmute_copy(r) };
    match footprint {
        Some(f) => D3D12_TEXTURE_COPY_LOCATION {
            pResource: resource,
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: f },
        },
        None => D3D12_TEXTURE_COPY_LOCATION {
            pResource: resource,
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        },
    }
}

/// One eye to work on: the `dst`-sized region of `src` (in COPY_SOURCE) whose left edge is column `x`, drawn into `dst`
/// (in `dst_state` before and after). `first`: the eye the scene is measured on, recorded before the other. `src` is not
/// kept alive here (a swapchain buffer must not outlive its swapchain's resize): it must live until the list has run.
pub struct Eye<'a> {
    pub src: &'a ID3D12Resource,
    pub x: u32,
    pub dst: &'a ID3D12Resource,
    pub dst_state: D3D12_RESOURCE_STATES,
    pub first: bool,
}

impl State {
    /// The texture and views for `lut` when it is another one: its upload, for `record` to copy from. None: not made,
    /// the old ones stay.
    fn take_lut(&mut self, lut: Option<&Arc<Lut>>) -> Option<Option<Upload>> {
        let same = match (&self.lut, lut) {
            (Some((held, _)), Some(wanted)) => Arc::ptr_eq(held, wanted),
            (None, None) => true,
            _ => false,
        };
        if same {
            return Some(None);
        }
        let Some(wanted) = lut else {
            self.heap = views(&self.device, &self.scratch, &self.levels, &self.scene, None)?;
            self.lut = None;
            return Some(None);
        };
        let (cube, upload) = lut_texture(&self.device, wanted)?;
        self.heap = views(&self.device, &self.scratch, &self.levels, &self.scene, Some(&cube))?;
        self.lut = Some((wanted.clone(), cube));
        Some(Some(upload))
    }
    fn table(&self, n: u32) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        // SAFETY: the pass's own heap.
        unsafe {
            let step = self.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            D3D12_GPU_DESCRIPTOR_HANDLE { ptr: self.heap.GetGPUDescriptorHandleForHeapStart().ptr + u64::from(n * step) }
        }
    }
    /// The share of a new measure in the scene's mean: all of it at first and after a pause.
    fn scene_ease(&mut self, now: Instant) -> f32 {
        let past = self.scene_at.replace(now).map_or(f32::MAX, |then| now.saturating_duration_since(then).as_secs_f32());
        if past > SCENE_GAP {
            1.0
        } else {
            1.0 - (-past / SCENE_EASE).exp()
        }
    }
    unsafe fn chain(&mut self, list: &ID3D12GraphicsCommandList, look: &Look, first: bool) {
        let ease = if first { self.scene_ease(Instant::now()) } else { 0.0 };
        // SAFETY (whole body): the caller's recording list and the pass's own objects.
        unsafe {
            list.SetComputeRootSignature(&self.pipelines.chain_root);
            let dispatch = |n: usize, shader: usize, size: (u32, u32)| {
                let constants = [size.0, size.1, look.bloom_threshold.to_bits(), ease.to_bits()];
                list.SetPipelineState(&self.pipelines.chain[shader]);
                list.SetComputeRoot32BitConstants(0, 4, constants.as_ptr().cast(), 0);
                list.SetComputeRootDescriptorTable(1, self.table(DRAW_VIEWS + DISPATCH_VIEWS * n as u32));
                list.Dispatch(size.0.div_ceil(8), size.1.div_ceil(8), 1);
            };
            for (n, (shader, _, _, to)) in CHAIN.into_iter().enumerate() {
                list.ResourceBarrier(&[transition(&self.levels[to], READ, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
                dispatch(n, shader, level_size(self.width, self.height, to));
                list.ResourceBarrier(&[transition(&self.levels[to], D3D12_RESOURCE_STATE_UNORDERED_ACCESS, READ)]);
            }
            if first {
                // A buffer: in COMMON at every list's start, promoted by its first use.
                dispatch(CHAIN.len(), 3, (1, 1));
                list.ResourceBarrier(&[transition(&self.scene, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, READ)]);
            }
        }
    }
    unsafe fn record(&mut self, list: &ID3D12GraphicsCommandList, eye: &Eye, look: &Look, lut: Option<&Arc<Lut>>) -> bool {
        let Some(new_lut) = self.take_lut(lut) else { return false };
        let mut kept = vec![
            eye.dst.as_raw(),
            self.scratch.as_raw(),
            self.scene.as_raw(),
            self.heap.as_raw(),
            self.rtv_heap.as_raw(),
            self.pipelines.draw_root.as_raw(),
            self.pipelines.draw.as_raw(),
            self.pipelines.chain_root.as_raw(),
        ];
        kept.extend(self.levels.iter().map(|l| l.as_raw()));
        kept.extend(self.pipelines.chain.iter().map(|p| p.as_raw()));
        kept.extend(self.lut.iter().map(|(_, cube)| cube.as_raw()));
        kept.extend(new_lut.iter().map(|(upload, _)| upload.as_raw()));
        if !crate::command_resources::keep(list, &kept) {
            // A new LUT's copy is not recorded then: it is taken again next time.
            if new_lut.is_some() {
                self.lut = None;
            }
            return false;
        }
        // SAFETY (whole body): the caller's recording list and live resources, in the states `Eye` and `State` name.
        unsafe {
            if let (Some((upload, layout)), Some((_, cube))) = (&new_lut, &self.lut) {
                list.CopyTextureRegion(&location(cube, None), 0, 0, 0, &location(upload, Some(*layout)), None);
                list.ResourceBarrier(&[transition(cube, D3D12_RESOURCE_STATE_COPY_DEST, READ)]);
            }
            let region = D3D12_BOX { left: eye.x, top: 0, front: 0, right: eye.x + self.width, bottom: self.height, back: 1 };
            list.CopyTextureRegion(&location(&self.scratch, None), 0, 0, 0, &location(eye.src, None), Some(&region));
            list.ResourceBarrier(&[transition(&self.scratch, D3D12_RESOURCE_STATE_COPY_DEST, READ)]);
            list.SetDescriptorHeaps(&[Some(self.heap.clone())]);
            if look.blurred() {
                self.chain(list, look, eye.first);
            }
            let retarget = eye.dst_state != D3D12_RESOURCE_STATE_RENDER_TARGET;
            if retarget {
                list.ResourceBarrier(&[transition(eye.dst, eye.dst_state, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
            }
            let rtv = self.rtv_heap.GetCPUDescriptorHandleForHeapStart();
            let view = D3D12_RENDER_TARGET_VIEW_DESC {
                Format: self.color_format,
                ViewDimension: D3D12_RTV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            self.device.CreateRenderTargetView(eye.dst, Some(&view), rtv);
            let (width, height) = (self.width as f32, self.height as f32);
            list.RSSetViewports(&[D3D12_VIEWPORT { Width: width, Height: height, MaxDepth: 1.0, ..Default::default() }]);
            list.RSSetScissorRects(&[RECT { left: 0, top: 0, right: self.width as i32, bottom: self.height as i32 }]);
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            list.SetGraphicsRootSignature(&self.pipelines.draw_root);
            list.SetPipelineState(&self.pipelines.draw);
            let constants = look.constants(is_srgb(self.color_format), self.lut.as_ref().map_or(0, |(l, _)| l.size));
            list.SetGraphicsRoot32BitConstants(0, CONSTANTS as u32, constants.as_ptr().cast(), 0);
            list.SetGraphicsRootDescriptorTable(1, self.table(0));
            list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            list.DrawInstanced(3, 1, 0, 0);
            if retarget {
                list.ResourceBarrier(&[transition(eye.dst, D3D12_RESOURCE_STATE_RENDER_TARGET, eye.dst_state)]);
            }
            list.ResourceBarrier(&[transition(&self.scratch, READ, D3D12_RESOURCE_STATE_COPY_DEST)]);
        }
        true
    }
}

/// The pass, its objects made at first use for the device, the format and the eye's size.
pub struct Pass {
    state: Mutex<Option<State>>,
}
impl Pass {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Pass {
        Pass { state: Mutex::new(None) }
    }
    /// The eye drawn with `look` and `lut`; false records nothing (the caller copies it as it would have).
    pub fn record(&self, device: &ID3D12Device, list: &ID3D12GraphicsCommandList, eye: &Eye, look: &Look, lut: Option<&Arc<Lut>>) -> bool {
        // SAFETY: live resources.
        let (sd, dd) = unsafe { (eye.src.GetDesc(), eye.dst.GetDesc()) };
        let view = color_view_format(dd.Format);
        let format = if is_srgb(dd.Format) { dd.Format } else { view };
        let (width, height) = (dd.Width as u32, dd.Height);
        let plain = |d: &D3D12_RESOURCE_DESC| {
            d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
                && d.DepthOrArraySize == 1
                && d.MipLevels == 1
                && d.SampleDesc.Count == 1
                && color_view_format(d.Format) == view
        };
        if view == DXGI_FORMAT_UNKNOWN
            || !plain(&sd)
            || !plain(&dd)
            || eye.src.as_raw() == eye.dst.as_raw()
            || u64::from(eye.x) + dd.Width > sd.Width
            || height > sd.Height
            || !dd.Flags.contains(D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)
        {
            return false;
        }
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let fits = state
            .as_ref()
            .is_some_and(|s| s.device.as_raw() == device.as_raw() && s.color_format == format && (s.width, s.height) == (width, height));
        if !fits {
            *state = None;
            *state = build(device, format, width, height);
        }
        let Some(s) = state.as_mut() else { return false };
        // SAFETY: checked above: the region lies in `src`, `dst` is of the pass's size and format.
        unsafe { s.record(list, eye, look, lut) }
    }
    /// The page switched off: its textures given back (lists in flight keep theirs).
    pub fn release(&self) {
        *self.state.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

#[cfg(all(test, feature = "bench"))]
mod tests {
    use super::*;
    use crate::bench::{Bench, Texture};

    const W: u32 = 96;
    const H: u32 = 64;
    const RGBA: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

    /// Both eyes of a side-by-side picture through the pass on one list, as the capture records them.
    fn both(bench: &mut Bench, pass: &Pass, picture: &[u8], look: &Look, lut: Option<&Arc<Lut>>) -> [Vec<u8>; 2] {
        let source = bench.texture(RGBA, 2 * W, H, false);
        bench.upload(&source, picture);
        let eyes: [Texture; 2] = [bench.target(RGBA, W, H), bench.target(RGBA, W, H)];
        let device = bench.device.clone();
        bench.run(|list| {
            // SAFETY: the bench's list and texture.
            unsafe { list.ResourceBarrier(&[transition(&source.resource, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE)]) };
            for (n, dst) in eyes.iter().enumerate() {
                let eye = Eye {
                    src: &source.resource,
                    x: n as u32 * W,
                    dst: &dst.resource,
                    dst_state: D3D12_RESOURCE_STATE_RENDER_TARGET,
                    first: n == 0,
                };
                assert!(pass.record(&device, list, &eye, look, lut));
            }
        });
        [bench.read(&eyes[0]), bench.read(&eyes[1])]
    }
    fn picture(f: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        for y in 0..H {
            for x in 0..2 * W {
                let [r, g, b] = f(x, y);
                out.extend([r, g, b, 255]);
            }
        }
        out
    }
    fn half(p: &[u8], eye: u32) -> Vec<u8> {
        p.chunks_exact(8 * W as usize).flat_map(|row| row[(4 * W * eye) as usize..(4 * W * (eye + 1)) as usize].to_vec()).collect()
    }
    fn noise(x: u32, y: u32) -> [u8; 3] {
        let v = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)).wrapping_mul(2_654_435_761);
        [(v >> 8) as u8, (v >> 16) as u8, (v >> 24) as u8]
    }
    fn furthest(a: &[u8], b: &[u8]) -> u8 {
        a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap()
    }
    fn cube(size: usize, f: impl Fn([f32; 3]) -> [f32; 3]) -> Arc<Lut> {
        let at = |n: usize| n as f32 / (size - 1) as f32;
        let texels = (0..size * size * size)
            .map(|n| {
                let c = f([at(n % size), at(n / size % size), at(n / size / size)]);
                [(c[0] * 65535.0) as u16, (c[1] * 65535.0) as u16, (c[2] * 65535.0) as u16, 65535]
            })
            .collect();
        Arc::new(Lut { size, texels })
    }

    #[test]
    fn nothing_asked_gives_each_eye_its_own_picture_back() {
        let (mut bench, pass, p) = (Bench::warp(), Pass::new(), picture(noise));
        let out = both(&mut bench, &pass, &p, &Look::NONE, None);
        assert_eq!(out[0], half(&p, 0));
        assert_eq!(out[1], half(&p, 1));
    }
    #[test]
    fn a_lut_is_looked_up_by_red_green_and_blue_and_can_be_changed() {
        let (mut bench, pass, p) = (Bench::warp(), Pass::new(), picture(noise));
        let look = Look { lut: 1.0, ..Look::NONE };
        let same = both(&mut bench, &pass, &p, &look, Some(&cube(33, |c| c)));
        assert!(furthest(&same[0], &half(&p, 0)) <= 1 && furthest(&same[1], &half(&p, 1)) <= 1, "the identity");
        let turned = both(&mut bench, &pass, &p, &look, Some(&cube(16, |[r, g, b]| [g, b, r])));
        let wanted = picture(|x, y| {
            let [r, g, b] = noise(x, y);
            [g, b, r]
        });
        assert!(furthest(&turned[1], &half(&wanted, 1)) <= 1, "another file's cube");
        let off = both(&mut bench, &pass, &p, &Look::NONE, None);
        assert_eq!(off[1], half(&p, 1));
    }
    #[test]
    fn bloom_stays_in_the_eye_it_shines_in() {
        let (mut bench, pass) = (Bench::warp(), Pass::new());
        // a lamp at the left eye's right edge, against the seam
        let lamp = |x: u32, y: u32| (W - 8..W).contains(&x) && (24..40).contains(&y);
        let p = picture(|x, y| if lamp(x, y) { [255, 40, 40] } else { [0, 0, 0] });
        let out = both(&mut bench, &pass, &p, &Look { bloom: 1.0, ..Look::NONE }, None);
        assert_eq!(furthest(&out[1], &half(&p, 1)), 0, "the other eye is dark as it was");
        let beside = &out[0][(4 * (32 * W + W - 14)) as usize..][..3];
        assert!(beside[0] > 10 && beside[0] > 2 * beside[1], "a red glow beside the lamp: {beside:?}");
    }
    #[test]
    fn a_flat_grey_is_left_alone_and_a_cast_is_taken_out_alike() {
        let (mut bench, pass) = (Bench::warp(), Pass::new());
        let p = picture(|_, _| [120, 120, 120]);
        let look = Look { local_contrast: 1.0, adaptive_contrast: 1.0, neutral: 1.0, deband: true, ..Look::NONE };
        let out = both(&mut bench, &pass, &p, &look, None);
        assert!(furthest(&out[0], &half(&p, 0)) <= 1 && furthest(&out[1], &half(&p, 1)) <= 1);
        let warm = picture(|_, _| [150, 120, 90]);
        pass.release();
        let out = both(&mut bench, &pass, &warm, &Look { neutral: 1.0, ..Look::NONE }, None);
        let c = &out[1][..3];
        assert!(c[0].abs_diff(c[2]) < 30, "{c:?}");
        assert_eq!(out[0], out[1]);
    }
    #[test]
    fn colour_and_tone_do_what_they_say() {
        let (mut bench, pass, p) = (Bench::warp(), Pass::new(), picture(noise));
        let mean = |v: &[u8]| v.chunks_exact(4).map(|c| f64::from(c[0]) + f64::from(c[1]) + f64::from(c[2])).sum::<f64>();
        let spread = |v: &[u8]| v.chunks_exact(4).map(|c| f64::from(c[..3].iter().max().unwrap() - c[..3].iter().min().unwrap())).sum::<f64>();
        let mut run = |look: Look| both(&mut bench, &pass, &p, &look, None)[0].clone();
        let plain = half(&p, 0);
        assert!(run(Look { saturation: 0.0, ..Look::NONE }).chunks_exact(4).all(|c| c[0].abs_diff(c[1]) <= 1 && c[1].abs_diff(c[2]) <= 1));
        assert!(spread(&run(Look { vibrance: 1.0, ..Look::NONE })) > spread(&plain));
        assert!(mean(&run(Look { exposure: 0.5, ..Look::NONE })) > mean(&plain));
        assert!(mean(&run(Look { gamma: 1.3, ..Look::NONE })) > mean(&plain));
        assert!(mean(&run(Look { black: -0.05, ..Look::NONE })) < mean(&plain));
        let strong = run(Look { contrast: 0.5, ..Look::NONE });
        let away = |s: u8, p: u8| if p < 127 { s <= p } else { p == 127 || s >= p };
        assert!(strong.iter().zip(&plain).all(|(s, p)| away(*s, *p)), "away from the middle, the ends kept");
        assert!(furthest(&run(Look { dither: true, ..Look::NONE }), &plain) <= 1);
    }
    /// The sharpening is sharpen_pass.rs's own, value for value.
    #[test]
    fn cas_here_is_the_sharpening_of_the_general_page() {
        let (mut bench, pass, p) = (Bench::warp(), Pass::new(), picture(noise));
        let here = both(&mut bench, &pass, &p, &Look { cas_amount: 0.8, cas_sharpness: 0.3, ..Look::NONE }, None);
        let source = bench.texture(RGBA, 2 * W, H, false);
        bench.upload(&source, &p);
        let target = bench.target(RGBA, W, H);
        let (device, cas) = (bench.device.clone(), crate::sharpen_pass::Pass::default());
        bench.run(|list| {
            // SAFETY: the bench's list and texture.
            unsafe { list.ResourceBarrier(&[transition(&source.resource, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE)]) };
            assert!(cas.ensure(&device, RGBA, W, H));
            assert!(cas.record_from(list, &source.resource, W, &target.resource, D3D12_RESOURCE_STATE_RENDER_TARGET, 0.3, 0.8, 0));
        });
        assert!(furthest(&here[1], &bench.read(&target)) <= 1);
    }
}
