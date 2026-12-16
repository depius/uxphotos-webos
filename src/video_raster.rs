use crate::{
    geometry::Rect,
    sdl::{Device, Handle},
};
use std::{
    ffi::c_char,
    ptr::null,
    sync::atomic::{AtomicBool, Ordering},
};

static PLANAR: AtomicBool = AtomicBool::new(false);

pub fn planar_enabled() -> bool {
    PLANAR.load(Ordering::Relaxed)
}
pub fn enable_planar(active: bool) {
    PLANAR.store(active, Ordering::Relaxed);
}

pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub layout: i32,
    pub flags: i32,
    pub pixels: Vec<u8>,
}

pub fn plane_sizes(width: u32, height: u32, layout: i32) -> [(usize, usize); 3] {
    let w = if layout == 3 {
        width
    } else {
        width.div_ceil(2)
    } as usize;
    let h = if layout == 1 {
        height.div_ceil(2)
    } else {
        height
    } as usize;
    [(width as usize, height as usize), (w, h), (w, h)]
}

impl Raster {
    #[cfg(not(all(target_os = "linux", target_arch = "arm")))]
    pub fn from_image(image: image::RgbaImage) -> Self {
        Self {
            width: image.width(),
            height: image.height(),
            layout: 0,
            flags: 0,
            pixels: image.into_raw(),
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn planes(&self) -> [*const u8; 3] {
        let [(w, h), (cw, ch), _] = plane_sizes(self.width, self.height, self.layout);
        [
            self.pixels.as_ptr(),
            self.pixels[w * h..].as_ptr(),
            self.pixels[w * h + cw * ch..].as_ptr(),
        ]
    }

    pub fn into_rgba(self) -> Option<Vec<u8>> {
        if self.layout == 0 {
            return Some(self.pixels);
        }
        let size = self.width as usize * self.height as usize * 4;
        let mut output = vec![0; size + 64];
        let ok = unsafe {
            ux_ff_planar_rgba(
                self.layout,
                self.flags,
                self.width as i32,
                self.height as i32,
                self.planes().as_ptr(),
                output.as_mut_ptr(),
            )
        };
        output.truncate(size);
        (ok != 0).then_some(output)
    }
}

type Flush = unsafe extern "C" fn(Handle) -> i32;

unsafe extern "C" {
    fn ux_ff_planar_rgba(
        layout: i32,
        flags: i32,
        width: i32,
        height: i32,
        planes: *const *const u8,
        output: *mut u8,
    ) -> i32;
    fn ux_yuv_create(load: unsafe extern "C" fn(*const c_char) -> Handle) -> Handle;
    fn ux_yuv_clear(pass: Handle);
    fn ux_yuv_destroy(pass: Handle);
    fn ux_yuv_draw(
        pass: Handle,
        flush: Option<Flush>,
        renderer: Handle,
        planes: *const *const u8,
        w: i32,
        h: i32,
        layout: i32,
        flags: i32,
        area: *const f32,
        turns: i32,
        mirrored: i32,
    ) -> i32;
}

pub struct GlesVideo {
    pass: Handle,
    flush: Option<Flush>,
    frame: Option<(u32, u32, i32, i32)>,
}

impl GlesVideo {
    pub fn new(device: &Device) -> Option<Self> {
        if device.render_name != "opengles2"
            || cfg!(feature = "engineering") && std::env::var_os("UXPHOTOS_CPU_RGBA").is_some()
        {
            return None;
        }
        unsafe {
            let pass = ux_yuv_create(device.api.gl_proc);
            (!pass.is_null()).then(|| Self {
                pass,
                flush: device.optional(b"SDL_RenderFlush\0"),
                frame: None,
            })
        }
    }

    pub fn draw(
        &mut self,
        device: &Device,
        frame: Option<&Raster>,
        turns: u8,
        mirrored: bool,
    ) -> bool {
        let Some((w, h, layout, flags)) = frame
            .map(|f| (f.width, f.height, f.layout, f.flags))
            .or(self.frame)
        else {
            return true;
        };
        let Rect { x, y, w: rw, h: rh } =
            crate::paint::video_destination(w as f32, h as f32, turns);
        let planes = frame.map(Raster::planes);
        let ok = unsafe {
            ux_yuv_draw(
                self.pass,
                self.flush,
                device.renderer,
                planes.as_ref().map_or(null(), |p| p.as_ptr()),
                w as i32,
                h as i32,
                layout,
                flags,
                [x, y, rw, rh].as_ptr(),
                i32::from(turns),
                i32::from(mirrored),
            ) != 0
        };
        self.frame = ok.then_some((w, h, layout, flags));
        ok
    }

    pub fn clear(&mut self) {
        self.frame = None;
        unsafe { ux_yuv_clear(self.pass) };
    }
}

impl Drop for GlesVideo {
    fn drop(&mut self) {
        unsafe { ux_yuv_destroy(self.pass) };
    }
}
