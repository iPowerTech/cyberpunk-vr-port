//! FSR3's dilate and warp and Neural Rendering's codec made from Rust against main's HLSL compiled by FXC (as main's
//! D3DCompile did: cs_5_0, flags 0), on WARP: the same inputs, every output compared.
use cvr_gpu::bench::{self, Bench};
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

fn serialize(device: &ID3D12Device, desc: &D3D12_ROOT_SIGNATURE_DESC) -> ID3D12RootSignature {
    let mut blob = None;
    // SAFETY: the description and its parameters alive for the call.
    unsafe {
        D3D12SerializeRootSignature(desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None).unwrap();
        let blob: ID3DBlob = blob.unwrap();
        device.CreateRootSignature(0, core::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())).unwrap()
    }
}
/// A root signature of `consts` 32-bit constants at b0 and one table (`srvs` SRVs, then `uavs` UAVs), with or without
/// the linear clamp sampler at s0.
fn root_n(device: &ID3D12Device, consts: u32, srvs: u32, uavs: u32, sampler: bool) -> ID3D12RootSignature {
    let ranges = [
        D3D12_DESCRIPTOR_RANGE { RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV, NumDescriptors: srvs, ..Default::default() },
        D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            NumDescriptors: uavs,
            OffsetInDescriptorsFromTableStart: srvs,
            ..Default::default()
        },
    ];
    let params = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: consts } },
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
        ..Default::default()
    };
    let desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: 2,
        pParameters: params.as_ptr(),
        NumStaticSamplers: u32::from(sampler),
        pStaticSamplers: if sampler { &linear } else { core::ptr::null() },
        Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
    };
    serialize(device, &desc)
}
fn root(device: &ID3D12Device, srvs: u32, uavs: u32, sampler: bool) -> ID3D12RootSignature {
    root_n(device, 6, srvs, uavs, sampler)
}

/// Floats in [lo, hi) from a byte pattern, as little-endian bytes.
fn floats(seed: u32, count: usize, lo: f32, hi: f32) -> Vec<f32> {
    let raw = bench::pattern(seed, count * 2);
    (0..count).map(|i| lo + u16::from_le_bytes([raw[2 * i], raw[2 * i + 1]]) as f32 / 65536.0 * (hi - lo)).collect()
}
fn bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}
/// An f32 as an IEEE half (round to nearest even; the values here are finite and in the half's normal range or 0).
fn half(v: f32) -> u16 {
    let b = v.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let exp = ((b >> 23) & 0xff) as i32 - 127 + 15;
    let mant = b & 0x7f_ffff;
    if v == 0.0 || exp <= 0 {
        return sign;
    }
    let mut h = ((exp as u32) << 10) | (mant >> 13);
    let rest = mant & 0x1fff;
    if rest > 0x1000 || (rest == 0x1000 && h & 1 != 0) {
        h += 1;
    }
    sign | h as u16
}
fn halves(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|&v| half(v).to_le_bytes()).collect()
}

/// The bytes of `a` and `b` that differ, and where the first is.
fn differ(a: &[u8], b: &[u8]) -> (usize, Option<usize>) {
    (a.iter().zip(b).filter(|(x, y)| x != y).count(), a.iter().zip(b).position(|(x, y)| x != y))
}

#[test]
fn fsr3_dilate_main_and_rust_alike() {
    let mut b = Bench::warp();
    let root = root(&b.device, 2, 5, true);
    let fxc = [c"Clear", c"ReconstructAndDilate", c"Resolve"].map(|e| bench::fxc(super::DILATE, e, c"cs_5_0", 0));
    let rust = [cvr_gpu::dxil::FSR3_DILATE_CLEAR_CS, cvr_gpu::dxil::FSR3_DILATE_CS, cvr_gpu::dxil::FSR3_DILATE_RESOLVE_CS];
    // (size, motion scale, inverted)
    let cases = [((37u32, 23u32), [1.0f32, 1.0], 1u32), ((37, 23), [1.0, 1.0], 0), ((64, 40), [0.5, -0.5], 1), ((19, 31), [2.0, 1.0], 0)];
    for (n, &((w, h), scale, inverted)) in cases.iter().enumerate() {
        let seed = 3 + n as u32 * 13;
        let depth = b.texture(DXGI_FORMAT_R32_FLOAT, w, h, false);
        b.upload(&depth, &bytes(&floats(seed, (w * h) as usize, 0.0, 1.0)));
        let motion = b.texture(DXGI_FORMAT_R32G32_FLOAT, w, h, false);
        // UV offsets of up to a few pixels, some below the 0.1-pixel cut
        b.upload(&motion, &bytes(&floats(seed + 1, (w * h * 2) as usize, -4.0 / w as f32, 4.0 / w as f32)));
        let dilated_depth = b.texture(DXGI_FORMAT_R32_FLOAT, w, h, true);
        let dilated_motion = b.texture(DXGI_FORMAT_R16G16_FLOAT, w, h, true);
        let scratch = b.texture(DXGI_FORMAT_R32_UINT, w, h, true);
        let previous = b.texture(DXGI_FORMAT_R32_FLOAT, w, h, true);
        b.srv(0, Some(&depth), DXGI_FORMAT_UNKNOWN);
        b.srv(1, Some(&motion), DXGI_FORMAT_UNKNOWN);
        b.uav(2, Some(&dilated_depth), DXGI_FORMAT_UNKNOWN);
        b.uav(3, Some(&dilated_motion), DXGI_FORMAT_UNKNOWN);
        b.uav(4, Some(&scratch), DXGI_FORMAT_UNKNOWN);
        b.uav(5, Some(&previous), DXGI_FORMAT_UNKNOWN);
        b.uav(6, Some(&scratch), DXGI_FORMAT_UNKNOWN);
        let clear = if inverted != 0 { 0.0f32 } else { 1.0 };
        let k = [w, h, scale[0].to_bits(), scale[1].to_bits(), inverted, clear.to_bits()];
        let outputs = [&dilated_depth, &dilated_motion, &scratch, &previous];
        let mut results: Vec<Vec<Vec<u8>>> = Vec::new();
        for variant in 0..2 {
            for t in outputs {
                b.upload(t, &vec![0u8; (t.width * t.height * t.texel) as usize]);
            }
            for pass in 0..3 {
                let code = if variant == 0 { bench::bytecode(&fxc[pass]) } else { bench::dxil(rust[pass]) };
                let pso = b.pipeline(&root, code);
                b.dispatch(&root, &pso, &[(1, 0)], Some((0, &k)), [w.div_ceil(8), h.div_ceil(8), 1]);
            }
            results.push(outputs.iter().map(|t| b.read(t)).collect());
        }
        for (i, (main, ours)) in results[0].iter().zip(&results[1]).enumerate() {
            let (count, first) = differ(main, ours);
            assert_eq!(count, 0, "case {n} (inverted {inverted}): output {i}: {count} of {} bytes differ (first at {first:?})", main.len());
            assert!(ours.iter().any(|&x| x != 0), "case {n}: output {i} left empty");
        }
        // the scatter touched texels other than the far value
        let far = clear.to_bits().to_le_bytes();
        assert!(results[1][2].chunks(4).any(|c| c != far), "case {n}: nothing scattered");
    }
}

/// Motion smaller than the depth (the engine's TAA velocity with DLSS off): every output as with the same motion widened
/// to the render size first, each pixel the texel it falls in.
#[test]
fn fsr3_dilate_reads_smaller_motion() {
    let mut b = Bench::warp();
    let root = root(&b.device, 2, 5, true);
    let fxc = [c"Clear", c"ReconstructAndDilate", c"Resolve"].map(|e| bench::fxc(super::DILATE, e, c"cs_5_0", 0));
    // (render, motion): half, half of an odd size rounded down and up
    let cases = [((64u32, 40u32), (32u32, 20u32)), ((37, 23), (18, 11)), ((37, 23), (19, 12))];
    for (n, &((w, h), (mw, mh))) in cases.iter().enumerate() {
        let seed = 151 + n as u32 * 11;
        let depth = b.texture(DXGI_FORMAT_R32_FLOAT, w, h, false);
        b.upload(&depth, &bytes(&floats(seed, (w * h) as usize, 0.0, 1.0)));
        let small = floats(seed + 1, (mw * mh * 2) as usize, -4.0 / w as f32, 4.0 / w as f32);
        let mut wide = Vec::with_capacity((w * h * 2) as usize);
        for y in 0..h {
            for x in 0..w {
                let sx = ((x as f64 + 0.5) * mw as f64 / w as f64) as usize;
                let sy = ((y as f64 + 0.5) * mh as f64 / h as f64) as usize;
                let at = (sy * mw as usize + sx) * 2;
                wide.extend_from_slice(&small[at..at + 2]);
            }
        }
        let motions = [b.texture(DXGI_FORMAT_R32G32_FLOAT, mw, mh, false), b.texture(DXGI_FORMAT_R32G32_FLOAT, w, h, false)];
        b.upload(&motions[0], &bytes(&small));
        b.upload(&motions[1], &bytes(&wide));
        let outputs = [DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_R32_UINT, DXGI_FORMAT_R32_FLOAT].map(|f| b.texture(f, w, h, true));
        let k = [w, h, 1.0f32.to_bits(), 1.0f32.to_bits(), 1, 0];
        let mut results: Vec<Vec<Vec<u8>>> = Vec::new();
        for motion in &motions {
            b.srv(0, Some(&depth), DXGI_FORMAT_UNKNOWN);
            b.srv(1, Some(motion), DXGI_FORMAT_UNKNOWN);
            for (i, t) in outputs.iter().enumerate() {
                b.uav(2 + i as u32, Some(t), DXGI_FORMAT_UNKNOWN);
                b.upload(t, &vec![0u8; (t.width * t.height * t.texel) as usize]);
            }
            b.uav(6, Some(&outputs[2]), DXGI_FORMAT_UNKNOWN);
            for pass in &fxc {
                let pso = b.pipeline(&root, bench::bytecode(pass));
                b.dispatch(&root, &pso, &[(1, 0)], Some((0, &k)), [w.div_ceil(8), h.div_ceil(8), 1]);
            }
            results.push(outputs.iter().map(|t| b.read(t)).collect());
        }
        for (i, (from_small, from_wide)) in results[0].iter().zip(&results[1]).enumerate() {
            let (count, first) = differ(from_small, from_wide);
            assert_eq!(count, 0, "case {n}: output {i}: {count} of {} bytes differ (first at {first:?})", from_small.len());
            assert!(from_small.iter().any(|&x| x != 0), "case {n}: output {i} left empty");
        }
    }
}

#[test]
fn fsr3_warp_main_and_rust_alike() {
    let mut b = Bench::warp();
    let root = root(&b.device, 2, 5, true);
    let fxc = bench::fxc(super::WARP, c"Warp", c"cs_5_0", 0);
    // (display, render, factor)
    let cases = [((50u32, 34u32), (25u32, 17u32), 0.5f32), ((64, 48), (64, 48), 0.5), ((33, 21), (40, 30), 1.0)];
    for (n, &((dw, dh), (rw, rh), factor)) in cases.iter().enumerate() {
        let seed = 41 + n as u32 * 7;
        let color = b.texture(DXGI_FORMAT_R8G8B8A8_UNORM, dw, dh, false);
        b.upload(&color, &bench::pattern(seed, (dw * dh * 4) as usize));
        let motion = b.texture(DXGI_FORMAT_R32G32_FLOAT, rw, rh, false);
        b.upload(&motion, &bytes(&floats(seed + 1, (rw * rh * 2) as usize, -0.08, 0.08)));
        let output = b.texture(DXGI_FORMAT_R8G8B8A8_UNORM, dw, dh, true);
        b.srv(0, Some(&color), DXGI_FORMAT_UNKNOWN);
        b.srv(1, Some(&motion), DXGI_FORMAT_UNKNOWN);
        b.uav(2, Some(&output), DXGI_FORMAT_UNKNOWN);
        for slot in 3..7 {
            b.uav(slot, None, DXGI_FORMAT_R32_FLOAT);
        }
        let k = [dw, dh, rw, rh, factor.to_bits(), 0];
        let mut results = Vec::new();
        for code in [bench::bytecode(&fxc), bench::dxil(cvr_gpu::dxil::FSR3_WARP_CS)] {
            b.upload(&output, &vec![0u8; (dw * dh * 4) as usize]);
            let pso = b.pipeline(&root, code);
            b.dispatch(&root, &pso, &[(1, 0)], Some((0, &k)), [dw.div_ceil(8), dh.div_ceil(8), 1]);
            results.push(b.read(&output));
        }
        let (count, first) = differ(&results[0], &results[1]);
        assert_eq!(count, 0, "case {n}: {count} of {} bytes differ (first at {first:?})", results[0].len());
        assert!(results[1].iter().any(|&x| x != 0), "case {n}: left empty");
    }
}

/// Foveated DLSS 5 NR codec (Encode + Decode): verifies exact parity between FXC HLSL and Rust-GPU DXIL across
/// Ratio Resolve 100%, Ratio Resolve 75%/50% downscaled, Legacy Reinhard, and 4-edge smoothstep feathering!
#[test]
fn nr_codec_main_and_rust_alike() {
    let mut b = Bench::warp();
    let root = root_n(&b.device, 16, 2, 1, true);
    let encode = bench::fxc(super::CODEC, c"Encode", c"cs_5_0", 0);
    let decode = bench::fxc(super::CODEC, c"Decode", c"cs_5_0", 0);
    // (crop_wh, work_wh, offset, paper_white, strength, feather, edges, flags, max_ratio)
    let cases = [
        ((24u32, 16u32), (24u32, 16u32), (0u32, 0u32), 1.0f32, 1.0f32, [0.0f32, 0.0], 0u32, 2u32, 3.0f32),         // Ratio 100% same_size
        ((24, 16), (18, 12), (5, 3), 1.5, 0.85, [4.0, 3.0], 15, 0, 3.0),                                            // Ratio 75% downscaled + feather
        ((20, 12), (10, 6), (2, 4), 2.5, 1.0, [3.0, 2.0], 15, 4, 3.0),                                              // Ratio 50% + feather + border
        ((20, 12), (20, 12), (5, 3), 2.5, 0.6, [4.0, 3.0], 5, 3, 4.0),                                              // Legacy Reinhard 100% + partial feather
    ];
    for (n, &((cw, ch), (ww, wh), (ox, oy), paper_white, strength, feather, edges, flags, max_ratio)) in cases.iter().enumerate() {
        let seed = 91 + n as u32 * 5;
        let (gw, gh) = (cw + ox + 3, ch + oy + 2);
        let mut game = floats(seed, (gw * gh * 4) as usize, -0.5, 12.0);
        for (i, v) in game.iter_mut().enumerate() {
            if i % 37 == 0 {
                *v = 0.0;
            }
        }
        let game_bytes = halves(&game);
        let source = b.texture(DXGI_FORMAT_R16G16B16A16_FLOAT, gw, gh, false);
        b.upload(&source, &game_bytes);
        let proxy = b.texture(DXGI_FORMAT_R16G16B16A16_FLOAT, ww, wh, true);
        let k: [u32; 16] = [
            cw, ch, ww, wh, ox, oy,
            paper_white.to_bits(), strength.to_bits(),
            feather[0].to_bits(), feather[1].to_bits(),
            edges, flags, max_ratio.to_bits(), 0, 0, 0,
        ];

        // ENCODE: eye crop -> SDR proxy at work_wh
        b.srv(0, Some(&source), DXGI_FORMAT_UNKNOWN);
        b.srv(1, Some(&source), DXGI_FORMAT_UNKNOWN);
        b.uav(2, Some(&proxy), DXGI_FORMAT_UNKNOWN);
        let mut encoded = Vec::new();
        for code in [bench::bytecode(&encode), bench::dxil(cvr_gpu::dxil::NR_ENCODE_CS)] {
            b.upload(&proxy, &vec![0u8; (ww * wh * 8) as usize]);
            let pso = b.pipeline(&root, code);
            b.dispatch(&root, &pso, &[(1, 0)], Some((0, &k)), [ww.div_ceil(8), wh.div_ceil(8), 1]);
            encoded.push(b.read(&proxy));
        }
        let (count, first) = differ(&encoded[0], &encoded[1]);
        assert_eq!(count, 0, "case {n} Encode: {count} of {} bytes differ (first at {first:?})", encoded[0].len());

        // DECODE: model result + encoded proxy -> back onto game HDR output
        let mut result = floats(seed + 2, (ww * wh * 4) as usize, 0.0, 1.0);
        for (i, v) in result.iter_mut().enumerate() {
            if i % 29 == 0 {
                *v = 0.9999;
            } else if i % 31 < 4 {
                *v = 0.0;
            }
        }
        let model = b.texture(DXGI_FORMAT_R16G16B16A16_FLOAT, ww, wh, false);
        b.upload(&model, &halves(&result));
        let proxy_ro = b.texture(DXGI_FORMAT_R16G16B16A16_FLOAT, ww, wh, false);
        b.upload(&proxy_ro, &encoded[1]);
        let target = b.texture(DXGI_FORMAT_R16G16B16A16_FLOAT, gw, gh, true);
        b.srv(0, Some(&model), DXGI_FORMAT_UNKNOWN);
        b.srv(1, Some(&proxy_ro), DXGI_FORMAT_UNKNOWN);
        b.uav(2, Some(&target), DXGI_FORMAT_UNKNOWN);
        let mut decoded = Vec::new();
        for code in [bench::bytecode(&decode), bench::dxil(cvr_gpu::dxil::NR_DECODE_CS)] {
            b.upload(&target, &game_bytes);
            let pso = b.pipeline(&root, code);
            b.dispatch(&root, &pso, &[(1, 0)], Some((0, &k)), [cw.div_ceil(8), ch.div_ceil(8), 1]);
            decoded.push(b.read(&target));
        }
        let (count, first) = differ(&decoded[0], &decoded[1]);
        assert_eq!(count, 0, "case {n} Decode: {count} of {} bytes differ (first at {first:?})", decoded[0].len());
        assert_ne!(decoded[1], game_bytes, "case {n}: decode wrote nothing");
    }
}

/// Foveated NR motion shift: verifies exact parity between FXC HLSL and Rust-GPU DXIL on RG16F & RG32F vectors.
#[test]
fn nr_motion_shift_main_and_rust_alike() {
    let mut b = Bench::warp();
    let root = root_n(&b.device, 16, 2, 1, true);
    let shift = bench::fxc(super::NR_MOTION_SHIFT, c"Shift", c"cs_5_0", 0);
    let (w, h, ox, oy) = (13u32, 9u32, 4u32, 2u32);
    let (gw, gh, cw, ch) = (w + ox + 3, h + oy + 1, w + 2, h + 2);
    let game = floats(11, (gw * gh * 2) as usize, -3.0, 3.0);
    let add = [1.25f32, -0.5f32];
    let src = b.texture(DXGI_FORMAT_R16G16_FLOAT, gw, gh, false);
    b.upload(&src, &halves(&game));
    let dst = b.texture(DXGI_FORMAT_R16G16_FLOAT, cw, ch, true);
    b.srv(0, Some(&src), DXGI_FORMAT_UNKNOWN);
    b.srv(1, Some(&src), DXGI_FORMAT_UNKNOWN);
    b.uav(2, Some(&dst), DXGI_FORMAT_UNKNOWN);
    let k: [u32; 16] = [w, h, w, h, ox, oy, add[0].to_bits(), add[1].to_bits(), 0, 0, 0, 0, 0, 0, 0, 0];
    let mut runs = Vec::new();
    for code in [bench::bytecode(&shift), bench::dxil(cvr_gpu::dxil::NR_MOTION_SHIFT_CS)] {
        b.upload(&dst, &vec![0u8; (cw * ch * 4) as usize]);
        let pso = b.pipeline(&root, code);
        b.dispatch(&root, &pso, &[(1, 0)], Some((0, &k)), [w.div_ceil(8), h.div_ceil(8), 1]);
        runs.push(b.read(&dst));
    }
    let (count, first) = differ(&runs[0], &runs[1]);
    assert_eq!(count, 0, "Shift: {count} of {} bytes differ (first at {first:?})", runs[0].len());
    assert!(runs[1].iter().any(|&x| x != 0), "Shift wrote nothing");
}

/// The decode's edge blend (DFR, foveated NR; HLSL only): the area's middle as without it, its corners near the game's own
/// pixels, the target outside the area untouched.
#[test]
fn nr_decode_fades_in_from_the_edges() {
    fn unhalf(h: u16) -> f32 {
        let (sign, exp, man) = (if h & 0x8000 != 0 { -1.0 } else { 1.0 }, i32::from((h >> 10) & 0x1f), f32::from(h & 0x3ff));
        sign * if exp == 0 { man * 2f32.powi(-24) } else { (1.0 + man / 1024.0) * 2f32.powi(exp - 15) }
    }
    let red = |bytes: &[u8], gw: u32, x: u32, y: u32| unhalf(u16::from_le_bytes([bytes[((y * gw + x) * 8) as usize], bytes[((y * gw + x) * 8 + 1) as usize]]));
    let mut b = Bench::warp();
    let root = root_n(&b.device, 16, 2, 1, true);
    let decode = bench::fxc(super::CODEC, c"Decode", c"cs_5_0", 0);
    let (w, h, ox, oy, feather) = (24u32, 16u32, 5u32, 3u32, 4.0f32);
    let (gw, gh) = (w + ox + 3, h + oy + 2);
    let game = floats(7, (gw * gh * 4) as usize, 0.1, 4.0);
    let game_bytes = halves(&game);
    let model = b.texture(DXGI_FORMAT_R16G16B16A16_FLOAT, w, h, false);
    b.upload(&model, &halves(&floats(9, (w * h * 4) as usize, 0.05, 0.95)));
    let target = b.texture(DXGI_FORMAT_R16G16B16A16_FLOAT, gw, gh, true);
    b.srv(0, Some(&model), DXGI_FORMAT_UNKNOWN);
    b.srv(1, Some(&model), DXGI_FORMAT_UNKNOWN); // the proxy, which the fork's decode does not read
    b.uav(2, Some(&target), DXGI_FORMAT_UNKNOWN);
    let pso = b.pipeline(&root, bench::bytecode(&decode));
    let one = 1.0f32.to_bits();
    let mut runs = Vec::new();
    for edges in [0u32, 15] {
        b.upload(&target, &game_bytes);
        let k = [w, h, w, h, ox, oy, one, one, feather.to_bits(), feather.to_bits(), edges, 3, 4.0f32.to_bits(), 0, 0, 0];
        b.dispatch(&root, &pso, &[(1, 0)], Some((0, &k)), [w.div_ceil(8), h.div_ceil(8), 1]);
        runs.push(b.read(&target));
    }
    let (hard, soft) = (&runs[0], &runs[1]);
    for y in 0..gh {
        for x in 0..gw {
            let i = ((y * gw + x) * 8) as usize;
            let inside = (ox..ox + w).contains(&x) && (oy..oy + h).contains(&y);
            let middle = (ox + feather as u32..ox + w - feather as u32).contains(&x) && (oy + feather as u32..oy + h - feather as u32).contains(&y);
            if !inside {
                assert_eq!(soft[i..i + 8], game_bytes[i..i + 8], "outside the area at {x},{y}");
            } else if middle {
                assert_eq!(soft[i..i + 8], hard[i..i + 8], "the middle at {x},{y}");
            }
        }
    }
    // a corner: almost the game's own pixel, where the hard edge has the model's
    let (game_c, hard_c, soft_c) = (red(&game_bytes, gw, ox, oy), red(hard, gw, ox, oy), red(soft, gw, ox, oy));
    assert!((soft_c - game_c).abs() < 0.05 * (hard_c - game_c).abs().max(1e-3), "corner: game {game_c} hard {hard_c} soft {soft_c}");
    // halfway along the left edge's ramp: between the two
    let (x, y) = (ox + 2, oy + h / 2);
    let (game_m, hard_m, soft_m) = (red(&game_bytes, gw, x, y), red(hard, gw, x, y), red(soft, gw, x, y));
    assert!((soft_m - game_m).abs() > 0.2 * (hard_m - game_m).abs() && (soft_m - game_m).abs() < 0.8 * (hard_m - game_m).abs(), "ramp: game {game_m} hard {hard_m} soft {soft_m}");
}

/// DFR's motion shift (HLSL only): the region's vectors read at OffX/Y of the game's, stored at the copy's corner with
/// AddX/Y added, in both vector formats the port copies (RG16F, RG32F); the copy's spare border untouched.
#[test]
fn nr_motion_shift_adds_the_move() {
    fn unhalf(h: u16) -> f32 {
        let (sign, exp, man) = (if h & 0x8000 != 0 { -1.0 } else { 1.0 }, i32::from((h >> 10) & 0x1f), f32::from(h & 0x3ff));
        sign * if exp == 0 { man * 2f32.powi(-24) } else { (1.0 + man / 1024.0) * 2f32.powi(exp - 15) }
    }
    let mut b = Bench::warp();
    let root = root_n(&b.device, 16, 2, 1, true);
    let shift = bench::fxc(super::NR_MOTION_SHIFT, c"Shift", c"cs_5_0", 0);
    let pso = b.pipeline(&root, bench::bytecode(&shift));
    let (w, h, ox, oy) = (13u32, 9u32, 4u32, 2u32);
    let (gw, gh, cw, ch) = (w + ox + 3, h + oy + 1, w + 2, h + 2);
    let game = floats(11, (gw * gh * 2) as usize, -3.0, 3.0);
    let add = [1.25f32, -0.5f32];
    for half_floats in [true, false] {
        let (format, size) = if half_floats { (DXGI_FORMAT_R16G16_FLOAT, 2usize) } else { (DXGI_FORMAT_R32G32_FLOAT, 4usize) };
        let encode = |v: &[f32]| -> Vec<u8> { if half_floats { halves(v) } else { v.iter().flat_map(|f| f.to_le_bytes()).collect() } };
        let decode = |b: &[u8], i: usize| -> f32 {
            if half_floats {
                unhalf(u16::from_le_bytes([b[i], b[i + 1]]))
            } else {
                f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
            }
        };
        let game_bytes = encode(&game);
        let src = b.texture(format, gw, gh, false);
        b.upload(&src, &game_bytes);
        // the copy is always RG32F (neural_render.rs shift_motion), whatever the game's vectors are
        let copy = b.texture(DXGI_FORMAT_R32G32_FLOAT, cw, ch, true);
        let marker = vec![7.0f32; (cw * ch * 2) as usize];
        b.upload(&copy, &marker.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
        b.srv(0, Some(&src), DXGI_FORMAT_UNKNOWN);
        b.uav(2, Some(&copy), DXGI_FORMAT_UNKNOWN);
        let k = [w, h, w, h, ox, oy, add[0].to_bits(), add[1].to_bits(), 0, 0, 0, 0, 0, 0, 0, 0];
        b.dispatch(&root, &pso, &[(1, 0)], Some((0, &k)), [w.div_ceil(8), h.div_ceil(8), 1]);
        let out = b.read(&copy);
        for y in 0..ch {
            for x in 0..cw {
                for c in 0..2usize {
                    let i = ((y * cw + x) as usize * 2 + c) * 4;
                    let got = f32::from_le_bytes([out[i], out[i + 1], out[i + 2], out[i + 3]]);
                    if x < w && y < h {
                        let v = decode(&game_bytes, (((y + oy) * gw + x + ox) as usize * 2 + c) * size) + add[c];
                        assert!((got - v).abs() <= 2e-3 * v.abs().max(1.0), "{format:?} at {x},{y}.{c}: {got} for {v}");
                    } else {
                        assert_eq!(got, 7.0, "{format:?}: the border at {x},{y} was written");
                    }
                }
            }
        }
    }
}

#[test]
fn halves_round_to_nearest_even() {
    assert_eq!(half(1.0), 0x3c00);
    assert_eq!(half(-2.0), 0xc000);
    assert_eq!(half(0.5), 0x3800);
    assert_eq!(half(65504.0), 0x7bff);
    assert_eq!(half(0.0), 0);
    // 1 + 2^-11 is halfway between 1 and the next half: to even (1)
    assert_eq!(half(1.0 + 1.0 / 2048.0), 0x3c00);
}
