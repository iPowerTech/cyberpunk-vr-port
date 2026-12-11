//! THE FORK'S DYNAMIC FOVEATED RENDERING (the DFR page): the pure parts.
//!
//! FOVEATED NR. DLSS 5 Neural Rendering (neural_render.rs) runs on a region of each eye instead of the whole eye: its
//! context is made at the region's size, its colour, output, depth and motion are that region's sub-rectangles, and the
//! decode fades the result in from the region's border (the edge blend), so the rest of the eye keeps the game's DLSS
//! picture. The region sits where the eye looks (eye_gaze::dfr_centre; without a gaze, or with the page's gaze switch
//! off, on the eye's lens axis, foveated::eye_axis) and is placed by foveated::center_region, so its origin and size land
//! on whole output pixels and whole render pixels: the depth and motion sub-rectangles are exact. Its size does not
//! change as it moves (one NR context for it).
//!
//! When the region moves on the eye, the model's history (kept in the region's own pixels) would slide with it: the
//! region's motion vectors are then copied with the move added (motion_shift), so the history reprojects onto the scene.
//! The motion scale stays the whole eye's (pixels per unit of the game's vectors do not change with the crop).

/// Where an eye, or a region of it, is in a resource: in pixels of that resource.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct EyeArea {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

/// The region's edges that lie inside the eye (the decode fades in from those only): bits of NrCrop::interior.
pub const EDGE_LEFT: u32 = 1;
pub const EDGE_RIGHT: u32 = 2;
pub const EDGE_TOP: u32 = 4;
pub const EDGE_BOTTOM: u32 = 8;

/// The neural render's region of one eye.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct NrCrop {
    /// In the game's DLSS output.
    pub output: EyeArea,
    /// In its depth and its motion vectors.
    pub depth: EyeArea,
    pub motion: EyeArea,
    /// EDGE_* of the edges inside the eye.
    pub interior: u32,
}

/// The region of `size_percent` (width, height; 20..100 % of the eye) on `axis` (fractions of the eye image), or None
/// for the whole eye (both at 100 %, or an eye with nothing in it).
pub fn nr_crop(output: EyeArea, depth: EyeArea, motion: EyeArea, size_percent: [f32; 2], axis: [f32; 2]) -> Option<NrCrop> {
    if size_percent[0] >= 100.0 && size_percent[1] >= 100.0 {
        return None;
    }
    if output.width == 0 || output.height == 0 || depth.width == 0 || depth.height == 0 || motion.width == 0 || motion.height == 0 {
        return None;
    }
    let settings = crate::foveated::Settings {
        mode: 1,
        width_percent: size_percent[0],
        height_percent: size_percent[1],
        ..Default::default()
    };
    let r = crate::foveated::center_region(settings, depth.width, depth.height, output.width, output.height, axis);
    if r.width == 0 || r.height == 0 || r.input_w == 0 || r.input_h == 0 {
        return None;
    }
    // the same output size wherever it sits: at the image's far edge center_region can round it a pixel smaller, which
    // would make the moving region another NR context
    let fixed = |input: u32, out_full: u32, in_full: u32| ((f64::from(input) * f64::from(out_full) / f64::from(in_full)).round() as u32).clamp(1, out_full);
    let (width, height) = (fixed(r.input_w, output.width, depth.width), fixed(r.input_h, output.height, depth.height));
    let (x, y) = (r.x.min(output.width - width), r.y.min(output.height - height));
    // the motion vectors' grid from the depth's (the same size with DLSS on; scaled when the game hands them smaller)
    let to_motion = |v: u32, full_motion: u32, full_depth: u32| ((u64::from(v) * u64::from(full_motion) + u64::from(full_depth) / 2) / u64::from(full_depth)) as u32;
    let mx = to_motion(r.source_x, motion.width, depth.width);
    let my = to_motion(r.source_y, motion.height, depth.height);
    let mw = to_motion(r.input_w, motion.width, depth.width).clamp(1, motion.width - mx.min(motion.width - 1));
    let mh = to_motion(r.input_h, motion.height, depth.height).clamp(1, motion.height - my.min(motion.height - 1));
    let mut interior = 0;
    if x > 0 {
        interior |= EDGE_LEFT;
    }
    if x + width < output.width {
        interior |= EDGE_RIGHT;
    }
    if y > 0 {
        interior |= EDGE_TOP;
    }
    if y + height < output.height {
        interior |= EDGE_BOTTOM;
    }
    Some(NrCrop {
        output: EyeArea { left: output.left + x, top: output.top + y, width, height },
        depth: EyeArea { left: depth.left + r.source_x, top: depth.top + r.source_y, width: r.input_w, height: r.input_h },
        motion: EyeArea { left: motion.left + mx, top: motion.top + my, width: mw, height: mh },
        interior,
    })
}

/// The edge blend's ramp in output pixels, horizontal and vertical: `percent` of the way from the region's border to its
/// centre.
pub fn feather_px(crop: EyeArea, percent: f32) -> [f32; 2] {
    let f = if percent.is_finite() { percent.clamp(0.0, 100.0) / 100.0 } else { 0.0 };
    [f * crop.width as f32 * 0.5, f * crop.height as f32 * 0.5]
}

/// What the region's motion vectors gain when the region has moved by `moved` output pixels on the eye (its origin now
/// minus its origin at the last pass), in the game's units. The model reads a vector v as v * `scale` (its MVecScale)
/// pixels of the vectors' own image -- the render size, as DLSS itself gets them, the scale NR was tuned with -- and
/// finds the previous frame that far from the pixel; in the region's own pixels the previous frame lies `moved`
/// further, which is `moved` * `per_output` (the vectors' pixels per output pixel) of the vectors' pixels. None when it
/// did not move or the scale cannot be inverted.
pub fn motion_shift(moved: [i32; 2], per_output: [f32; 2], scale: [f32; 2]) -> Option<[f32; 2]> {
    let usable = |s: f32| s.is_finite() && s.abs() > 1e-6;
    if moved == [0, 0] || !usable(scale[0]) || !usable(scale[1]) || !per_output.iter().all(|p| p.is_finite() && *p > 0.0) {
        return None;
    }
    Some([moved[0] as f32 * per_output[0] / scale[0], moved[1] as f32 * per_output[1] / scale[1]])
}

/// How long a new region size must hold still before it is applied: each size is a new NR context (its video memory,
/// a short hitch, a history started again), so a slider being dragged makes none.
pub const SETTLE_MS: u64 = 1000;

/// The region's size as applied: the panel's first value at once, a later one after it has held for SETTLE_MS.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Settle {
    applied: Option<[f32; 2]>,
    pending: [f32; 2],
    since: u64,
}
impl Settle {
    pub const NEW: Settle = Settle { applied: None, pending: [0.0; 2], since: 0 };
    pub fn update(&mut self, want: [f32; 2], now_ms: u64) -> [f32; 2] {
        let Some(applied) = self.applied else {
            self.applied = Some(want);
            self.pending = want;
            return want;
        };
        if want != self.pending {
            self.pending = want;
            self.since = now_ms;
        }
        if applied != self.pending && now_ms.saturating_sub(self.since) >= SETTLE_MS {
            self.applied = Some(self.pending);
        }
        self.applied.unwrap_or(want)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn area(left: u32, top: u32, width: u32, height: u32) -> EyeArea {
        EyeArea { left, top, width, height }
    }

    #[test]
    fn the_whole_eye_is_no_crop() {
        let (o, d) = (area(0, 0, 2536, 2040), area(0, 0, 1471, 1183));
        assert_eq!(nr_crop(o, d, d, [100.0, 100.0], [0.5, 0.5]), None);
        assert_eq!(nr_crop(area(0, 0, 0, 0), d, d, [50.0, 50.0], [0.5, 0.5]), None);
    }

    #[test]
    fn a_centred_half_lands_on_whole_pixels_of_both_grids() {
        // the Dream Air's eye: 2536x2040 output, 1471x1183 render; the right eye's output half at x 2536
        let (o, d) = (area(2536, 0, 2536, 2040), area(1471, 0, 1471, 1183));
        let c = nr_crop(o, d, d, [50.0, 50.0], [0.5, 0.5]).unwrap();
        let (sx, sy) = (2536.0 / 1471.0, 2040.0 / 1183.0);
        // its output area is its render area scaled, both inside their eye
        assert_eq!(c.output.left - o.left, ((c.depth.left - d.left) as f64 * sx).round() as u32);
        assert_eq!(c.output.top, (c.depth.top as f64 * sy).round() as u32);
        assert!(c.output.left + c.output.width <= o.left + o.width && c.output.top + c.output.height <= o.height);
        assert!(c.depth.left + c.depth.width <= d.left + d.width && c.depth.top + c.depth.height <= d.height);
        // about half each way, about centred
        assert!((c.output.width as i32 - 1268).abs() <= 16 && (c.output.height as i32 - 1020).abs() <= 16, "{c:?}");
        let centre = c.output.left - o.left + c.output.width / 2;
        assert!((centre as i32 - 1268).abs() <= 16, "{c:?}");
        // the motion is the depth's grid here
        assert_eq!(c.motion, c.depth);
        assert_eq!(c.interior, EDGE_LEFT | EDGE_RIGHT | EDGE_TOP | EDGE_BOTTOM);
    }

    #[test]
    fn a_full_width_band_fades_in_only_at_top_and_bottom() {
        let (o, d) = (area(0, 0, 2536, 2040), area(0, 0, 1471, 1183));
        let c = nr_crop(o, d, d, [100.0, 40.0], [0.5, 0.5]).unwrap();
        assert_eq!((c.output.left, c.output.width), (0, 2536));
        assert_eq!(c.interior, EDGE_TOP | EDGE_BOTTOM);
    }

    #[test]
    fn half_size_motion_takes_the_matching_half() {
        let (o, d, m) = (area(0, 0, 2536, 2040), area(0, 0, 1472, 1184), area(0, 0, 736, 592));
        let c = nr_crop(o, d, m, [50.0, 50.0], [0.5, 0.5]).unwrap();
        assert_eq!(c.motion.left, (c.depth.left + 1) / 2);
        assert!((c.motion.width as i32 * 2 - c.depth.width as i32).abs() <= 1, "{c:?}");
        assert!((c.motion.height as i32 * 2 - c.depth.height as i32).abs() <= 1, "{c:?}");
        assert!(c.motion.left + c.motion.width <= 736 && c.motion.top + c.motion.height <= 592);
    }

    #[test]
    fn the_lens_axis_moves_the_region_and_keeps_it_inside() {
        let (o, d) = (area(0, 0, 2536, 2040), area(0, 0, 1471, 1183));
        let nose = nr_crop(o, d, d, [40.0, 40.0], [0.62, 0.41]).unwrap();
        let centre = nr_crop(o, d, d, [40.0, 40.0], [0.5, 0.5]).unwrap();
        assert!(nose.output.left > centre.output.left && nose.output.top < centre.output.top);
        let edge = nr_crop(o, d, d, [40.0, 40.0], [0.9, 0.1]).unwrap();
        assert!(edge.output.left + edge.output.width <= 2536 && edge.output.top == 0);
        assert_eq!(edge.interior & EDGE_TOP, 0);
    }

    #[test]
    fn a_moving_region_keeps_its_size_up_to_the_edges() {
        let (o, d) = (area(2536, 0, 2536, 2040), area(1471, 0, 1471, 1183));
        let centre = nr_crop(o, d, d, [40.0, 40.0], [0.5, 0.5]).unwrap();
        for i in 0..=100 {
            let t = i as f32 / 100.0;
            for axis in [[t, 0.5], [0.5, t], [t, t], [1.0 - t, t]] {
                let c = nr_crop(o, d, d, [40.0, 40.0], axis).unwrap();
                assert_eq!((c.output.width, c.output.height), (centre.output.width, centre.output.height), "{axis:?}");
                assert_eq!((c.depth.width, c.depth.height), (centre.depth.width, centre.depth.height), "{axis:?}");
                assert!(c.output.left >= o.left && c.output.left + c.output.width <= o.left + o.width, "{axis:?}");
                assert!(c.output.top + c.output.height <= o.height && c.depth.left + c.depth.width <= d.left + d.width, "{axis:?}");
            }
        }
    }

    #[test]
    fn a_move_becomes_the_vectors_shift_in_the_games_units() {
        assert_eq!(motion_shift([0, 0], [1.0; 2], [2.0, 2.0]), None, "no move, no copy");
        assert_eq!(motion_shift([12, -6], [1.0; 2], [2.0, -4.0]), Some([6.0, 1.5]));
        assert_eq!(motion_shift([12, -6], [0.5; 2], [2.0, -4.0]), Some([3.0, 0.75]), "output pixels to the vectors' pixels");
        assert_eq!(motion_shift([3, 0], [1.0; 2], [0.0, 1.0]), None);
        assert_eq!(motion_shift([3, 0], [1.0; 2], [f32::NAN, 1.0]), None);
        assert_eq!(motion_shift([3, 0], [0.0, 1.0], [1.0, 1.0]), None);
        // the model then finds the previous frame `moved` output pixels further, in the vectors' pixels:
        // (v + shift) * scale = v * scale + moved * per_output (a 1471x1183 eye of vectors under a 2536x2040 output, the
        // side-by-side vectors' doubled width in the scale)
        let (v, scale, moved, per) = ([0.25f32, -0.5f32], [2942.0f32, 1183.0f32], [-37, 21], [1471.0 / 2536.0, 1183.0 / 2040.0]);
        let s = motion_shift(moved, per, scale).unwrap();
        for k in 0..2 {
            assert!(((v[k] + s[k]) * scale[k] - (v[k] * scale[k] + moved[k] as f32 * per[k])).abs() < 1e-3);
        }
    }

    #[test]
    fn the_ramp_is_a_share_of_the_half_size() {
        let c = area(10, 10, 1000, 600);
        assert_eq!(feather_px(c, 0.0), [0.0, 0.0]);
        assert_eq!(feather_px(c, 20.0), [100.0, 60.0]);
        assert_eq!(feather_px(c, 250.0), [500.0, 300.0]);
        assert_eq!(feather_px(c, f32::NAN), [0.0, 0.0]);
    }

    #[test]
    fn a_size_applies_once_it_holds_still() {
        let mut s = Settle::NEW;
        assert_eq!(s.update([50.0, 50.0], 100), [50.0, 50.0], "the first value at once");
        assert_eq!(s.update([51.0, 50.0], 200), [50.0, 50.0]);
        assert_eq!(s.update([52.0, 50.0], 900), [50.0, 50.0], "still being dragged");
        assert_eq!(s.update([52.0, 50.0], 1899), [50.0, 50.0]);
        assert_eq!(s.update([52.0, 50.0], 1900), [52.0, 50.0]);
        assert_eq!(s.update([52.0, 50.0], 5000), [52.0, 50.0]);
    }
}
