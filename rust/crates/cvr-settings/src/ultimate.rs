//! THE FORK'S "ULTIMATE" PAGE: the picture's look (cvr-gpu ultimate_pass.rs: a LUT from a file, contrast, colour, bloom,
//! on each eye as it is copied for the headset) and the engine's own look options (cvr-render ultimate_engine.rs). Its
//! keys of vrport.ini, their defaults and ranges; every value at its default leaves the picture as the game drew it.
use core::ffi::{c_char, CStr};
use core::fmt::Write;

/// A LUT's file name in the luts folder, NUL-padded.
pub const LUT_NAME: usize = 64;
/// An engine option of the page: the game's own value, or forced on / off.
pub const ENGINE_GAME: i32 = 0;
pub const ENGINE_ON: i32 = 1;
pub const ENGINE_OFF: i32 = 2;

macro_rules! settings {
    (
        choices { $($(#[$cm:meta])* $c:ident = $ck:literal, $cd:literal, $cmax:literal;)* }
        amounts { $($(#[$am:meta])* $a:ident = $ak:literal, $ad:literal, $lo:literal, $hi:literal;)* }
    ) => {
        #[repr(C)]
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct Ultimate {
            $($(#[$cm])* pub $c: i32,)*
            $($(#[$am])* pub $a: f32,)*
            /// The LUT's file (`lut_name`); empty: none picked.
            pub lut_file: [u8; LUT_NAME],
        }
        impl Ultimate {
            pub const DEFAULT: Ultimate = Ultimate { $($c: $cd,)* $($a: $ad,)* lut_file: [0; LUT_NAME] };
            /// An amount's range, for its slider: (lowest, highest).
            $(pub const fn $a() -> (f32, f32) { ($lo, $hi) })*
            fn set(&mut self, key: &str, value: &str) -> bool {
                match key {
                    $($ck => value.parse().map(|v| self.$c = v).is_ok(),)*
                    $($ak => value.parse().map(|v| self.$a = v).is_ok(),)*
                    "xr_ult_lut_file" => {
                        self.set_lut_name(value);
                        true
                    }
                    _ => false,
                }
            }
            pub fn clamped(self) -> Ultimate {
                let d = Self::DEFAULT;
                Ultimate {
                    $($c: if (0..=$cmax).contains(&self.$c) { self.$c } else { d.$c },)*
                    $($a: if self.$a.is_finite() { self.$a.clamp($lo, $hi) } else { d.$a },)*
                    lut_file: self.lut_file,
                }
            }
            /// Its lines of vrport.ini.
            pub fn ini_text(&self) -> String {
                let v = self.clamped();
                let mut text = String::new();
                $(let _ = writeln!(text, "{}={}", $ck, v.$c);)*
                $(let _ = writeln!(text, "{}={:.3}", $ak, v.$a);)*
                let _ = writeln!(text, "xr_ult_lut_file={}", v.lut_name());
                text
            }
        }
    };
}

settings! {
    choices {
        /// The page's master switch, for the picture and the engine's options alike.
        on = "xr_ultimate", 0, 1;
        lut = "xr_ult_lut", 1, 1;
        deband = "xr_ult_deband", 0, 1;
        dither = "xr_ult_dither", 1, 1;
        // the engine's options: ENGINE_GAME, ENGINE_ON, ENGINE_OFF
        engine_bloom = "xr_ult_engine_bloom", 0, 2;
        engine_flares = "xr_ult_engine_flares", 0, 2;
        engine_heat_haze = "xr_ult_engine_heat_haze", 0, 2;
        engine_rain = "xr_ult_engine_rain", 0, 2;
        engine_volumetric_fog = "xr_ult_engine_volumetric_fog", 0, 2;
        engine_distant_fog = "xr_ult_engine_distant_fog", 0, 2;
        engine_distant_volumetric_fog = "xr_ult_engine_distant_volumetric_fog", 0, 2;
        engine_rim = "xr_ult_engine_rim", 0, 2;
        engine_film_grain = "xr_ult_engine_film_grain", 0, 2;
        engine_chromatic_aberration = "xr_ult_engine_chromatic_aberration", 0, 2;
        engine_skin_ambient = "xr_ult_engine_skin_ambient", 0, 2;
        engine_eyes_ao = "xr_ult_engine_eyes_ao", 0, 2;
        /// The groups of engine values below, each written only while its switch is on.
        clouds = "xr_ult_clouds", 0, 1;
        distance = "xr_ult_distance", 0, 1;
        people = "xr_ult_people", 0, 1;
    }
    amounts {
        // the picture: percent unless noted
        lut_strength = "xr_ult_lut_strength", 100.0, 0.0, 100.0;
        /// Stops.
        exposure = "xr_ult_exposure", 0.0, -1.0, 1.0;
        contrast = "xr_ult_contrast", 0.0, -50.0, 50.0;
        /// The exponent's inverse: above 1 the midtones are brighter.
        gamma = "xr_ult_gamma", 1.0, 0.7, 1.4;
        black = "xr_ult_black", 0.0, -5.0, 5.0;
        saturation = "xr_ult_saturation", 100.0, 0.0, 200.0;
        vibrance = "xr_ult_vibrance", 0.0, 0.0, 100.0;
        local_contrast = "xr_ult_local_contrast", 0.0, 0.0, 100.0;
        adaptive_contrast = "xr_ult_adaptive_contrast", 0.0, 0.0, 100.0;
        neutral = "xr_ult_neutral", 0.0, 0.0, 100.0;
        bloom = "xr_ult_bloom", 0.0, 0.0, 100.0;
        bloom_threshold = "xr_ult_bloom_threshold", 70.0, 30.0, 95.0;
        // the engine's values, in its own units; the defaults are the game's
        cloud_detail = "xr_ult_cloud_detail", 0.75, 0.25, 2.0;
        cloud_noise = "xr_ult_cloud_noise", 1.1, 0.25, 2.0;
        cloud_coverage = "xr_ult_cloud_coverage", 1.3, 0.25, 2.0;
        fog_exponent = "xr_ult_fog_exponent", 2.0, 1.0, 5.0;
        decal_distance = "xr_ult_decal_distance", 40.0, 10.0, 150.0;
        distant_shadow_force = "xr_ult_distant_shadow_force", 0.6, 0.4, 1.0;
        distant_shadow_blur = "xr_ult_distant_shadow_blur", 5.0, 0.0, 20.0;
        hair_scatter_probe = "xr_ult_hair_scatter_probe", 0.47, 0.0, 1.0;
        hair_scatter_sun = "xr_ult_hair_scatter_sun", 0.47, 0.0, 1.0;
        hair_scatter_lamp = "xr_ult_hair_scatter_lamp", 0.47, 0.0, 1.0;
        hair_shine_probe = "xr_ult_hair_shine_probe", 0.8, 0.0, 1.0;
        hair_wrap = "xr_ult_hair_wrap", 0.35, 0.0, 1.0;
        eyes_diffuse = "xr_ult_eyes_diffuse", 0.1, 0.0, 0.5;
    }
}

impl Ultimate {
    /// One line of vrport.ini: true when it was one of these keys.
    ///
    /// # Safety
    /// `line` is a C string.
    pub unsafe fn parse_line(&mut self, line: *const c_char) -> bool {
        // SAFETY: the caller's line.
        let line = unsafe { CStr::from_ptr(line) }.to_string_lossy();
        let Some((key, value)) = line.split_once('=') else { return false };
        self.set(key.trim(), value.trim())
    }
    pub fn lut_name(&self) -> &str {
        let end = self.lut_file.iter().position(|&b| b == 0).unwrap_or(LUT_NAME);
        core::str::from_utf8(&self.lut_file[..end]).unwrap_or("")
    }
    /// A plain file name that fits; anything else (a path, a longer name) picks none.
    pub fn set_lut_name(&mut self, name: &str) {
        self.lut_file = [0; LUT_NAME];
        if name.len() < LUT_NAME && !name.contains(['/', '\\', ':']) && !name.contains(char::is_control) {
            self.lut_file[..name.len()].copy_from_slice(name.as_bytes());
        }
    }
    /// The page with the picture's amounts where they leave it as it is; the LUT and the engine's options kept.
    pub fn neutral_picture(&self) -> Ultimate {
        let d = Self::DEFAULT;
        Ultimate {
            exposure: d.exposure,
            contrast: d.contrast,
            adaptive_contrast: d.adaptive_contrast,
            local_contrast: d.local_contrast,
            black: d.black,
            gamma: d.gamma,
            saturation: d.saturation,
            vibrance: d.vibrance,
            neutral: d.neutral,
            bloom: d.bloom,
            bloom_threshold: d.bloom_threshold,
            deband: d.deband,
            dither: d.dither,
            ..*self
        }
    }
    /// A film look to start from.
    pub fn cinematic_picture(&self) -> Ultimate {
        Ultimate {
            contrast: 8.0,
            adaptive_contrast: 20.0,
            local_contrast: 25.0,
            black: -0.5,
            vibrance: 20.0,
            neutral: 15.0,
            bloom: 12.0,
            deband: 1,
            ..self.neutral_picture()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(v: &mut Ultimate, text: &str) -> usize {
        text.lines()
            .filter(|l| {
                let line = std::ffi::CString::new(*l).unwrap();
                // SAFETY: a C string.
                unsafe { v.parse_line(line.as_ptr()) }
            })
            .count()
    }
    #[test]
    fn its_text_reads_back() {
        let mut v = Ultimate { on: 1, engine_bloom: ENGINE_OFF, people: 1, contrast: -12.5, gamma: 1.15, hair_wrap: 0.25, ..Ultimate::DEFAULT };
        v.set_lut_name("My look 3.4.png");
        let text = v.ini_text();
        let mut back = Ultimate::DEFAULT;
        assert_eq!(read(&mut back, &text), text.lines().count(), "every line is one of its keys");
        assert_eq!(back, v);
        assert_eq!(back.lut_name(), "My look 3.4.png");
        assert_eq!(Ultimate::DEFAULT.clamped(), Ultimate::DEFAULT);
    }
    #[test]
    fn one_key_is_not_another_and_the_values_are_kept_in_range() {
        let mut v = Ultimate::DEFAULT;
        assert_eq!(read(&mut v, "xr_ult_lut_strength = 250\r\nxr_ult_engine_rain=7\nxr_ult_gamma=x\nxr_ultimates=1\nxr_dfr_nr=1"), 2);
        assert_eq!((v.on, v.lut), (0, 1));
        let c = v.clamped();
        assert_eq!((c.lut_strength, c.engine_rain, c.gamma), (100.0, ENGINE_GAME, 1.0));
        assert_eq!(Ultimate { bloom: f32::NAN, ..v }.clamped().bloom, 0.0);
    }
    #[test]
    fn the_picture_presets_keep_the_rest_of_the_page() {
        let mut u = Ultimate { on: 1, engine_rim: ENGINE_OFF, lut_strength: 40.0, ..Ultimate::DEFAULT };
        u.set_lut_name("film.cube");
        let film = u.cinematic_picture();
        assert_ne!(film, u);
        assert_eq!(film.clamped(), film);
        assert_eq!(film.neutral_picture(), u);
    }
    #[test]
    fn a_lut_is_a_file_of_its_folder() {
        let mut v = Ultimate::DEFAULT;
        for bad in ["..\\..\\x.png", "c:x.png", "a/b.cube", &"n".repeat(LUT_NAME)] {
            v.set_lut_name("ok.png");
            v.set_lut_name(bad);
            assert_eq!(v.lut_name(), "", "{bad}");
        }
    }
}
