use crate::{
    appearance::{self, Accent, Appearance, Background, Glass, Palette, Theme},
    geometry::Rect,
    model::ImageKey,
    sdl::{Box2, Device, Handle, RGBA32},
};
use ab_glyph::{point, Font, FontRef, ScaleFont};
use image::RgbaImage;
use std::path::Path;
use std::ptr::null;
#[cfg(not(feature = "media-test"))]
use std::sync::OnceLock;
use std::time::Instant;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

pub type Color = [u8; 4];
pub const BLACK: Color = [0, 0, 0, 255];

const ATLAS_SIZE: i32 = if cfg!(feature = "media-test") {
    512
} else {
    1024
};

#[derive(Clone, Copy)]
struct Glyph {
    region: Box2,
    left: f32,
    top: f32,
}

struct FontAtlas {
    font: FontRef<'static>,
    texture: Handle,
    glyphs: HashMap<(Face, u16, u16), Glyph>,
    x: i32,
    y: i32,
    row: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Face {
    Main,
    #[cfg(not(feature = "media-test"))]
    Alphabet,
    #[cfg(not(feature = "media-test"))]
    HanSc,
}

#[cfg(not(feature = "media-test"))]
impl Face {
    fn fallback(self) -> &'static FontRef<'static> {
        static ALPHABET: OnceLock<FontRef<'static>> = OnceLock::new();
        static SC: OnceLock<FontRef<'static>> = OnceLock::new();
        let (cell, bytes) = match self {
            Self::Alphabet => (
                &ALPHABET,
                include_bytes!("../assets/fonts/UxPhotos-Alphabet.ttf").as_slice(),
            ),
            Self::HanSc => (
                &SC,
                include_bytes!("../assets/fonts/UxPhotos-Han-SC.ttf").as_slice(),
            ),
            Self::Main => unreachable!(),
        };
        cell.get_or_init(|| FontRef::try_from_slice(bytes).expect("bundled fallback font"))
    }
}

impl FontAtlas {
    fn new(device: &Device) -> Result<Self, String> {
        let font = FontRef::try_from_slice(include_bytes!("../assets/fonts/DM-Sans.ttf"))
            .map_err(|_| "Font could not be opened")?;
        let blank = vec![0u8; (ATLAS_SIZE * ATLAS_SIZE * 4) as usize];
        let texture = upload(device, ATLAS_SIZE, ATLAS_SIZE, &blank)?;
        Ok(Self {
            font,
            texture,
            glyphs: HashMap::new(),
            x: 2,
            y: 2,
            row: 0,
        })
    }

    fn font(&self, face: Face) -> &FontRef<'static> {
        match face {
            Face::Main => &self.font,
            #[cfg(not(feature = "media-test"))]
            fallback => fallback.fallback(),
        }
    }

    fn select(&self, c: char) -> (Face, ab_glyph::GlyphId) {
        let id = self.font.glyph_id(c);
        if id.0 != 0 {
            return (Face::Main, id);
        }
        #[cfg(not(feature = "media-test"))]
        for face in match c {
            '\u{3000}'..='\u{33ff}'
            | '\u{3400}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}'
            | '\u{ff00}'..='\u{ffef}' => [Face::HanSc, Face::Alphabet],
            _ => [Face::Alphabet, Face::Main],
        } {
            if face == Face::Main {
                break;
            }
            let id = self.font(face).glyph_id(c);
            if id.0 != 0 {
                return (face, id);
            }
        }
        (Face::Main, self.font.glyph_id('?'))
    }

    fn glyph(
        &mut self,
        device: &Device,
        face: Face,
        id: ab_glyph::GlyphId,
        size: u16,
    ) -> Option<Glyph> {
        if let Some(glyph) = self.glyphs.get(&(face, size, id.0)) {
            return Some(*glyph);
        }
        let outline = self
            .font(face)
            .outline_glyph(id.with_scale_and_position(size as f32, point(0.0, 0.0)))?;
        let bounds = outline.px_bounds();
        let (w, h) = (bounds.width() as i32, bounds.height() as i32);
        if w == 0 || h == 0 || w + 4 >= ATLAS_SIZE || h + 4 >= ATLAS_SIZE {
            return None;
        }
        if self.x + w + 2 >= ATLAS_SIZE {
            self.x = 2;
            self.y += self.row + 4;
            self.row = 0;
        }
        if self.y + h + 2 >= ATLAS_SIZE {
            self.glyphs.clear();
            self.x = 2;
            self.y = 2;
            self.row = 0;
        }
        let mut pixels = vec![0; ((w + 2) * (h + 2) * 4) as usize];
        outline.draw(|x, y, coverage| {
            let i = ((x + 1 + (y + 1) * (w as u32 + 2)) * 4) as usize;
            pixels[i..i + 4].copy_from_slice(&[255, 255, 255, (coverage * 255.0) as u8]);
        });
        let region = Box2 {
            x: self.x,
            y: self.y,
            w,
            h,
        };
        let padded = Box2 {
            x: self.x - 1,
            y: self.y - 1,
            w: w + 2,
            h: h + 2,
        };
        unsafe {
            if (device.api.update_texture)(
                self.texture,
                &padded,
                pixels.as_ptr().cast(),
                (w + 2) * 4,
            ) != 0
            {
                return None;
            }
        }
        self.x += w + 4;
        self.row = self.row.max(h);
        let glyph = Glyph {
            region,
            left: bounds.min.x,
            top: bounds.min.y,
        };
        self.glyphs.insert((face, size, id.0), glyph);
        Some(glyph)
    }

    fn width(&self, text: &str, size: u16) -> f32 {
        let mut previous = None;
        text.chars()
            .map(|c| {
                let (face, id) = self.select(c);
                let scaled = self.font(face).as_scaled(size as f32);
                let w = previous
                    .filter(|(f, _)| *f == face)
                    .map_or(0.0, |(_, p)| scaled.kern(p, id))
                    + scaled.h_advance(id);
                previous = Some((face, id));
                w
            })
            .sum()
    }
}

pub fn video_destination(width: f32, height: f32, turns: u8) -> Rect {
    if turns % 2 == 0 {
        return Rect::FULL.aspect(width, height, false);
    }
    let fit = Rect::FULL.aspect(height, width, false);
    Rect::new(fit.cx() - fit.h / 2., fit.cy() - fit.w / 2., fit.h, fit.w)
}

#[test]
fn video_rotation_fits_the_whole_transformed_image() {
    for (w, h) in [(1920., 1080.), (1080., 1920.)] {
        for turns in 0..4 {
            let r = video_destination(w, h, turns);
            assert!((r.w / r.h - w / h).abs() < 0.001);
            assert!((r.cx() - 960.).abs() < 0.01 && (r.cy() - 540.).abs() < 0.01);
            let (vw, vh) = if turns % 2 == 0 {
                (r.w, r.h)
            } else {
                (r.h, r.w)
            };
            assert!(vw <= 1920.01 && vh <= 1080.01);
        }
    }
}

struct Texture {
    handle: Handle,
    circle: Option<Handle>,
    size: (i32, i32),
    bytes: usize,
    stamp: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ImageVertex {
    position: [f32; 2],
    color: Color,
    uv: [f32; 2],
}

type ImageGeometry =
    unsafe extern "C" fn(Handle, Handle, *const ImageVertex, i32, *const i32, i32) -> i32;

pub struct Painter {
    pub device: Device,
    atlas: FontAtlas,
    textures: HashMap<ImageKey, Texture>,
    bytes: usize,
    counter: u64,
    gradients: [Handle; 2],
    logo: Option<(Accent, Handle)>,
    donation: Option<Handle>,
    interface_icons: Cell<Option<Handle>>,
    donation_marks: [Option<(Handle, f32, f32)>; 2],
    donation_tile: Option<(Handle, i32, i32)>,
    ambient: Option<(Theme, Option<Handle>)>,
    ambient_worker: Option<std::sync::mpsc::Receiver<(Theme, RgbaImage)>>,
    theme: Theme,
    glass: Glass,
    treatment: Appearance,
    immersive: bool,
    auto_reduced: bool,
    draws: Cell<u32>,
    rounded_masks: RefCell<HashMap<i32, Handle>>,
    frosted_preview: Option<((Glass, u8), Handle)>,
    video: Option<(Handle, i32, i32)>,
    yuv: Option<crate::video_raster::GlesVideo>,
    video_path: Option<bool>,
    circles: Option<crate::circle::CirclePass>,
    image_geometry: Option<ImageGeometry>,
    circle_shapes: HashMap<(u32, u32), Handle>,
    world: Option<Handle>,
    map_tiles: HashMap<crate::tiles::Tile, Texture>,
    pub last_upload_ms: f64,
    pub video_upload_us: u64,
    pub photo_source: Option<(u32, u32)>,
    pub photo_texture: Option<(i32, i32)>,
}

impl Painter {
    pub fn new(device: Device) -> Result<Self, String> {
        let auto_reduced = crate::sdl::TV
            && crate::platform::environment()
                .release
                .as_deref()
                .and_then(|version| version.split('.').next())
                .and_then(|part| part.parse::<u32>().ok())
                .is_none_or(|major| major < 5);
        let shader_start = Instant::now();
        let circles = crate::circle::CirclePass::new(&device);
        let yuv = crate::video_raster::GlesVideo::new(&device);
        crate::runtime::phase("GLES circle and video shaders", shader_start);
        crate::runtime::memory_snapshot("post shader initialization", 0);
        crate::video_raster::enable_planar(yuv.is_some());
        let image_geometry = unsafe { device.optional(b"SDL_RenderGeometry\0") };
        let font_start = Instant::now();
        let atlas = FontAtlas::new(&device)?;
        crate::runtime::phase("Font and glyph atlas allocation", font_start);
        crate::runtime::memory_snapshot("post font atlas", (ATLAS_SIZE * ATLAS_SIZE * 4) as usize);
        let gradient = |c: Color| {
            let mut data = Vec::new();
            for i in 0..256 {
                let alpha = ((255 - i) as f32 / 255.0).powf(1.55) * 255.0;
                data.extend_from_slice(&[c[0], c[1], c[2], alpha as u8]);
            }
            upload(&device, 256, 1, &data)
        };
        let gradients = [
            gradient(appearance::DARK.bg)?,
            gradient(appearance::LIGHT.bg)?,
        ];
        let logo = if cfg!(feature = "media-test") {
            None
        } else {
            image::load_from_memory(include_bytes!("../packaging/webos/largeIcon.png"))
                .ok()
                .map(|image| image.into_rgba8())
                .and_then(|image| {
                    upload(
                        &device,
                        image.width() as i32,
                        image.height() as i32,
                        image.as_raw(),
                    )
                    .ok()
                })
        };
        Ok(Self {
            device,
            atlas,
            textures: HashMap::new(),
            bytes: 0,
            counter: 0,
            gradients,
            logo: logo.map(|handle| (Accent::default(), handle)),
            donation: None,
            interface_icons: Cell::new(None),
            donation_marks: [None; 2],
            donation_tile: None,
            ambient: None,
            ambient_worker: None,
            theme: Theme::Dark,
            glass: Glass::Reduced,
            treatment: Appearance::default(),
            immersive: false,
            auto_reduced,
            draws: Cell::new(0),
            rounded_masks: RefCell::new(HashMap::new()),
            frosted_preview: None,
            video: None,
            yuv,
            video_path: None,
            circles,
            image_geometry,
            circle_shapes: HashMap::new(),
            world: None,
            map_tiles: HashMap::new(),
            last_upload_ms: 0.0,
            video_upload_us: 0,
            photo_source: None,
            photo_texture: None,
        })
    }

    pub fn palette(&self) -> Palette {
        Palette {
            accent: self.treatment.accent.color(self.theme),
            ..appearance::palette(self.theme)
        }
    }

    pub fn use_appearance(
        &mut self,
        theme: Theme,
        treatment: Appearance,
        immersive: bool,
        pressure: bool,
    ) {
        if pressure {
            self.auto_reduced = true;
        }
        let glass = match treatment.glass {
            Glass::Auto if self.auto_reduced || self.device.render_name == "software" => {
                Glass::Reduced
            }
            Glass::Auto => Glass::Full,
            quality => quality,
        };
        if self.theme != theme
            || self.glass != glass
            || self.treatment.background != treatment.background
            || self.treatment.opacity != treatment.opacity
            || self.treatment.blur != treatment.blur
        {
            crate::runtime::log(
                "appearance",
                &format!(
                    "theme={theme:?} glass={glass:?} background={:?} opacity={} blur={} renderer={}",
                    treatment.background, treatment.opacity, treatment.blur, self.device.render_name
                ),
            );
        }
        self.theme = theme;
        self.glass = glass;
        self.treatment = treatment;
        self.immersive = immersive;
    }

    pub fn draw_calls(&self) -> u32 {
        self.draws.get()
    }

    pub fn appearance_preview(&mut self, rect: Rect) {
        let key = (self.glass, self.treatment.blur);
        if self.frosted_preview.is_none_or(|(known, _)| known != key) {
            if let Some((_, old)) = self.frosted_preview.take() {
                unsafe { (self.device.api.destroy_texture)(old) };
            }
            if let Ok(photo) = image::load_from_memory(include_bytes!("../assets/demo/1.jpg")) {
                let sample = photo.thumbnail_exact(160, 90).to_rgba8();
                if let Ok(texture) = self.frost_texture(&sample) {
                    self.frosted_preview = Some((key, texture));
                }
            }
        }
        if let Some((_, texture)) = self.frosted_preview {
            self.copy_raw(texture, None, rect, 0.);
        }
        self.glass(rect.inset(16.), appearance::RADIUS_PANEL);
    }

    fn frost_texture(&self, photo: &RgbaImage) -> Result<Handle, String> {
        let mut sample = if self.glass == Glass::Reduced {
            image::imageops::resize(photo, 80, 45, image::imageops::FilterType::Triangle)
        } else {
            photo.clone()
        };
        if self.glass != Glass::Off && self.treatment.blur > 0 {
            let factor = sample.width() as f32 / 160.;
            sample = image::imageops::blur(&sample, factor * self.treatment.blur as f32 * 0.12);
        }
        upload(
            &self.device,
            sample.width() as i32,
            sample.height() as i32,
            sample.as_raw(),
        )
    }

    pub fn backdrop(&mut self) {
        let key = self.theme;
        if self.treatment.background == Background::Solid {
            return;
        }
        if self.ambient.is_none_or(|(known, _)| known != key) {
            if let Some((_, Some(old))) = self.ambient.take() {
                unsafe { (self.device.api.destroy_texture)(old) };
            }
            let (w, h) = (appearance::AMBIENT_WIDTH, appearance::AMBIENT_HEIGHT);
            if crate::sdl::TV {
                if self.ambient_worker.is_none() {
                    let palette = self.palette();
                    let (send, receive) = std::sync::mpsc::sync_channel(1);
                    if std::thread::Builder::new()
                        .name("uxphotos-backdrop".into())
                        .spawn(move || {
                            let start = Instant::now();
                            crate::runtime::memory_snapshot("before ambient worker", 0);
                            let pixels = appearance::ambient(palette, w, h);
                            crate::runtime::phase("Backdrop CPU preparation", start);
                            crate::runtime::memory_snapshot(
                                "ambient CPU buffer ready",
                                pixels.as_raw().len(),
                            );
                            let _ = send.send((key, pixels));
                        })
                        .is_ok()
                    {
                        self.ambient_worker = Some(receive);
                    } else {
                        self.ambient = Some((key, None));
                    }
                }
            } else {
                self.upload_backdrop(key, appearance::ambient(self.palette(), w, h));
            }
        }
        if let Some((_, Some(texture))) = self.ambient {
            self.copy_raw(texture, None, Rect::FULL, 0.0);
        }
    }

    fn upload_backdrop(&mut self, theme: Theme, pixels: RgbaImage) {
        let start = Instant::now();
        let texture = upload(
            &self.device,
            pixels.width() as i32,
            pixels.height() as i32,
            pixels.as_raw(),
        )
        .ok();
        if let Some(texture) = texture {
            unsafe { (self.device.api.blend)(texture, 0) };
        }
        self.ambient = Some((theme, texture));
        crate::runtime::phase("Backdrop texture upload", start);
        let bytes = pixels.as_raw().len();
        drop(pixels);
        crate::runtime::memory_snapshot("ambient texture installed", texture.map_or(0, |_| bytes));
    }

    pub fn poll_backdrop(&mut self) -> bool {
        let Some(worker) = &self.ambient_worker else {
            return false;
        };
        match worker.try_recv() {
            Ok((theme, pixels)) => {
                self.ambient_worker = None;
                if theme == self.theme {
                    self.upload_backdrop(theme, pixels);
                }
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.ambient_worker = None;
                false
            }
        }
    }

    pub fn brand_mark(&mut self, rect: Rect) {
        let accent = self.treatment.accent;
        if self.logo.is_some_and(|(loaded, _)| loaded != accent) {
            if let Ok(image) =
                image::load_from_memory(include_bytes!("../packaging/webos/largeIcon.png"))
            {
                let mut image = image.into_rgba8();
                let original = Accent::Amber.color(Theme::Dark);
                let tinted = accent.color(Theme::Dark);
                for (x, y, pixel) in image.enumerate_pixels_mut() {
                    if x >= 134 && y < 123 && pixel[0] > 170 && pixel[1] > 95 && pixel[2] < 145 {
                        let intensity = (y as f32 - 8.).clamp(0., 112.) / 112.;
                        for k in 0..3 {
                            let change =
                                (f32::from(tinted[k]) - f32::from(original[k])) * intensity;
                            pixel[k] = (f32::from(pixel[k]) + change).clamp(0., 255.) as u8;
                        }
                    }
                }
                if let Ok(texture) = upload(&self.device, 256, 256, image.as_raw()) {
                    if let Some((_, old)) = self.logo.replace((accent, texture)) {
                        unsafe { (self.device.api.destroy_texture)(old) };
                    }
                }
            }
        }
        if let Some((_, texture)) = self.logo {
            self.copy_raw(texture, None, rect, 0.0);
        }
    }

    pub fn interface_icon(&self, slot: usize, rect: Rect, color: Color) {
        if self.interface_icons.get().is_none() {
            let png = include_bytes!("../assets/brand/sidebar-icons.png");
            self.interface_icons
                .set(image::load_from_memory(png).ok().and_then(|image| {
                    let pixels = image.into_rgba8();
                    upload(
                        &self.device,
                        pixels.width() as i32,
                        pixels.height() as i32,
                        pixels.as_raw(),
                    )
                    .ok()
                }));
        }
        if let Some(texture) = self.interface_icons.get() {
            unsafe {
                (self.device.api.tint)(texture, color[0], color[1], color[2]);
                (self.device.api.alpha)(texture, color[3]);
            }
            self.copy_raw(
                texture,
                Some(Box2 {
                    x: slot as i32 * 48,
                    y: 0,
                    w: 48,
                    h: 48,
                }),
                rect,
                0.,
            );
        }
    }

    pub fn donation_mark(&mut self, area: Rect) {
        let slot = usize::from(self.theme == Theme::Light);
        let png = if slot == 1 {
            include_bytes!("../assets/brand/buy-me-a-coffee-cup-light.png").as_slice()
        } else {
            include_bytes!("../assets/brand/buy-me-a-coffee-cup-dark.png").as_slice()
        };
        let mark = &mut self.donation_marks[slot];
        if mark.is_none() {
            *mark = image::load_from_memory(png).ok().and_then(|image| {
                let image = image.into_rgba8();
                let (w, h) = image.dimensions();
                upload(&self.device, w as i32, h as i32, image.as_raw())
                    .ok()
                    .map(|texture| (texture, w as f32, h as f32))
            });
        }
        if let Some((texture, w, h)) = *mark {
            self.copy_raw(texture, None, area.aspect(w, h, false), 0.);
        }
    }

    pub fn donation_tile(&mut self, area: Rect, radius: i32) {
        if self.donation_tile.is_none() {
            self.donation_tile =
                image::load_from_memory(include_bytes!("../assets/brand/buy-me-a-coffee-home.jpg"))
                    .ok()
                    .and_then(|image| {
                        let rgba = image.into_rgba8();
                        let (w, h) = (rgba.width() as i32, rgba.height() as i32);
                        upload(&self.device, w, h, rgba.as_raw())
                            .ok()
                            .map(|texture| (texture, w, h))
                    });
        }
        if let Some((texture, w, h)) = self.donation_tile {
            let dst = area.aspect(w as f32, h as f32, false);
            self.draw_rounded_crop(texture, w, h, Box2 { x: 0, y: 0, w, h }, dst, radius);
        }
    }

    pub fn donation_qr(&mut self, area: Rect) {
        if self.donation.is_none() {
            self.donation =
                image::load_from_memory(include_bytes!("../assets/brand/donation-qr.png"))
                    .ok()
                    .and_then(|image| {
                        let image = image.into_rgba8();
                        upload(
                            &self.device,
                            image.width() as i32,
                            image.height() as i32,
                            image.as_raw(),
                        )
                        .ok()
                    });
        }
        if let Some(texture) = self.donation {
            self.copy_raw(texture, None, area, 0.);
        }
    }

    pub fn glass(&self, rect: Rect, radius: i32) {
        let palette = self.palette();
        if self.glass == Glass::Off {
            self.rounded(rect, radius, palette.panel);
            return;
        }
        if self.glass == Glass::Full {
            let mut wide = palette.shadow;
            wide[3] /= 3;
            self.rounded(
                Rect::new(rect.x - 3., rect.y + 3., rect.w + 6., rect.h + 4.),
                radius + 2,
                wide,
            );
        }
        self.rounded(
            Rect::new(rect.x, rect.y + 4., rect.w, rect.h),
            radius,
            palette.shadow,
        );
        let mut rim = palette.edge;
        rim[3] = 132;
        self.rounded(rect, radius, rim);
        let mut tint = if self.glass == Glass::Full {
            palette.glass
        } else {
            palette.glass_reduced
        };
        tint[3] = if self.immersive {
            tint[3]
        } else {
            ((u16::from(self.treatment.opacity) * 255 + 50) / 100) as u8
        };
        self.rounded(rect.inset(1.), radius - 1, tint);
    }

    pub fn focus_ring(&self, rect: Rect, radius: i32, inner: Color) {
        let ring = self.palette().accent;
        self.rounded(rect, radius, ring);
        self.rounded(
            rect.inset(appearance::FOCUS),
            radius - appearance::FOCUS as i32,
            inner,
        );
    }
    pub fn texture_count(&self) -> usize {
        self.textures.len()
    }
    pub fn texture_bytes(&self) -> usize {
        self.bytes
    }

    pub fn begin(&mut self, clear: Color) {
        self.draws.set(0);
        self.device.clip(None);
        self.color(clear);
        unsafe {
            (self.device.api.clear)(self.device.renderer);
        }
    }

    pub fn present(&mut self) {
        unsafe {
            (self.device.api.present)(self.device.renderer);
        }
    }

    pub fn screenshot(&mut self, path: &Path) -> Result<(), String> {
        let (w, h) = self.device.output();
        if w < 1 || h < 1 || w > 4096 || h > 4096 {
            return Err("Invalid capture output dimensions".into());
        }
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        unsafe {
            if (self.device.api.read)(
                self.device.renderer,
                null(),
                RGBA32,
                pixels.as_mut_ptr().cast(),
                w * 4,
            ) != 0
            {
                return Err(self.device.last_error());
            }
        }
        for p in pixels.chunks_exact_mut(4) {
            p[3] = 255;
        }
        image::save_buffer(path, &pixels, w as u32, h as u32, image::ColorType::Rgba8)
            .map_err(|error| error.to_string())
    }

    pub fn color(&self, [r, g, b, a]: Color) {
        unsafe {
            (self.device.api.color)(self.device.renderer, r, g, b, a);
        }
    }

    pub fn rect(&self, rect: Rect, color: Color) {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        self.draws.set(self.draws.get() + 1);
        self.color(color);
        unsafe {
            (self.device.api.fill)(self.device.renderer, &rect.into());
        }
    }

    pub fn line(&self, start: (f32, f32), end: (f32, f32), color: Color) {
        self.draws.set(self.draws.get() + 1);
        self.color(color);
        unsafe {
            (self.device.api.line)(
                self.device.renderer,
                start.0.round() as i32,
                start.1.round() as i32,
                end.0.round() as i32,
                end.1.round() as i32,
            );
        }
    }

    pub fn rounded(&self, rect: Rect, rad: i32, color: Color) {
        // Snap the outer SDL box before splitting it into caps and corner textures.
        // Rounding the cap width and corner origins separately can leave a one-pixel gap.
        let Box2 { x, y, w, h } = rect.into();
        let rect = Rect::new(x as f32, y as f32, w as f32, h as f32);
        let rad = rad.min(w.min(h) / 2);
        if rad <= 0 {
            self.rect(rect, color);
            return;
        }
        let cached = self.rounded_masks.borrow().get(&rad).copied();
        let mask = cached.or_else(|| {
            if rad > 64 || self.rounded_masks.borrow().len() >= 24 {
                return None;
            }
            let side = rad * 2;
            let pixels = RgbaImage::from_fn(side as u32, side as u32, |x, y| {
                let d = (x as f32 + 0.5 - rad as f32).hypot(y as f32 + 0.5 - rad as f32);
                image::Rgba([
                    255,
                    255,
                    255,
                    ((rad as f32 + 0.65 - d) / 1.3)
                        .clamp(0., 1.)
                        .mul_add(255., 0.) as u8,
                ])
            });
            let handle = upload(&self.device, side, side, pixels.as_raw()).ok()?;
            self.rounded_masks.borrow_mut().insert(rad, handle);
            Some(handle)
        });
        self.rect(
            Rect::new(
                rect.x,
                rect.y + rad as f32,
                rect.w,
                rect.h - 2.0 * rad as f32,
            ),
            color,
        );
        if let Some(mask) = mask {
            let [r, g, b, a] = color;
            unsafe {
                (self.device.api.tint)(mask, r, g, b);
                (self.device.api.alpha)(mask, a);
            }
            let size = rad as f32;
            for (row, y) in [rect.y, rect.y + rect.h - size].into_iter().enumerate() {
                self.rect(Rect::new(rect.x + size, y, rect.w - 2. * size, size), color);
                for (col, x) in [rect.x, rect.x + rect.w - size].into_iter().enumerate() {
                    self.copy_raw(
                        mask,
                        Some(Box2 {
                            x: col as i32 * rad,
                            y: row as i32 * rad,
                            w: rad,
                            h: rad,
                        }),
                        Rect::new(x, y, size, size),
                        0.,
                    );
                }
            }
            return;
        }
        for line in 0..rad {
            let d = (rad - line) as f32 - 0.5;
            let x = rad as f32 - ((rad * rad) as f32 - d * d).sqrt();
            let top = rect.y + line as f32;
            let bottom = rect.y + rect.h - line as f32 - 1.0;
            self.rect(Rect::new(rect.x + x, top, rect.w - x * 2.0, 1.0), color);
            self.rect(Rect::new(rect.x + x, bottom, rect.w - x * 2.0, 1.0), color);
        }
    }

    pub fn mask_corners(&self, rect: Rect, rad: i32, color: Color) {
        for line in 0..rad {
            let d = (rad - line) as f32 - 0.5;
            let x = (rad as f32 - ((rad * rad) as f32 - d * d).sqrt()).round();
            for y in [rect.y + line as f32, rect.y + rect.h - line as f32 - 1.0] {
                self.rect(Rect::new(rect.x, y, x, 1.0), color);
                self.rect(Rect::new(rect.x + rect.w - x, y, x, 1.0), color);
            }
        }
    }

    fn copy_raw(&self, texture: Handle, source: Option<Box2>, rect: Rect, angle: f64) {
        self.copy_transformed(texture, source, rect, angle, false);
    }

    fn copy_transformed(
        &self,
        texture: Handle,
        source: Option<Box2>,
        rect: Rect,
        angle: f64,
        mirrored: bool,
    ) {
        self.draws.set(self.draws.get() + 1);
        let destination = rect.into();
        let source = source.as_ref().map_or(null(), |src| src);
        unsafe {
            if angle == 0.0 && !mirrored {
                (self.device.api.copy)(self.device.renderer, texture, source, &destination);
            } else {
                (self.device.api.copy_ex)(
                    self.device.renderer,
                    texture,
                    source,
                    &destination,
                    angle,
                    null(),
                    u32::from(mirrored),
                );
            }
        }
    }

    pub fn scrim(&self, rect: Rect, angle: f64, alpha: u8) {
        let gradient = self.gradients[usize::from(self.theme == Theme::Light)];
        unsafe {
            (self.device.api.alpha)(gradient, alpha);
        }
        self.copy_raw(gradient, None, rect, angle);
    }

    pub fn text(
        &mut self,
        text: &str,
        mut x: f32,
        y: f32,
        size: u16,
        [r, g, b, a]: Color,
        limit: f32,
    ) {
        if limit <= 0.0 {
            return;
        }
        let total = self.atlas.width(text, size);
        let ellipsis = total > limit;
        let room = if ellipsis {
            limit - self.atlas.width("…", size)
        } else {
            limit + 1.0
        };
        let start = x;
        let baseline = y + self.atlas.font.as_scaled(size as f32).ascent();
        unsafe {
            (self.device.api.tint)(self.atlas.texture, r, g, b);
            (self.device.api.alpha)(self.atlas.texture, a);
        }
        let mut last = None;
        let mut draw = |this: &mut Self, ch: char| {
            let (face, id) = this.atlas.select(ch);
            let scaled = this.atlas.font(face).as_scaled(size as f32);
            let kern = last
                .filter(|(f, _)| *f == face)
                .map_or(0.0, |(_, prev)| scaled.kern(prev, id));
            let advance = scaled.h_advance(id);
            if ch != '…' && x + kern + advance - start > room {
                return false;
            }
            x += kern;
            if let Some(glyph) = this.atlas.glyph(&this.device, face, id, size) {
                let rect = Rect::new(
                    x + glyph.left,
                    baseline + glyph.top,
                    glyph.region.w as f32,
                    glyph.region.h as f32,
                );
                this.copy_raw(this.atlas.texture, Some(glyph.region), rect, 0.0);
            }
            x += advance;
            last = Some((face, id));
            true
        };
        for ch in text.chars() {
            if !draw(self, ch) {
                break;
            }
        }
        if ellipsis {
            draw(self, '…');
        }
    }

    pub fn text_center(&mut self, text: &str, rect: Rect, size: u16, color: Color) {
        let x = rect.cx() - self.atlas.width(text, size).min(rect.w) * 0.5;
        let y = rect.cy() - size as f32 * 0.5;
        self.text(text, x, y, size, color, rect.w);
    }

    pub fn text_width(&self, text: &str, size: u16) -> f32 {
        self.atlas.width(text, size)
    }

    pub fn contains(&self, key: &ImageKey) -> bool {
        self.textures.contains_key(key)
    }

    pub fn video_frame(
        &mut self,
        frame: Option<crate::video_raster::Raster>,
        turns: u8,
        mirrored: bool,
    ) {
        let planar = frame
            .as_ref()
            .map_or(self.video_path == Some(true), |frame| frame.layout != 0);
        if planar {
            let started = Instant::now();
            if self
                .yuv
                .as_mut()
                .is_some_and(|gpu| gpu.draw(&self.device, frame.as_ref(), turns, mirrored))
            {
                self.video_upload_us = started.elapsed().as_micros() as u64;
                if self.video_path != Some(true) {
                    crate::runtime::log("software", "Software renderer GPU YUV");
                    self.video_path = Some(true);
                }
                return;
            }
            self.yuv.take();
            crate::video_raster::enable_planar(false);
        }
        if let Some(frame) = frame {
            let started = Instant::now();
            let (w, h) = (frame.width as i32, frame.height as i32);
            let Some(frame) = frame.into_rgba() else {
                return;
            };
            if let Some((handle, _, _)) = self.video.filter(|&(_, vw, vh)| (vw, vh) == (w, h)) {
                unsafe {
                    (self.device.api.update_texture)(handle, null(), frame.as_ptr().cast(), w * 4);
                }
            } else {
                self.clear_video();
                self.video = upload(&self.device, w, h, &frame)
                    .ok()
                    .map(|handle| (handle, w, h));
            }
            self.video_upload_us = started.elapsed().as_micros() as u64;
            if self.video_path != Some(false) {
                crate::runtime::log("software", "Software renderer CPU RGBA fallback");
                self.video_path = Some(false);
            }
        }
        if let Some((handle, w, h)) = self.video {
            let rect = video_destination(w as f32, h as f32, turns);
            self.copy_transformed(handle, None, rect, f64::from(turns) * 90., mirrored);
        }
    }

    pub fn clear_video(&mut self) {
        if let Some(yuv) = &mut self.yuv {
            yuv.clear();
        }
        self.video_path = None;
        if let Some((handle, _, _)) = self.video.take() {
            unsafe {
                (self.device.api.destroy_texture)(handle);
            }
        }
        self.video_upload_us = 0;
    }

    pub fn upload_image(
        &mut self,
        key: ImageKey,
        rgba: &RgbaImage,
        budget: usize,
    ) -> Result<(), String> {
        let w = rgba.width() as i32;
        let h = rgba.height() as i32;
        let mut bytes = rgba.as_raw().len();
        if w > self.device.max_texture.0 || h > self.device.max_texture.1 || bytes > budget {
            return Err("Image exceeds texture limits".into());
        }
        let started = Instant::now();
        if let Some(old) = self.textures.remove(&key) {
            self.release(old);
        }
        self.trim(budget - bytes);
        let handle = upload(&self.device, w, h, rgba.as_raw())?;
        let circle = if self.circles.is_none() && key.1 == crate::model::Quality::Card {
            let side = if key.0.face { 160 } else { 58 };
            let extra = (side * side * 4) as usize;
            if extra <= budget - bytes {
                let mask = crate::circle::portrait(rgba, side as u32);
                let circle = upload(&self.device, side, side, mask.as_raw()).ok();
                if circle.is_some() {
                    bytes += extra;
                    self.trim(budget - bytes);
                }
                circle
            } else {
                None
            }
        } else {
            None
        };
        self.counter += 1;
        self.textures.insert(
            key,
            Texture {
                handle,
                circle,
                bytes,
                size: (w, h),
                stamp: self.counter,
            },
        );
        self.bytes += bytes;
        self.last_upload_ms = started.elapsed().as_secs_f64() * 1000.0;
        Ok(())
    }

    fn release(&mut self, texture: Texture) {
        unsafe {
            (self.device.api.destroy_texture)(texture.handle);
            if let Some(mask) = texture.circle {
                (self.device.api.destroy_texture)(mask);
            }
        }
        self.bytes -= texture.bytes;
    }

    pub fn trim(&mut self, max: usize) {
        while self.bytes > max {
            let Some(key) = self
                .textures
                .iter()
                .min_by_key(|(_, t)| t.stamp)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            let texture = self.textures.remove(&key).unwrap();
            self.release(texture);
        }
    }

    fn use_texture(&mut self, key: &ImageKey) -> Option<(Handle, i32, i32)> {
        let texture = self.textures.get_mut(key)?;
        self.counter += 1;
        texture.stamp = self.counter;
        Some((texture.handle, texture.size.0, texture.size.1))
    }

    pub fn cover(
        &mut self,
        key: &ImageKey,
        rect: Rect,
        face: bool,
        keep_portrait: bool,
        alpha: u8,
    ) -> bool {
        let Some((handle, w, h)) = self.use_texture(key) else {
            return false;
        };
        unsafe {
            (self.device.api.alpha)(handle, alpha);
        }
        if keep_portrait && h > w {
            self.copy_raw(handle, None, rect.aspect(w as f32, h as f32, false), 0.0);
        } else {
            self.copy_raw(handle, Some(rect.src_cover(w, h, face)), rect, 0.0);
        }
        true
    }

    pub fn rounded_cover(
        &mut self,
        key: &ImageKey,
        mut dst: Rect,
        radius: i32,
        keep_portrait: bool,
    ) -> bool {
        let Some((texture, w, h)) = self.use_texture(key) else {
            return false;
        };
        let crop = if keep_portrait && h > w {
            dst = dst.aspect(w as f32, h as f32, false);
            Box2 { x: 0, y: 0, w, h }
        } else {
            dst.src_cover(w, h, false)
        };
        self.draw_rounded_crop(texture, w, h, crop, dst, radius);
        true
    }

    fn draw_rounded_crop(
        &self,
        texture: Handle,
        w: i32,
        h: i32,
        crop: Box2,
        dst: Rect,
        radius: i32,
    ) {
        let radius = radius.min((dst.w.min(dst.h) * 0.5) as i32);
        unsafe {
            (self.device.api.alpha)(texture, 255);
        }
        let uv = [
            crop.x as f32 / w as f32,
            crop.y as f32 / h as f32,
            (crop.x + crop.w) as f32 / w as f32,
            (crop.y + crop.h) as f32 / h as f32,
        ];
        if self
            .circles
            .as_ref()
            .is_some_and(|pass| pass.rounded(&self.device, dst, texture, uv, radius as f32))
        {
            return;
        }
        if self.draw_rounded_geometry(texture, dst, uv, radius as f32) {
            return;
        }
        // Older SDL releases can copy scaled source spans but may skip a blit
        // that clips a scaled source to less than one source pixel.
        let span = |y: f32, height: f32, inset: f32| {
            let width = dst.w - inset * 2.;
            if width <= 0. || height <= 0. {
                return;
            }
            let x = (inset / dst.w * crop.w as f32).round() as i32;
            let v = (y / dst.h * crop.h as f32).round() as i32;
            let end = ((y + height) / dst.h * crop.h as f32).round() as i32;
            let v = v.min(crop.h - 1);
            let source = Box2 {
                x: crop.x + x,
                y: crop.y + v,
                w: (crop.w - 2 * x).max(1),
                h: (end - v).max(1),
            };
            self.copy_raw(
                texture,
                Some(source),
                Rect::new(dst.x + inset, dst.y + y, width, height),
                0.,
            );
        };
        let r = radius as f32;
        span(r, dst.h - 2. * r, 0.);
        for i in 0..radius {
            let row = i as f32;
            let dy = r - row - 0.5;
            let inset = (r - (r * r - dy * dy).sqrt()).round();
            span(row, 1., inset);
            span(dst.h - row - 1., 1., inset);
        }
    }

    fn draw_rounded_geometry(&self, texture: Handle, dst: Rect, uv: [f32; 4], radius: f32) -> bool {
        let Some(draw) = self.image_geometry else {
            return false;
        };
        // Samples of a unit quarter circle, ordered clockwise from its top.
        const ARC: [(f32, f32); 7] = [
            (0., -1.),
            (0.258819, -0.965926),
            (0.5, -0.866025),
            (
                std::f32::consts::FRAC_1_SQRT_2,
                -std::f32::consts::FRAC_1_SQRT_2,
            ),
            (0.866025, -0.5),
            (0.965926, -0.258819),
            (1., 0.),
        ];
        const COUNT: usize = ARC.len() * 4;
        let vertex = |x: f32, y: f32| ImageVertex {
            position: [dst.x + x, dst.y + y],
            color: [255; 4],
            uv: [
                uv[0] + (uv[2] - uv[0]) * x / dst.w,
                uv[1] + (uv[3] - uv[1]) * y / dst.h,
            ],
        };
        let mut vertices = [ImageVertex::default(); COUNT + 1];
        let mut indices = [0; COUNT * 3];
        vertices[0] = vertex(dst.w / 2., dst.h / 2.);
        for (i, (x, y)) in ARC.into_iter().enumerate() {
            vertices[1 + i] = vertex(dst.w - radius + x * radius, radius + y * radius);
            vertices[1 + ARC.len() + i] =
                vertex(dst.w - radius - y * radius, dst.h - radius + x * radius);
            vertices[1 + 2 * ARC.len() + i] =
                vertex(radius - x * radius, dst.h - radius - y * radius);
            vertices[1 + 3 * ARC.len() + i] = vertex(radius + y * radius, radius - x * radius);
        }
        for (i, triangle) in indices.chunks_exact_mut(3).enumerate() {
            triangle.copy_from_slice(&[0, (i + 1) as i32, ((i + 1) % COUNT + 1) as i32]);
        }
        let result = unsafe {
            draw(
                self.device.renderer,
                texture,
                vertices.as_ptr(),
                vertices.len() as i32,
                indices.as_ptr(),
                indices.len() as i32,
            )
        };
        if result == 0 {
            self.draws.set(self.draws.get() + 1);
        }
        result == 0
    }

    pub fn photo(&mut self, key: &ImageKey, args: Photo) -> bool {
        let Some((handle, w, h)) = self.use_texture(key) else {
            return false;
        };
        let (tw, th) = if args.turns % 2 == 0 { (w, h) } else { (h, w) };
        self.photo_texture = Some((w, h));
        let mut rect = Rect::FULL
            .aspect(tw as f32, th as f32, args.fill)
            .scaled(args.zoom);
        if args.turns % 2 != 0 {
            rect = Rect::new(
                rect.cx() - rect.h / 2.0,
                rect.cy() - rect.w / 2.0,
                rect.h,
                rect.w,
            );
        }
        rect.x += args.pan.0;
        rect.y += args.pan.1;
        unsafe {
            (self.device.api.alpha)(handle, args.alpha);
        }
        self.copy_raw(handle, None, rect, (args.turns % 4) as f64 * 90.0);
        true
    }

    pub fn resolution_pattern(&mut self) {
        let (w, h) = self.device.output();
        if w < 1 || h < 1 {
            return;
        }
        unsafe {
            (self.device.api.logical)(self.device.renderer, 0, 0);
            for i in 0..w {
                let value = if i < w / 2 {
                    (i % 2) as u8 * 255
                } else {
                    ((i - w / 2) * 255 / (w / 2).max(1)) as u8
                };
                self.line(
                    (i as f32, 0.0),
                    (i as f32, (h / 2) as f32),
                    [value, value, value, 255],
                );
            }
            for i in h / 2..h {
                let value = (i % 2) as u8 * 255;
                self.line(
                    (0.0, i as f32),
                    ((w / 2) as f32, i as f32),
                    [value, value, value, 255],
                );
            }
            let size = 168.min(w / 6).min(h / 6);
            for y in 0..size {
                for x in 0..size {
                    let v = ((x + y) % 2) as u8 * 255;
                    self.rect(
                        Rect::new(
                            (w * 3 / 4 - size / 2 + x) as f32,
                            (h * 3 / 4 - size / 2 + y) as f32,
                            1.0,
                            1.0,
                        ),
                        [v, v, v, 255],
                    );
                }
            }
            (self.device.api.logical)(self.device.renderer, 1920, 1080);
        }
    }

    pub fn clear_world(&mut self) {
        if let Some(texture) = self.world.take() {
            unsafe { (self.device.api.destroy_texture)(texture) };
        }
    }

    pub fn clear_map(&mut self) {
        self.clear_world();
        for (_, tile) in self.map_tiles.drain() {
            unsafe { (self.device.api.destroy_texture)(tile.handle) };
        }
    }

    pub fn tile_count(&self) -> usize {
        self.map_tiles.len()
    }

    pub fn map_texture_bytes(&self) -> usize {
        self.tile_count() * 256 * 256 * 4 + usize::from(self.world.is_some()) * 1536 * 1536 * 4
    }
    pub fn has_tile(&self, key: crate::tiles::Tile) -> bool {
        self.map_tiles.contains_key(&key)
    }

    pub fn upload_tile(&mut self, key: crate::tiles::Tile, image: &RgbaImage) {
        if self.has_tile(key) {
            return;
        }
        let Ok(handle) = upload(&self.device, 256, 256, image.as_raw()) else {
            return;
        };
        if self.map_tiles.len() >= crate::tiles::GPU_TILES {
            if let Some(key) = self
                .map_tiles
                .iter()
                .min_by_key(|(_, t)| t.stamp)
                .map(|(key, _)| *key)
            {
                let old = self.map_tiles.remove(&key).unwrap();
                unsafe {
                    (self.device.api.destroy_texture)(old.handle);
                }
            }
        }
        self.counter += 1;
        self.map_tiles.insert(
            key,
            Texture {
                handle,
                circle: None,
                bytes: 256 * 256 * 4,
                size: (256, 256),
                stamp: self.counter,
            },
        );
    }

    pub fn map_tile(&mut self, key: crate::tiles::Tile, dst: Rect) -> bool {
        let crate::tiles::Tile(z, x, y) = key;
        for levels in 0..=z.min(3) {
            let count = 1 << levels;
            let parent = crate::tiles::Tile(z - levels, x / count, y / count);
            if let Some(tile) = self.map_tiles.get_mut(&parent) {
                self.counter += 1;
                tile.stamp = self.counter;
                let handle = tile.handle;
                let size = 256 / count;
                let src = Box2 {
                    x: (x % count) * size,
                    y: (y % count) * size,
                    w: size,
                    h: size,
                };
                self.copy_raw(handle, Some(src), dst, 0.0);
                return true;
            }
        }
        false
    }

    pub fn circle_cover(&mut self, key: &ImageKey, dst: Rect) -> bool {
        let Some((texture, width, height)) = self.use_texture(key) else {
            return false;
        };
        unsafe {
            (self.device.api.alpha)(texture, 255);
        }
        let crop = dst.src_cover(width, height, false);
        let uv = [
            crop.x as f32 / width as f32,
            crop.y as f32 / height as f32,
            (crop.x + crop.w) as f32 / width as f32,
            (crop.y + crop.h) as f32 / height as f32,
        ];
        if self
            .circles
            .as_ref()
            .is_some_and(|pass| pass.draw(&self.device, dst, texture, uv, [255; 4], 0.0))
        {
            return true;
        }
        if let Some(mask) = self.textures.get(key).and_then(|image| image.circle) {
            self.copy_raw(mask, None, dst, 0.0);
            return true;
        }
        let radius = dst.w * 0.5;
        let mut y = 0.0;
        while y < dst.h {
            let step = 3.0f32.min(dst.h - y);
            let dy = y + step / 2.0 - radius;
            let half = (radius * radius - dy * dy).max(0.0).sqrt();
            let inset = radius - half;
            let source = Box2 {
                x: crop.x + ((inset / dst.w) * crop.w as f32) as i32,
                y: crop.y + ((y / dst.h) * crop.h as f32) as i32,
                w: ((2.0 * half / dst.w) * crop.w as f32).round().max(1.0) as i32,
                h: ((step / dst.h) * crop.h as f32).round().max(1.0) as i32,
            };
            self.copy_raw(
                texture,
                Some(source),
                Rect::new(dst.x + inset, dst.y + y, 2.0 * half, step),
                0.0,
            );
            y += step;
        }
        true
    }

    pub fn circle(&mut self, dst: Rect, color: Color, stroke: u32) {
        if self.circles.as_ref().is_some_and(|pass| {
            pass.draw(
                &self.device,
                dst,
                std::ptr::null_mut(),
                [0.0; 4],
                color,
                stroke as f32,
            )
        }) {
            return;
        }
        let side = dst.w.round().clamp(2.0, 256.0) as u32;
        let key = (side, stroke);
        let handle = if let Some(&cached) = self.circle_shapes.get(&key) {
            cached
        } else {
            if self.circle_shapes.len() >= 16 {
                for (_, handle) in self.circle_shapes.drain() {
                    unsafe { (self.device.api.destroy_texture)(handle) };
                }
            }
            let mask = crate::circle::mask(side, stroke as f32);
            let Ok(handle) = upload(&self.device, side as i32, side as i32, mask.as_raw()) else {
                return;
            };
            self.circle_shapes.insert(key, handle);
            handle
        };
        unsafe {
            (self.device.api.tint)(handle, color[0], color[1], color[2]);
            (self.device.api.alpha)(handle, color[3]);
        }
        self.copy_raw(handle, None, dst, 0.0);
    }

    pub fn draw_world(&mut self, camera: crate::explore::Camera, rect: Rect) {
        const SIZE: f64 = 1536.0;
        if self.world.is_none() {
            let Ok(raster) =
                image::load_from_memory(include_bytes!("../assets/world-natural-earth.png"))
            else {
                return;
            };
            self.world = upload(
                &self.device,
                SIZE as i32,
                SIZE as i32,
                raster.to_rgba8().as_raw(),
            )
            .ok();
        }
        let Some(texture) = self.world else {
            return;
        };
        let extent = camera.extent();
        let top = f64::from(rect.cy()) - camera.y * extent;
        let bottom = (top + extent).min(f64::from(rect.y + rect.h));
        let y = top.max(f64::from(rect.y));
        for copy in -2..=2 {
            let left = f64::from(rect.cx()) + (f64::from(copy) - camera.x) * extent;
            let right = (left + extent).min(f64::from(rect.x + rect.w));
            let x = left.max(f64::from(rect.x));
            if right <= x || bottom <= y {
                continue;
            }
            let source = Box2 {
                x: ((x - left) * SIZE / extent) as i32,
                y: ((y - top) * SIZE / extent) as i32,
                w: (((right - x) * SIZE / extent).round() as i32).max(1),
                h: (((bottom - y) * SIZE / extent).round() as i32).max(1),
            };
            self.copy_raw(
                texture,
                Some(source),
                Rect::new(x as f32, y as f32, (right - x) as f32, (bottom - y) as f32),
                0.0,
            );
        }
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        // Release the shader while SDL still owns a current GLES context.
        self.circles.take();
        self.yuv.take();
    }
}

pub struct Photo {
    pub fill: bool,
    pub zoom: f32,
    pub pan: (f32, f32),
    pub turns: u8,
    pub alpha: u8,
}

fn upload(device: &Device, w: i32, h: i32, pixels: &[u8]) -> Result<Handle, String> {
    unsafe {
        let texture = (device.api.create_texture)(device.renderer, RGBA32, 0, w, h);
        if texture.is_null() {
            return Err(device.last_error());
        }
        if (device.api.update_texture)(texture, null(), pixels.as_ptr().cast(), w * 4) != 0 {
            (device.api.destroy_texture)(texture);
            return Err(device.last_error());
        }
        (device.api.blend)(texture, 1);
        Ok(texture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the SDL2 desktop runtime next to the test executable"]
    fn rounded_action_caps_match_without_a_seam() {
        let device =
            Device::start(false, true, crate::model::DisplayResolution::FullHd, false).unwrap();
        let mut painter = Painter::new(device).unwrap();
        // Security disclosures must be complete, not replaced by an ellipsis.
        for language in crate::model::Language::ALL {
            for (key, size) in [
                ("Select Remember Me again to allow saving a reusable DSM password on this TV.", 24),
                ("Use a trusted local network and a restricted DSM account.", 23),
                ("HTTP sends sign-in details without encryption.", 23),
                ("Select Sign in again to send credentials over HTTP.", 23),
                ("Private sign-in storage is unavailable. Test connection to retry.", 24),
                ("Private certificate storage is unavailable. You can verify trust for this session only.", 23),
                ("Use a local NAS IP address to save its certificate.", 23),
            ] {
                let text = crate::localize::translated(language, key);
                let width = painter.text_width(text, size);
                assert!(width <= 1138., "{}: {key} takes {width}px", language.code());
            }
        }
        let color = painter.palette().accent;
        painter.begin([16, 24, 32, 255]);
        let radius = appearance::RADIUS_CONTROL;
        // Exact expanded Home action-row bounds for Places and Photo frame.
        let buttons = [
            Rect::new(650.4, 955.0, 255.4, 75.0),
            Rect::new(1189.2, 955.0, 255.4, 75.0),
        ];
        for rect in buttons {
            painter.rounded(rect, radius, color);
        }
        let (w, h) = painter.device.output();
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let result = unsafe {
            (painter.device.api.read)(
                painter.device.renderer,
                null(),
                RGBA32,
                pixels.as_mut_ptr().cast(),
                w * 4,
            )
        };
        assert_eq!(result, 0, "{}", painter.device.last_error());
        let pixel = |x: i32, y: i32| {
            let at = ((y * w + x) * 4) as usize;
            &pixels[at..at + 3]
        };
        for rect in buttons {
            let Box2 { x, y, w, h } = rect.into();
            for row in [y + 3, y + h - 4] {
                for col in [
                    x + radius - 1,
                    x + radius,
                    x + w - radius - 1,
                    x + w - radius,
                ] {
                    assert_eq!(pixel(col, row), &color[..3], "seam at ({col}, {row})");
                }
            }
        }
    }
}
