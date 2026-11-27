//! Text with ab_glyph, blended straight into a premultiplied BGRA buffer (the shm canvas).
//! Each glyph is rasterized once per size and cached, so redrawing the HUD every frame only blends.

use std::{cell::RefCell, collections::HashMap};

use ab_glyph::{point, Font, FontVec, GlyphId, PxScale, ScaleFont};

pub struct Text {
    font: FontVec,
    cache: RefCell<HashMap<(GlyphId, u32), Bitmap>>,
}

/// Coverage of one glyph drawn at an integer pen position: pixel (x0 + i, y0 + j) relative to the pen.
struct Bitmap {
    x0: i32,
    y0: i32,
    w: usize,
    h: usize,
    cov: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

impl Text {
    pub fn load(path: &std::path::Path) -> Option<Self> {
        let data = std::fs::read(path).ok()?;
        FontVec::try_from_vec(data).ok().map(|font| Self { font, cache: RefCell::new(HashMap::new()) })
    }

    pub fn width(&self, s: &str, px: f32) -> f32 {
        let f = self.font.as_scaled(PxScale::from(px));
        let mut w = 0.0;
        let mut prev = None;
        for c in s.chars() {
            let id = f.glyph_id(c);
            if let Some(p) = prev {
                w += f.kern(p, id);
            }
            w += f.h_advance(id);
            prev = Some(id);
        }
        w
    }

    fn rasterize(&self, id: GlyphId, px: f32) -> Bitmap {
        let glyph = id.with_scale_and_position(PxScale::from(px), point(0.0, 0.0));
        let Some(outline) = self.font.outline_glyph(glyph) else {
            return Bitmap { x0: 0, y0: 0, w: 0, h: 0, cov: Vec::new() };
        };
        let b = outline.px_bounds();
        let (w, h) = (b.width() as usize, b.height() as usize);
        let mut cov = vec![0u8; w * h];
        outline.draw(|x, y, c| {
            if let Some(v) = cov.get_mut(y as usize * w + x as usize) {
                *v = (c.clamp(0.0, 1.0) * 255.0) as u8;
            }
        });
        Bitmap { x0: b.min.x as i32, y0: b.min.y as i32, w, h, cov }
    }

    /// Draw `s` with its baseline at `y`. `rgb` straight colour, `alpha` 0-1.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, buf: &mut [u8], w: u32, h: u32, s: &str, x: f32, y: f32, px: f32, rgb: [u8; 3], alpha: f32, align: Align) {
        let x = match align {
            Align::Left => x,
            Align::Center => x - self.width(s, px) / 2.0,
            Align::Right => x - self.width(s, px),
        };
        let f = self.font.as_scaled(PxScale::from(px));
        let key_px = (px * 4.0).round() as u32;
        let mut cache = self.cache.borrow_mut();
        let mut pen = x;
        let mut prev = None;
        let a = (alpha.clamp(0.0, 1.0) * 256.0) as u32;
        let (cr, cg, cb) = (rgb[0] as u32, rgb[1] as u32, rgb[2] as u32);
        for c in s.chars() {
            let id = f.glyph_id(c);
            if let Some(p) = prev {
                pen += f.kern(p, id);
            }
            let bm = cache.entry((id, key_px)).or_insert_with(|| self.rasterize(id, px));
            let (ox, oy) = (pen.round() as i32 + bm.x0, y.round() as i32 + bm.y0);
            pen += f.h_advance(id);
            prev = Some(id);
            for j in 0..bm.h {
                let py = oy + j as i32;
                if py < 0 || py >= h as i32 {
                    continue;
                }
                let row = py as usize * w as usize;
                for i in 0..bm.w {
                    let cov = bm.cov[j * bm.w + i] as u32;
                    if cov == 0 {
                        continue;
                    }
                    let pxx = ox + i as i32;
                    if pxx < 0 || pxx >= w as i32 {
                        continue;
                    }
                    let k = (cov * a) >> 8; // 0..255 effective alpha
                    let inv = 255 - k;
                    let p = &mut buf[(row + pxx as usize) * 4..][..4];
                    // premultiplied "source over"; memory order is B, G, R, A
                    p[0] = ((cb * k + p[0] as u32 * inv) / 255) as u8;
                    p[1] = ((cg * k + p[1] as u32 * inv) / 255) as u8;
                    p[2] = ((cr * k + p[2] as u32 * inv) / 255) as u8;
                    p[3] = ((255 * k + p[3] as u32 * inv) / 255) as u8;
                }
            }
        }
    }
}
