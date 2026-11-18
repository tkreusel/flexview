//! Text labels: CPU-rasterized text (ab_glyph, the Ubuntu font egui ships)
//! packed into one R8 atlas texture, drawn as screen-facing quads on top
//! of the scene.

use std::collections::HashMap;

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use bytemuck::{Pod, Zeroable};

pub const ATLAS_SIZE: u32 = 2048;
/// Empty pixels around each rasterized label (room for the halo).
const PAD: u32 = 3;

static FONT_DATA: &[u8] = epaint_default_fonts::UBUNTU_LIGHT;

/// Placement of one rasterized text in the atlas (pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtlasRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Shelf-packed atlas of rasterized texts, keyed by (text, pixel size).
pub struct TextAtlas {
    font: FontRef<'static>,
    entries: HashMap<(String, u32), AtlasRect>,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
    /// Regions rasterized since the last upload: (rect, coverage bytes).
    pending: Vec<(AtlasRect, Vec<u8>)>,
    /// The atlas was reset; everything must be re-uploaded.
    pub cleared: bool,
}

impl Default for TextAtlas {
    fn default() -> Self {
        TextAtlas {
            font: FontRef::try_from_slice(FONT_DATA).expect("bundled font"),
            entries: HashMap::new(),
            shelf_x: 0,
            shelf_y: 0,
            shelf_h: 0,
            pending: Vec::new(),
            cleared: true,
        }
    }
}

impl TextAtlas {
    /// The atlas rectangle of `text` at `px` pixels, rasterizing it if new.
    /// `None` if it does not fit even in an empty atlas.
    pub fn get(&mut self, text: &str, px: u32) -> Option<AtlasRect> {
        let px = px.clamp(4, 256);
        if let Some(r) = self.entries.get(&(text.to_string(), px)) {
            return Some(*r);
        }
        let (w, h, pixels) = rasterize(&self.font, text, px as f32);
        let rect = match self.place(w, h) {
            Some(r) => r,
            None => {
                // Full: start over (labels in use are re-added this frame).
                self.entries.clear();
                self.pending.clear();
                self.shelf_x = 0;
                self.shelf_y = 0;
                self.shelf_h = 0;
                self.cleared = true;
                self.place(w, h)?
            }
        };
        self.entries.insert((text.to_string(), px), rect);
        self.pending.push((rect, pixels));
        Some(rect)
    }

    fn place(&mut self, w: u32, h: u32) -> Option<AtlasRect> {
        if w > ATLAS_SIZE || h > ATLAS_SIZE {
            return None;
        }
        if self.shelf_x + w > ATLAS_SIZE {
            self.shelf_y += self.shelf_h;
            self.shelf_x = 0;
            self.shelf_h = 0;
        }
        if self.shelf_y + h > ATLAS_SIZE {
            return None;
        }
        let r = AtlasRect {
            x: self.shelf_x,
            y: self.shelf_y,
            w,
            h,
        };
        self.shelf_x += w;
        self.shelf_h = self.shelf_h.max(h);
        Some(r)
    }

    /// Regions to upload, emptied.
    pub fn take_pending(&mut self) -> Vec<(AtlasRect, Vec<u8>)> {
        std::mem::take(&mut self.pending)
    }
}

/// Coverage of `text` at `px` pixels (one byte per pixel, width ×
/// height), with [`PAD`] pixels around it; for text composited on the CPU
/// (the color key in saved images).
pub fn text_coverage(text: &str, px: f32) -> (u32, u32, Vec<u8>) {
    let font = FontRef::try_from_slice(FONT_DATA).expect("bundled font");
    rasterize(&font, text, px)
}

/// Pixels around rasterized text.
pub const TEXT_PAD: u32 = PAD;

/// Coverage image of `text` (one byte per pixel) with [`PAD`] around it.
fn rasterize(font: &FontRef<'static>, text: &str, px: f32) -> (u32, u32, Vec<u8>) {
    let scaled = font.as_scaled(PxScale::from(px));
    let ascent = scaled.ascent();
    let height = (ascent - scaled.descent()).ceil() as u32;
    let mut width = 0.0f32;
    let mut prev = None;
    let mut glyphs = Vec::new();
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        if let Some(p) = prev {
            width += scaled.kern(p, id);
        }
        glyphs.push(id.with_scale_and_position(px, ab_glyph::point(width, ascent)));
        width += scaled.h_advance(id);
        prev = Some(id);
    }
    let w = width.ceil() as u32 + 2 * PAD + 2;
    let h = height + 2 * PAD;
    let mut pixels = vec![0u8; (w * h) as usize];
    for g in glyphs {
        if let Some(outline) = font.outline_glyph(g) {
            let b = outline.px_bounds();
            // The bundled font is a light weight: stamp each glyph twice,
            // a fraction of a stroke apart, for a slightly bolder label.
            let bold = (px / 22.0).clamp(0.5, 2.0);
            outline.draw(|x, y, c| {
                let fx = b.min.x + x as f32 + PAD as f32;
                let py = b.min.y as i32 + y as i32 + PAD as i32;
                for dx in [0.0, bold] {
                    let px = (fx + dx) as i32;
                    if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                        let i = (py as u32 * w + px as u32) as usize;
                        pixels[i] = pixels[i].max((c.clamp(0.0, 1.0) * 255.0) as u8);
                    }
                }
            });
        }
    }
    (w, h, pixels)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct LabelInstance {
    /// Anchor in the model's own frame.
    pub anchor: [f32; 3],
    /// Pixel offset of the label's lower-left corner from the anchor.
    pub offset: [f32; 2],
    /// Label size in pixels.
    pub size: [f32; 2],
    /// Atlas rectangle in texture coordinates (u0, v0, u1, v1).
    pub uv: [f32; 4],
    pub color: [u8; 4],
    pub halo: [u8; 4],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rasterizes_and_packs() {
        let mut atlas = TextAtlas::default();
        let a = atlas.get("LYS 23", 18).unwrap();
        assert!(a.w > 30 && a.h > 15, "{a:?}");
        assert_eq!(atlas.get("LYS 23", 18), Some(a)); // cached
        let b = atlas.get("CA", 18).unwrap();
        assert_ne!(a, b);
        let pending = atlas.take_pending();
        assert_eq!(pending.len(), 2);
        let (rect, pixels) = &pending[0];
        assert_eq!(pixels.len() as u32, rect.w * rect.h);
        assert!(pixels.iter().any(|&p| p > 200), "text has ink");
        // Filling the atlas resets it instead of failing.
        for i in 0..20000 {
            assert!(atlas.get(&format!("label number {i}"), 24).is_some());
        }
    }
}
