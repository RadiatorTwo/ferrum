//! Gamma-correct glyph rasterization via swash.
//!
//! Provides [`GlyphRasterizer`] which is shared by the GPU atlas and CPU glyph cache.
//! The rasterization mode (grayscale vs LCD subpixel) follows the antialiasing
//! setting and the display scale factor, see [`RasterMode::resolve`].

use swash::scale::outline::Outline;
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::{Format, Point, Vector, Verb};
use swash::FontRef;

use crate::config::{FontAntialiasing, FontConfig, FontWeight, load_fonts};

/// Horizontal outline shifts (in pixels) for the R, G and B coverage masks on a
/// display with RGB stripes.
///
/// The red stripe sits 1/3 pixel left of the pixel center, so the outline moves
/// right to sample it, and the other way round for blue. `Format::Subpixel`
/// shifts in the opposite direction (BGR order), which smears every vertical
/// stem on RGB displays.
const RGB_STRIPE_OFFSETS: [f32; 3] = [1.0 / 3.0, 0.0, -1.0 / 3.0];

/// How to rasterize glyph coverage.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RasterMode {
    /// One byte per pixel.
    Grayscale,
    /// Three bytes per pixel (R, G, B coverage separately).
    LcdSubpixel,
}

impl RasterMode {
    /// Selects the rasterization mode for an antialiasing setting.
    ///
    /// `Auto` uses grayscale on high-DPI displays (scale factor 2.0 and up).
    pub fn resolve(antialiasing: FontAntialiasing, scale: f64) -> Self {
        match antialiasing {
            FontAntialiasing::Grayscale => RasterMode::Grayscale,
            FontAntialiasing::Subpixel => RasterMode::LcdSubpixel,
            FontAntialiasing::Auto if scale >= 2.0 => RasterMode::Grayscale,
            FontAntialiasing::Auto => RasterMode::LcdSubpixel,
        }
    }
}

/// Returns `true` for glyphs that must line up with neighboring cells: box
/// drawing, block elements and Powerline separators. Thickening them would push
/// them past the cell edge.
fn connects_to_neighbor_cells(ch: char) -> bool {
    matches!(ch, '\u{2500}'..='\u{259F}' | '\u{E0B0}'..='\u{E0D4}')
}

/// Twice the signed area of the closed polygon through `points`.
fn signed_area(points: &[Point]) -> f32 {
    let previous = points.iter().cycle().skip(points.len().saturating_sub(1));
    points
        .iter()
        .zip(previous)
        .map(|(cur, prev)| (cur.y - prev.y) * (cur.x + prev.x))
        .sum()
}

/// Returns the sign that `embolden` needs to thicken `outline` (1.0 or -1.0).
///
/// swash 0.2.6 reads the winding direction from one polygon through the points
/// of all contours. For glyphs with separate parts, such as `i`, that can yield
/// the wrong direction, and the strokes get thinner. A negative strength undoes
/// the mistake. The correct direction is the sum over the individual contours.
fn embolden_sign(outline: &Outline) -> f32 {
    let points = outline.points();
    let mut contours_area = 0.0;
    let mut start = 0;
    let mut end = 0;
    for verb in outline.verbs() {
        match verb {
            Verb::MoveTo => {
                contours_area += signed_area(&points[start..end]);
                start = end;
                end += 1;
            }
            Verb::LineTo => end += 1,
            Verb::QuadTo => end += 2,
            Verb::CurveTo => end += 3,
            Verb::Close => {}
        }
    }
    contours_area += signed_area(&points[start..end]);

    if (signed_area(points) > 0.0) == (contours_area > 0.0) {
        1.0
    } else {
        -1.0
    }
}

/// Coverage data produced by rasterizing one glyph.
pub enum GlyphCoverage {
    /// One byte per pixel: linear alpha coverage (0 = transparent, 255 = opaque).
    Grayscale(Vec<u8>),
    /// Three bytes per pixel: per-channel coverage `[R_cov, G_cov, B_cov]`.
    Lcd(Vec<[u8; 3]>),
}

/// Metadata and pixel coverage for a rasterized glyph.
pub struct RasterizedGlyph {
    pub coverage: GlyphCoverage,
    pub width:    u32,
    pub height:   u32,
    /// Horizontal offset from cell origin to the glyph's left edge (can be negative).
    pub left:     i32,
    /// Distance from baseline to the glyph's top edge.
    pub top:      i32,
}

/// Cell-layout metrics derived from the primary font at the current size.
pub struct GlyphMetrics {
    pub cell_width:  u32,
    pub cell_height: u32,
    pub ascent:      i32,
}

/// Wraps swash rasterization. Shared between the GPU atlas and CPU renderer.
pub struct GlyphRasterizer {
    scale_ctx:     ScaleContext,
    font_data:     &'static [u8],
    fallback_data: Vec<&'static [u8]>,
    weight:        FontWeight,
    pub font_size: f32,
    pub mode:      RasterMode,
}

impl GlyphRasterizer {
    /// Creates a new rasterizer from static font bytes (compiled into the binary).
    pub fn new(
        font_data:     &'static [u8],
        fallback_data: Vec<&'static [u8]>,
        weight:        FontWeight,
        font_size:     f32,
        mode:          RasterMode,
    ) -> Self {
        Self {
            scale_ctx: ScaleContext::new(),
            font_data,
            fallback_data,
            weight,
            font_size,
            mode,
        }
    }

    /// Creates a rasterizer for the configured font at scale factor 1.0.
    ///
    /// `FontMetrics::recompute` adjusts size and mode to the actual display scale.
    pub fn from_config(font: &FontConfig) -> Self {
        let (font_data, fallback_data) = load_fonts(font.family);
        let mode = RasterMode::resolve(font.antialiasing, 1.0);
        Self::new(font_data, fallback_data, font.weight, font.size, mode)
    }

    /// Updates font size and/or raster mode. Call on settings change or DPI change.
    ///
    /// `ScaleContext` is reusable across size and mode changes — it is not recreated here.
    pub fn rebuild(&mut self, font_size: f32, mode: RasterMode) {
        self.font_size = font_size;
        self.mode = mode;
    }

    /// Returns the font bytes and whether it is the primary font.
    ///
    /// Returning `(&'static [u8], bool)` instead of `FontRef<'_>` avoids a
    /// split-borrow conflict between `self.font_data` (immutable) and
    /// `self.scale_ctx` (mutable).
    fn font_bytes_for_char(&self, ch: char) -> (&'static [u8], bool) {
        // Font bytes are &'static data compiled into the binary.
        // FontRef::from_index returns None only for malformed data, which is
        // validated by tests — fall back to primary silently if it ever fails.
        let Some(primary) = FontRef::from_index(self.font_data, 0) else {
            return (self.font_data, true);
        };
        if primary.charmap().map(ch) != 0 {
            return (self.font_data, true);
        }
        for fb in &self.fallback_data {
            if let Some(f) = FontRef::from_index(fb, 0)
                && f.charmap().map(ch) != 0
            {
                return (fb, false);
            }
        }
        (self.font_data, true)
    }

    /// Rasterizes `ch` and returns coverage data, or `None` for empty glyphs (e.g. space).
    pub fn rasterize(&mut self, ch: char) -> Option<RasterizedGlyph> {
        // Resolve font bytes first to avoid a split-borrow conflict between
        // font_data (immutable) and scale_ctx (mutable).
        let (font_bytes, is_primary) = self.font_bytes_for_char(ch);
        let font = FontRef::from_index(font_bytes, 0)?;
        let glyph_id = font.charmap().map(ch);
        if glyph_id == 0 {
            return None;
        }

        // Fallback fonts may contain wide glyphs (e.g. box-drawing symbols wider than
        // the primary font's em). Scale the render size down so the glyph fits in one cell.
        let render_size = if !is_primary {
            let primary = FontRef::from_index(self.font_data, 0)?;
            let m_id  = primary.charmap().map('M');
            let cell_w = primary
                .glyph_metrics(&[])
                .scale(self.font_size)
                .advance_width(m_id);
            let adv = font
                .glyph_metrics(&[])
                .scale(self.font_size)
                .advance_width(glyph_id);
            if adv > cell_w && cell_w > 0.0 {
                self.font_size * (cell_w / adv)
            } else {
                self.font_size
            }
        } else {
            self.font_size
        };

        let format = match self.mode {
            RasterMode::Grayscale    => Format::Alpha,
            RasterMode::LcdSubpixel  => Format::CustomSubpixel(RGB_STRIPE_OFFSETS),
        };

        let mut scaler = self
            .scale_ctx
            .builder(font)
            .size(render_size)
            .hint(true)
            .build();

        let growth = if self.weight == FontWeight::Normal || connects_to_neighbor_cells(ch) {
            0.0
        } else {
            let outline = scaler.scale_outline(glyph_id)?;
            embolden_sign(&outline) * self.weight.outline_growth() * render_size
        };

        // `embolden` also moves the outline by `growth` on both axes. Moving it
        // back by the same amount keeps the glyph centered in its cell.
        let image = Render::new(&[Source::Outline])
            .format(format)
            .embolden(growth)
            .offset(Vector::new(-growth, -growth))
            .render(&mut scaler, glyph_id)?;

        let w = image.placement.width;
        let h = image.placement.height;
        if w == 0 || h == 0 {
            return None;
        }

        let coverage = match self.mode {
            RasterMode::Grayscale => GlyphCoverage::Grayscale(image.data),
            RasterMode::LcdSubpixel => {
                // swash returns RGBA (4 bytes/pixel) for subpixel formats —
                // take R, G, B coverage and discard the 4th (alpha/padding) byte.
                let pixels = image.data
                    .chunks_exact(4)
                    .map(|c| [c[0], c[1], c[2]])
                    .collect();
                GlyphCoverage::Lcd(pixels)
            }
        };

        Some(RasterizedGlyph {
            coverage,
            width:  w,
            height: h,
            left:   image.placement.left,
            top:    image.placement.top,
        })
    }

    /// Returns cell layout metrics (cell_width, cell_height, ascent) for the current font/size.
    pub fn metrics(&mut self) -> GlyphMetrics {
        let Some(font) = FontRef::from_index(self.font_data, 0) else {
            // Font data is compiled into the binary and validated by tests.
            // Return a non-zero fallback so cell dimensions are never zero.
            return GlyphMetrics { cell_width: 8, cell_height: 16, ascent: 12 };
        };
        let m = font.metrics(&[]).scale(self.font_size);
        let cell_height = (m.ascent + m.descent + m.leading).ceil() as u32;

        let m_id = font.charmap().map('M');
        let adv = font.glyph_metrics(&[]).scale(self.font_size).advance_width(m_id);
        let cell_width = adv.ceil() as u32;
        let ascent = m.ascent.ceil() as i32;

        GlyphMetrics { cell_width, cell_height, ascent }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jetbrains_mono() -> &'static [u8] {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/assets/fonts/JetBrainsMono-Regular.ttf"
        ))
    }

    fn make_rasterizer() -> GlyphRasterizer {
        with_weight(FontWeight::Normal)
    }

    fn with_weight(weight: FontWeight) -> GlyphRasterizer {
        GlyphRasterizer::new(jetbrains_mono(), vec![], weight, 14.0, RasterMode::Grayscale)
    }

    /// Returns the summed coverage and its horizontal and vertical center, in
    /// pixels relative to the cell origin and the baseline.
    fn ink(r: &mut GlyphRasterizer, ch: char) -> (f32, f32, f32) {
        let glyph = r.rasterize(ch).expect("glyph should rasterize");
        let GlyphCoverage::Grayscale(data) = glyph.coverage else {
            panic!("expected grayscale, got LCD");
        };
        let (mut sum, mut sum_x, mut sum_y) = (0.0, 0.0, 0.0);
        for (i, &cov) in data.iter().enumerate() {
            let cov = f32::from(cov);
            let i = i as u32;
            sum += cov;
            sum_x += cov * (glyph.left as f32 + (i % glyph.width) as f32);
            sum_y += cov * (glyph.top as f32 - (i / glyph.width) as f32);
        }
        (sum, sum_x / sum, sum_y / sum)
    }

    #[test]
    fn auto_antialiasing_follows_scale_factor() {
        let auto = |scale| RasterMode::resolve(FontAntialiasing::Auto, scale);
        assert_eq!(auto(1.0), RasterMode::LcdSubpixel);
        assert_eq!(auto(1.9), RasterMode::LcdSubpixel);
        assert_eq!(auto(2.0), RasterMode::Grayscale);
        assert_eq!(auto(3.0), RasterMode::Grayscale);
    }

    #[test]
    fn explicit_antialiasing_ignores_scale_factor() {
        for scale in [1.0, 2.0] {
            assert_eq!(
                RasterMode::resolve(FontAntialiasing::Grayscale, scale),
                RasterMode::Grayscale
            );
            assert_eq!(
                RasterMode::resolve(FontAntialiasing::Subpixel, scale),
                RasterMode::LcdSubpixel
            );
        }
    }

    #[test]
    fn heavier_weights_add_ink_to_every_ascii_glyph() {
        for &family in crate::config::FontFamily::ALL {
            let mut rasterizers: Vec<_> = FontWeight::ALL
                .iter()
                .map(|&weight| {
                    GlyphRasterizer::from_config(&FontConfig {
                        family,
                        weight,
                        antialiasing: FontAntialiasing::Grayscale,
                        ..FontConfig::default()
                    })
                })
                .collect();
            for ch in '!'..='~' {
                let sums: Vec<f32> = rasterizers.iter_mut().map(|r| ink(r, ch).0).collect();
                assert!(
                    sums.is_sorted_by(|lighter, heavier| lighter < heavier),
                    "{family:?} {ch}: ink per weight is {sums:?}"
                );
            }
        }
    }

    #[test]
    fn heavier_weights_keep_glyphs_centered() {
        // These are symmetric, so the center must not move when strokes get thicker.
        // ':' has separate parts like 'i'.
        for ch in ['H', ':'] {
            let (_, x, y) = ink(&mut with_weight(FontWeight::Normal), ch);
            let (_, bold_x, bold_y) = ink(&mut with_weight(FontWeight::ExtraBold), ch);
            assert!((x - bold_x).abs() < 0.1, "{ch}: x center moved from {x} to {bold_x}");
            assert!((y - bold_y).abs() < 0.1, "{ch}: y center moved from {y} to {bold_y}");
        }
    }

    #[test]
    fn weight_does_not_change_box_drawing() {
        for ch in ['\u{2502}', '\u{2588}'] {
            let normal = ink(&mut with_weight(FontWeight::Normal), ch);
            let bold = ink(&mut with_weight(FontWeight::ExtraBold), ch);
            assert_eq!(normal, bold, "{ch} should keep its shape");
        }
    }

    #[test]
    fn rasterize_ascii_returns_grayscale_coverage() {
        let mut r = make_rasterizer();
        let glyph = r.rasterize('A').expect("'A' should rasterize");
        assert!(glyph.width > 0 && glyph.height > 0);
        match glyph.coverage {
            GlyphCoverage::Grayscale(data) => {
                assert_eq!(data.len(), (glyph.width * glyph.height) as usize);
                assert!(data.iter().any(|&b| b > 0), "coverage should be non-zero");
            }
            GlyphCoverage::Lcd(_) => panic!("expected grayscale, got LCD"),
        }
    }

    #[test]
    fn rasterize_space_returns_none() {
        let mut r = make_rasterizer();
        assert!(r.rasterize(' ').is_none());
    }

    #[test]
    fn rasterize_lcd_returns_three_channel_coverage() {
        let mut r = with_weight(FontWeight::Normal);
        r.rebuild(14.0, RasterMode::LcdSubpixel);
        let glyph = r.rasterize('A').expect("'A' should rasterize in LCD mode");
        assert!(glyph.width > 0 && glyph.height > 0);
        match glyph.coverage {
            GlyphCoverage::Lcd(data) => {
                let expected = (glyph.width * glyph.height) as usize;
                assert_eq!(
                    data.len(),
                    expected,
                    "LCD data length ({}) must equal width×height ({})",
                    data.len(),
                    expected,
                );
            }
            GlyphCoverage::Grayscale(_) => panic!("expected LCD, got grayscale"),
        }
    }

    #[test]
    fn lcd_coverage_follows_rgb_stripe_order() {
        // Across a vertical stem, coverage must rise to one peak and fall again
        // when the subpixels are read in their physical order (R, G, B).
        let mut r = with_weight(FontWeight::Normal);
        r.rebuild(16.0, RasterMode::LcdSubpixel);
        let glyph = r.rasterize('l').expect("'l' should rasterize in LCD mode");
        let GlyphCoverage::Lcd(data) = glyph.coverage else {
            panic!("expected LCD, got grayscale");
        };
        let width = glyph.width as usize;
        let middle = glyph.height as usize / 2;
        let row: Vec<u8> = data[middle * width..(middle + 1) * width]
            .iter()
            .flatten()
            .copied()
            .collect();
        let peak = row.iter().enumerate().max_by_key(|&(_, &v)| v).map_or(0, |(i, _)| i);
        assert!(row[peak] > 0, "stem row should have coverage: {row:?}");
        assert!(
            row[..=peak].is_sorted() && row[peak..].iter().rev().is_sorted(),
            "subpixel coverage should have a single peak: {row:?}"
        );
    }

    #[test]
    fn metrics_are_nonzero() {
        let mut r = make_rasterizer();
        let m = r.metrics();
        assert!(m.cell_width > 0, "cell_width must be > 0");
        assert!(m.cell_height > 0, "cell_height must be > 0");
        assert!(m.ascent > 0, "ascent must be > 0");
    }

    #[test]
    fn rebuild_changes_mode() {
        let mut r = make_rasterizer();
        assert_eq!(r.mode, RasterMode::Grayscale);
        r.rebuild(16.0, RasterMode::LcdSubpixel);
        assert_eq!(r.mode, RasterMode::LcdSubpixel);
        assert_eq!(r.font_size, 16.0);
    }

    #[test]
    fn fallback_wide_glyph_fits_within_cell() {
        // Use JetBrains Mono as primary and also as fallback (simulates the case
        // where a glyph is resolved from a fallback font). The primary cell width
        // is measured from 'M', and a wide glyph from the "fallback" must not
        // produce a rasterized width that exceeds roughly 2× the cell width.
        let primary = jetbrains_mono();
        let mut r = GlyphRasterizer::new(
            primary, vec![primary], FontWeight::Normal, 14.0, RasterMode::Grayscale,
        );
        let cell_w = r.metrics().cell_width as f32;

        // 'W' is one of the widest printable ASCII glyphs.
        let glyph = r.rasterize('W').expect("'W' should rasterize");
        assert!(
            glyph.width as f32 <= cell_w * 2.0,
            "rasterized width ({}) should not vastly exceed cell_width ({})",
            glyph.width,
            cell_w,
        );
    }
}
