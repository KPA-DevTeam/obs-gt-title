use tiny_skia::{BlendMode, Pixmap, PixmapPaint, Transform};

use crate::model::{Blend, DrawSprite, Raster};

pub fn flatten_png(width: u32, height: u32, rasters: &[Raster], sprites: &[DrawSprite]) -> Vec<u8> {
    let mut canvas = Pixmap::new(width.max(1), height.max(1)).expect("canvas");
    for sprite in sprites {
        let Some(raster) = rasters.iter().find(|raster| raster.id == sprite.raster_id) else {
            continue;
        };
        let sub_w = sprite.src_w.min(raster.width.saturating_sub(sprite.src_x));
        let sub_h = sprite.src_h.min(raster.height.saturating_sub(sprite.src_y));
        if sub_w == 0 || sub_h == 0 {
            continue;
        }
        let Some(mut source) = Pixmap::new(sub_w, sub_h) else {
            continue;
        };
        let mask_raster = sprite
            .mask_raster_id
            .as_deref()
            .and_then(|id| rasters.iter().find(|r| r.id == id));
        let opacity = sprite.opacity.clamp(0.0, 1.0);
        let base_x = sprite.x.round() as i32;
        let base_y = sprite.y.round() as i32;
        let dst = source.data_mut();
        for y in 0..sub_h {
            for x in 0..sub_w {
                let canvas_x = (base_x + x as i32) as f32;
                let canvas_y = (base_y + y as i32) as f32;
                if let Some(clip) = sprite.clip_rect
                    && (canvas_x < clip.x
                        || canvas_y < clip.y
                        || canvas_x >= clip.x + clip.w
                        || canvas_y >= clip.y + clip.h)
                {
                    continue;
                }
                let mask_alpha = if let Some(mask) = mask_raster {
                    let mx = (canvas_x - sprite.mask_x).round() as i32;
                    let my = (canvas_y - sprite.mask_y).round() as i32;
                    if mx >= 0 && my >= 0 && (mx as u32) < mask.width && (my as u32) < mask.height {
                        mask.rgba[((my as u32 * mask.width + mx as u32) * 4 + 3) as usize] as f32
                            / 255.0
                    } else {
                        0.0
                    }
                } else {
                    1.0
                };
                let factor = opacity * mask_alpha;
                if factor <= 0.0 {
                    continue;
                }
                let src_idx =
                    (((sprite.src_y + y) * raster.width + (sprite.src_x + x)) * 4) as usize;
                let dst_idx = ((y * sub_w + x) * 4) as usize;
                if factor >= 0.999 {
                    dst[dst_idx..dst_idx + 4].copy_from_slice(&raster.rgba[src_idx..src_idx + 4]);
                } else {
                    for channel in 0..4 {
                        dst[dst_idx + channel] =
                            (raster.rgba[src_idx + channel] as f32 * factor).round() as u8;
                    }
                }
            }
        }
        let blend_mode = match sprite.blend {
            Blend::Additive => BlendMode::Plus,
            Blend::Replace => BlendMode::Source,
            Blend::Normal => BlendMode::SourceOver,
        };
        let paint = PixmapPaint {
            blend_mode,
            ..PixmapPaint::default()
        };
        canvas.draw_pixmap(
            base_x,
            base_y,
            source.as_ref(),
            &paint,
            Transform::identity(),
            None,
        );
    }
    canvas.encode_png().unwrap_or_default()
}
