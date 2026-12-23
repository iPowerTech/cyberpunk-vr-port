//! A COLOUR LUT FROM A FILE, for the ULTIMATE page's pass (ultimate_pass.rs): the two kinds graders write. A .cube (Adobe
//! / Resolve text, LUT_3D_SIZE), and a picture (.png, read by Windows' own decoder) holding the cube's blue slices -- side
//! by side (N*N x N, as ReShade's LUTs), or in rows of a square picture (N = 64 in 512x512). In each slice red grows to
//! the right and green downwards.
use std::path::Path;

use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, GUID_WICPixelFormat64bppRGBA, IWICBitmapSource, IWICImagingFactory, WICBitmapInterpolationModeLinear,
    WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};

pub const MIN_SIZE: usize = 2;
pub const MAX_SIZE: usize = 128;

/// `size` cubed RGBA texels of 16 bits a channel, red fastest, then green, then blue.
pub struct Lut {
    pub size: usize,
    pub texels: Vec<[u16; 4]>,
}

/// The file read whole; the reason when it is not a LUT.
pub fn load(path: &Path) -> Result<Lut, String> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("cube")) {
        let text = std::fs::read(path).map_err(|e| e.to_string())?;
        return parse_cube(&String::from_utf8_lossy(&text));
    }
    let (width, height, texels) = decode(path)?;
    from_picture(width, height, &texels)
}

fn unorm16(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16
}

pub fn parse_cube(text: &str) -> Result<Lut, String> {
    let (mut size, mut texels) = (0usize, Vec::new());
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some(n) = line.strip_prefix("LUT_3D_SIZE") {
            size = n.trim().parse().map_err(|_| "LUT_3D_SIZE is not a number".to_string())?;
            if !(MIN_SIZE..=MAX_SIZE).contains(&size) {
                return Err(format!("a cube of {size}: {MIN_SIZE} to {MAX_SIZE} are read"));
            }
            continue;
        }
        if line.starts_with("LUT_1D_SIZE") {
            return Err("a 1D LUT: only 3D ones are read".into());
        }
        let domain = line.strip_prefix("DOMAIN_MIN").map(|r| (r, 0.0)).or_else(|| line.strip_prefix("DOMAIN_MAX").map(|r| (r, 1.0)));
        if let Some((range, plain)) = domain {
            if range.split_whitespace().any(|v| v.parse::<f32>().ok() != Some(plain)) {
                return Err("a DOMAIN other than 0 to 1".into());
            }
            continue;
        }
        // TITLE and other words
        if line.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let rgb: Vec<f32> = line.split_whitespace().filter_map(|v| v.parse().ok()).collect();
        let [r, g, b] = rgb[..] else { return Err(format!("a line that is not a colour: {line}")) };
        if size == 0 || texels.len() == size * size * size {
            return Err("more colours than LUT_3D_SIZE says".into());
        }
        texels.push([unorm16(r), unorm16(g), unorm16(b), 65535]);
    }
    if size == 0 || texels.len() != size * size * size {
        return Err(format!("{} colours for a cube of {size}", texels.len()));
    }
    Ok(Lut { size, texels })
}

/// The cube in a picture's slices (module doc).
pub fn from_picture(width: usize, height: usize, pixels: &[[u16; 4]]) -> Result<Lut, String> {
    let size = if width == height { (1..=MAX_SIZE).find(|n| n * n * n == width * height).unwrap_or(0) } else { height };
    let fits = (MIN_SIZE..=MAX_SIZE).contains(&size)
        && width * height == size * size * size
        && width % size == 0
        && pixels.len() == width * height;
    if !fits {
        return Err(format!("a picture of {width}x{height} holds no LUT"));
    }
    let columns = width / size;
    let mut texels = Vec::with_capacity(pixels.len());
    for b in 0..size {
        for g in 0..size {
            let start = (b / columns * size + g) * width + b % columns * size;
            texels.extend_from_slice(&pixels[start..start + size]);
        }
    }
    Ok(Lut { size, texels })
}

/// COM on this thread while it lives.
struct Com(bool);
impl Com {
    fn begin() -> Com {
        // SAFETY: balanced by the drop when it took.
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances this thread's CoInitializeEx.
            unsafe { CoUninitialize() };
        }
    }
}

/// A picture file at `width` x `height`, scaled when it is of another size, 8 bits a channel (fx_pass.rs's textures).
pub fn picture(path: &Path, width: u32, height: u32) -> Result<Vec<[u8; 4]>, String> {
    let read = || -> windows::core::Result<Vec<[u8; 4]>> {
        // SAFETY (whole closure): WIC's objects on this thread, COM initialised on it; the pixel buffer owned here.
        unsafe {
            let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let decoder = factory.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let frame: IWICBitmapSource = decoder.GetFrame(0)?.cast()?;
            let (mut w, mut h) = (0u32, 0u32);
            frame.GetSize(&mut w, &mut h)?;
            let mut pixels = WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, &frame)?;
            if (w, h) != (width, height) {
                let scaler = factory.CreateBitmapScaler()?;
                scaler.Initialize(&pixels, width, height, WICBitmapInterpolationModeLinear)?;
                pixels = scaler.cast()?;
            }
            let mut texels = vec![[0u8; 4]; width as usize * height as usize];
            let bytes = core::slice::from_raw_parts_mut(texels.as_mut_ptr().cast::<u8>(), texels.len() * 4);
            pixels.CopyPixels(core::ptr::null(), width * 4, bytes)?;
            Ok(texels)
        }
    };
    let _com = Com::begin();
    read().map_err(|e| e.message())
}

/// The picture's size and its pixels at 16 bits a channel, as stored (no colour management).
fn decode(path: &Path) -> Result<(usize, usize, Vec<[u16; 4]>), String> {
    let read = || -> windows::core::Result<(usize, usize, Vec<[u16; 4]>)> {
        // SAFETY (whole closure): WIC's objects on this thread, COM initialised on it; the pixel buffer owned here.
        unsafe {
            let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let decoder = factory.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let frame: IWICBitmapSource = decoder.GetFrame(0)?.cast()?;
            let (mut w, mut h) = (0u32, 0u32);
            frame.GetSize(&mut w, &mut h)?;
            let (width, height) = (w as usize, h as usize);
            // Larger than any LUT: told by its size, not decoded.
            if width.saturating_mul(height) > MAX_SIZE * MAX_SIZE * MAX_SIZE {
                return Ok((width, height, Vec::new()));
            }
            let pixels = WICConvertBitmapSource(&GUID_WICPixelFormat64bppRGBA, &frame)?;
            let mut texels = vec![[0u16; 4]; width * height];
            let bytes = core::slice::from_raw_parts_mut(texels.as_mut_ptr().cast::<u8>(), texels.len() * 8);
            pixels.CopyPixels(core::ptr::null(), w * 8, bytes)?;
            Ok((width, height, texels))
        }
    };
    let _com = Com::begin();
    read().map_err(|e| e.message())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(lut: &Lut, r: usize, g: usize, b: usize) -> [u16; 4] {
        lut.texels[(b * lut.size + g) * lut.size + r]
    }
    #[test]
    fn a_cube_files_red_runs_fastest() {
        let text = "# made by hand\nTITLE \"x\"\nLUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1.0 1.0 1.0\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n2 1 .5\n";
        let lut = parse_cube(text).ok().unwrap();
        assert_eq!(cell(&lut, 1, 0, 0), [65535, 0, 0, 65535]);
        assert_eq!(cell(&lut, 0, 1, 0), [0, 65535, 0, 65535]);
        assert_eq!(cell(&lut, 0, 0, 1), [0, 0, 65535, 65535]);
        assert_eq!(cell(&lut, 1, 1, 1), [65535, 65535, 32768, 65535]);
        for bad in ["LUT_3D_SIZE 2\n0 0 0", "LUT_1D_SIZE 2\n0 0 0\n1 1 1", "LUT_3D_SIZE 900", "0 0 0", "LUT_3D_SIZE 2\nDOMAIN_MAX 2 2 2"] {
            assert!(parse_cube(bad).is_err(), "{bad}");
        }
    }
    #[test]
    fn a_pictures_slices_side_by_side_and_in_rows() {
        let colour = |r: usize, g: usize, b: usize| [r as u16, g as u16, b as u16, 9];
        // N = 4: 16 x 4, and 8 x 8 with two slices a row
        let strip: Vec<[u16; 4]> = (0..4).flat_map(|y| (0..16).map(move |x| colour(x % 4, y, x / 4))).collect();
        let square: Vec<[u16; 4]> = (0..8).flat_map(|y| (0..8).map(move |x| colour(x % 4, y % 4, y / 4 * 2 + x / 4))).collect();
        for lut in [from_picture(16, 4, &strip), from_picture(8, 8, &square)] {
            let lut = lut.ok().unwrap();
            assert_eq!(lut.size, 4);
            for (r, g, b) in [(0, 0, 0), (3, 0, 0), (0, 3, 1), (1, 2, 3)] {
                assert_eq!(cell(&lut, r, g, b), colour(r, g, b));
            }
        }
        assert!(from_picture(1920, 1080, &[]).is_err());
    }
    /// A file of the machine's own (CVR_LUT_FILE), read through Windows' decoder: greys grow, the corners keep their hue.
    #[test]
    fn a_file_of_this_machine() {
        let Ok(path) = std::env::var("CVR_LUT_FILE") else { return };
        let lut = load(Path::new(&path)).unwrap_or_else(|e| panic!("{e}"));
        let top = lut.size - 1;
        let (r, g, b) = (cell(&lut, top, 0, 0), cell(&lut, 0, top, 0), cell(&lut, 0, 0, top));
        println!("{}: {r:?} {g:?} {b:?}", lut.size);
        assert!(r[0] > r[1].max(r[2]) && g[1] > g[0].max(g[2]) && b[2] > b[0].max(b[1]));
        assert!(cell(&lut, top, top, top)[1] > cell(&lut, top / 2, top / 2, top / 2)[1]);
    }
}
