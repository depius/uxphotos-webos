//! A GLES 2 pass for fractional circle coverage and a cached SDL fallback.
use crate::{
    geometry::Rect,
    paint::Color,
    sdl::{Device, Handle},
};
use image::{Rgba, RgbaImage};
use std::ffi::c_char;

type Bind = unsafe extern "C" fn(Handle, *mut f32, *mut f32) -> i32;
type Flush = unsafe extern "C" fn(Handle) -> i32;

unsafe extern "C" {
    fn ux_circle_create(load: unsafe extern "C" fn(*const c_char) -> Handle) -> Handle;
    fn ux_circle_destroy(circle: Handle);
    fn ux_circle_draw(
        circle: Handle,
        flush: Option<Flush>,
        renderer: Handle,
        bind: Bind,
        texture: Handle,
        rect: *const f32,
        uv: *const f32,
        color: *const f32,
        stroke: f32,
    ) -> i32;
    fn ux_round_draw(
        circle: Handle,
        flush: Option<Flush>,
        renderer: Handle,
        bind: Bind,
        texture: Handle,
        rect: *const f32,
        uv: *const f32,
        color: *const f32,
        radius: f32,
    ) -> i32;
}

pub struct CirclePass {
    program: Handle,
    bind: Bind,
    flush: Option<Flush>,
}

impl CirclePass {
    pub fn new(device: &Device) -> Option<Self> {
        if device.render_name != "opengles2" {
            return None;
        }
        let pass = unsafe {
            let bind = device.optional(b"SDL_GL_BindTexture\0")?;
            let flush = device.optional(b"SDL_RenderFlush\0");
            let program = ux_circle_create(device.api.gl_proc);
            (!program.is_null()).then(|| Self {
                program,
                bind,
                flush,
            })
        };
        crate::runtime::log(
            "renderer",
            if pass.is_some() {
                "Circles use the GLES 2 analytical coverage shader"
            } else {
                "Circles use cached SDL coverage textures"
            },
        );
        pass
    }

    pub fn draw(
        &self,
        device: &Device,
        dst: Rect,
        texture: Handle,
        uv: [f32; 4],
        color: Color,
        stroke: f32,
    ) -> bool {
        let bounds = [dst.x, dst.y, dst.w, dst.h];
        let tint = color.map(|v| f32::from(v) / 255.0);
        unsafe {
            ux_circle_draw(
                self.program,
                self.flush,
                device.renderer,
                self.bind,
                texture,
                bounds.as_ptr(),
                uv.as_ptr(),
                tint.as_ptr(),
                stroke,
            ) != 0
        }
    }
    pub fn rounded(
        &self,
        device: &Device,
        dst: Rect,
        texture: Handle,
        uv: [f32; 4],
        radius: f32,
    ) -> bool {
        let bounds = [dst.x, dst.y, dst.w, dst.h];
        unsafe {
            ux_round_draw(
                self.program,
                self.flush,
                device.renderer,
                self.bind,
                texture,
                bounds.as_ptr(),
                uv.as_ptr(),
                [1.0_f32; 4].as_ptr(),
                radius,
            ) != 0
        }
    }
}

impl Drop for CirclePass {
    fn drop(&mut self) {
        unsafe {
            ux_circle_destroy(self.program);
        }
    }
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let v = ((x - a) / (b - a)).clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}

fn alpha(x: u32, y: u32, side: u32, stroke: f32) -> u8 {
    // Match the shader's 1.3 pixel transition at the intended display size.
    let radius = side as f32 * 0.5;
    let d = (x as f32 + 0.5 - radius).hypot(y as f32 + 0.5 - radius);
    let outer = 1.0 - smoothstep(radius - 0.65, radius + 0.65, d);
    let inside = if stroke > 0.0 {
        let inner = radius - stroke;
        smoothstep(inner - 0.65, inner + 0.65, d)
    } else {
        1.0
    };
    (255.0 * outer * inside).round() as u8
}

pub fn mask(side: u32, stroke: f32) -> RgbaImage {
    RgbaImage::from_fn(side, side, |x, y| {
        Rgba([255, 255, 255, alpha(x, y, side, stroke)])
    })
}

pub fn portrait(image: &RgbaImage, side: u32) -> RgbaImage {
    let square = image.width().min(image.height());
    let crop = image::imageops::crop_imm(
        image,
        (image.width() - square) / 2,
        (image.height() - square) / 2,
        square,
        square,
    );
    let mut image = image::imageops::resize(
        &crop.to_image(),
        side,
        side,
        image::imageops::FilterType::Triangle,
    );
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        pixel.0[3] = (u16::from(pixel.0[3]) * u16::from(alpha(x, y, side, 0.0)) / 255) as u8;
    }
    image
}

#[cfg(test)]
#[test]
fn circular_coverage_softens_edges_and_preserves_center_color() {
    for size in [58, 156, 204] {
        let ring = mask(size, 3.0);
        assert!(ring.pixels().any(|pixel| (1..=254).contains(&pixel[3])));
        assert_eq!(ring.get_pixel(size / 2, size / 2)[3], 0);
        let source = RgbaImage::from_pixel(size, size, Rgba([220, 150, 45, 255]));
        let crop = portrait(&source, size);
        assert_eq!(
            *crop.get_pixel(size / 2, size / 2),
            Rgba([220, 150, 45, 255])
        );
        for pixel in crop.pixels() {
            assert_eq!(pixel.0[..3], [220, 150, 45]);
        }
    }
}
