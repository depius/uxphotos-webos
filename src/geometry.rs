// SPDX-License-Identifier: GPL-3.0-or-later
// Rectangle geometry adapted from PlxNative's gfx/geom.rs.
// Copyright (c) 2026 Gleb Linnik and contributors.
use crate::sdl::Box2;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub const FULL: Self = Self::new(0.0, 0.0, 1920.0, 1080.0);
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn cx(self) -> f32 {
        self.x + self.w * 0.5
    }
    pub fn cy(self) -> f32 {
        self.y + self.h * 0.5
    }
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn scaled(self, scale: f32) -> Self {
        let (w, h) = (self.w * scale, self.h * scale);
        Self::new(
            self.x - (w - self.w) * 0.5,
            self.y - (h - self.h) * 0.5,
            w,
            h,
        )
    }
    pub fn inset(self, d: f32) -> Self {
        Self::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
    pub fn aspect(self, width: f32, height: f32, fill: bool) -> Self {
        if width <= 0.0 || height <= 0.0 {
            return self;
        }
        let (sx, sy) = (self.w / width, self.h / height);
        let scale = if fill { sx.max(sy) } else { sx.min(sy) };
        let (w, h) = (width * scale, height * scale);
        Self::new(
            self.x + (self.w - w) * 0.5,
            self.y + (self.h - h) * 0.5,
            w,
            h,
        )
    }
    pub fn src_cover(self, width: i32, height: i32, portrait: bool) -> Box2 {
        let target = self.w / self.h;
        let (w, h) = (width as f32, height as f32);
        let crop_w = w.min(h * target);
        let crop_h = h.min(w / target);
        Box2 {
            x: ((w - crop_w) * 0.5).round() as i32,
            y: ((h - crop_h) * if portrait { 0.2 } else { 0.5 }).round() as i32,
            w: (crop_w.round() as i32).clamp(1, width),
            h: (crop_h.round() as i32).clamp(1, height),
        }
    }
}
impl From<Rect> for Box2 {
    fn from(rect: Rect) -> Self {
        Self {
            x: rect.x.round() as i32,
            y: rect.y.round() as i32,
            w: rect.w.round() as i32,
            h: rect.h.round() as i32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fits_portrait_without_stretch() {
        let fit = Rect::FULL.aspect(3024.0, 4032.0, false);
        assert_eq!(fit.h, 1080.0);
        assert_eq!(fit.w, 810.0);
        assert_eq!(fit.cx(), 960.0);
    }
}
