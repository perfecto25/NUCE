//! The renderer: quad and glyph pipelines drawing a [`Scene`] to a window surface or to an
//! offscreen RGBA8 image, with the same code for both.
//!
//! Blending happens on sRGB-encoded values (as CSS/Chromium do), so the render target is the
//! non-sRGB twin of the surface format; the stored bytes are sRGB-encoded either way.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use bytemuck::{Pod, Zeroable};
use cosmic_text::{CacheKey, LayoutGlyph, SwashContent};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::atlas::{Atlas, Entry};
use crate::codicon;
use crate::error::RenderError;
use crate::fonts::{FaceRun, FontLoader, Fonts, Waker, face_runs_into};
use crate::gpu::{AdapterKind, Gpu, GpuOptions, GpuTimings, timed};
use crate::scene::{Color, Item, Scene, SpanStyle};
use crate::surface::{Acquire, FormatChoice, SurfaceState, choose_format, classify};

/// Renderer construction options.
#[derive(Clone, Default)]
pub struct RendererOptions {
    pub gpu: GpuOptions,
    /// Called from a worker thread when lazily discovered fonts are ready (request a redraw).
    pub waker: Option<Waker>,
}

/// Startup timings, for `--measure-startup`.
#[derive(Debug, Clone, Copy, Default)]
pub struct RendererTimings {
    pub gpu: GpuTimings,
    /// Time the font worker needed; known once the fonts were joined (first text draw).
    pub font_init: Option<Duration>,
}

/// Result of [`Renderer::render_window`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameStatus {
    /// A frame of this physical size was presented.
    Presented { width: u32, height: u32 },
    /// The surface has zero area (minimized); nothing to present.
    ZeroSized,
    /// The window is not visible (minimized, hidden or covered). Nothing was drawn; draw again
    /// when visibility changes.
    Occluded,
    /// A frame could not be acquired right now (timeout or a stale surface that is still being
    /// reconfigured); a retry is expected to work.
    Skipped,
}

/// An RGBA8 image with sRGB-encoded bytes, rows top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    /// All pixels as RGBA, row by row.
    pub fn pixels(&self) -> impl Iterator<Item = [u8; 4]> + '_ {
        self.rgba.as_chunks::<4>().0.iter().copied()
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct QuadInstance {
    rect: [f32; 4],
    fill: [u8; 4],
    border: [u8; 4],
    border_width: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GlyphInstance {
    rect: [f32; 4],
    tex: [f32; 4],
    color: [u8; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    viewport: [f32; 2],
    /// Non-zero when the target is an sRGB format that cannot be viewed as Unorm: shaders
    /// convert encoded colors to linear so the hardware's sRGB encode restores them.
    decode_srgb: u32,
    pad: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Quad,
    Mask,
    Color,
}

struct Batch {
    kind: Kind,
    range: std::ops::Range<u32>,
}

/// Instance lists per pipeline plus the painter's-order batches over them.
#[derive(Default)]
struct Instances {
    quads: Vec<QuadInstance>,
    masks: Vec<GlyphInstance>,
    colors: Vec<GlyphInstance>,
    batches: Vec<Batch>,
}

/// An atlas coordinate as f32 (atlas sizes are at most 8192, so the conversion is exact).
fn texel(v: u32) -> f32 {
    f32::from(u16::try_from(v).unwrap_or(u16::MAX))
}

impl Instances {
    fn clear(&mut self) {
        self.quads.clear();
        self.masks.clear();
        self.colors.clear();
        self.batches.clear();
    }

    fn mark(&mut self, kind: Kind, index: usize) {
        let index = u32::try_from(index).unwrap_or(u32::MAX);
        if let Some(last) = self.batches.last_mut()
            && last.kind == kind
            && last.range.end == index
        {
            last.range.end += 1;
            return;
        }
        self.batches.push(Batch {
            kind,
            range: index..index.saturating_add(1),
        });
    }

    fn quad(&mut self, q: QuadInstance) {
        self.mark(Kind::Quad, self.quads.len());
        self.quads.push(q);
    }

    fn glyph(&mut self, kind: Kind, e: Entry, x: f32, y: f32, color: Color) {
        let g = GlyphInstance {
            rect: [x, y, texel(e.w), texel(e.h)],
            tex: [texel(e.x), texel(e.y), texel(e.w), texel(e.h)],
            color: color.to_array(),
        };
        if kind == Kind::Mask {
            self.mark(Kind::Mask, self.masks.len());
            self.masks.push(g);
        } else {
            self.mark(Kind::Color, self.colors.len());
            self.colors.push(g);
        }
    }
}

struct Growable {
    buffer: wgpu::Buffer,
    capacity: u64,
}

impl Growable {
    fn new(device: &wgpu::Device, label: &str) -> Self {
        Self {
            buffer: Self::alloc(device, label, 4096),
            capacity: 4096,
        }
    }

    fn alloc(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let needed = data.len() as u64;
        if needed > self.capacity {
            self.capacity = needed.next_power_of_two();
            self.buffer = Self::alloc(device, "instances", self.capacity);
        }
        queue.write_buffer(&self.buffer, 0, data);
    }
}

/// Bind groups, rebuilt only when an atlas texture was replaced (grown).
struct BindGroups {
    quad: wgpu::BindGroup,
    mask: wgpu::BindGroup,
    color: wgpu::BindGroup,
    mask_generation: u64,
    color_generation: u64,
}

enum FontSlot {
    Loading(Box<FontLoader>),
    Ready(Box<Fonts>),
}

/// Draws scenes. Create with [`Renderer::new_for_window`] or [`Renderer::new_offscreen`].
pub struct Renderer {
    gpu: Gpu,
    surface: Option<SurfaceState>,
    format: wgpu::TextureFormat,
    decode_srgb: bool,
    quad_pipeline: wgpu::RenderPipeline,
    mask_pipeline: wgpu::RenderPipeline,
    color_pipeline: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    quad_buf: Growable,
    mask_buf: Growable,
    color_buf: Growable,
    mask_atlas: Atlas,
    color_atlas: Atlas,
    /// Glyph atlas entries. `None` marks glyphs with no bitmap (spaces); glyphs that did not fit
    /// the atlas are not recorded, so they are retried.
    glyphs: HashMap<CacheKey, Option<(Kind, Entry)>>,
    atlas_full_logged: bool,
    bind_groups: Option<BindGroups>,
    /// Instance lists reused across frames to avoid reallocating them.
    instances: Instances,
    styled_scratch: StyledScratch,
    fonts: Option<FontSlot>,
    waker: Option<Waker>,
    frames: u64,
    timings: RendererTimings,
}

fn quad_attrs() -> [wgpu::VertexAttribute; 4] {
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Unorm8x4, 2 => Unorm8x4, 3 => Float32]
}

fn glyph_attrs() -> [wgpu::VertexAttribute; 3] {
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Unorm8x4]
}

#[allow(clippy::too_many_arguments)] // pipeline description needs all of these
fn make_pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    label: &str,
    fs_entry: &str,
    stride: u64,
    attrs: &[wgpu::VertexAttribute],
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: stride,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: attrs,
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..wgpu::PrimitiveState::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fs_entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Largest atlas edge in texels. Atlas memory counts toward private RSS on software adapters,
/// so both are capped well below the device maximum (4096 squared is 16 MB for R8, 64 MB for
/// RGBA8; color glyphs are rare, so they rarely grow past the first page).
const MASK_ATLAS_MAX: u32 = 4096;
const COLOR_ATLAS_MAX: u32 = 4096;

/// Round a logical coordinate to the nearest device pixel.
#[allow(clippy::cast_possible_truncation)] // coordinates are far below i32 range
fn snap(v: f32) -> f32 {
    v.round()
}

/// The style covering byte `at` of a styled run, if a span does.
fn span_index_at(spans: &[(Range<usize>, SpanStyle)], at: usize) -> Option<usize> {
    let i = spans.partition_point(|(r, _)| r.end <= at);
    spans.get(i).filter(|(r, _)| r.start <= at).map(|_| i)
}

/// Buffers reused by every styled run drawn, so a frame allocates nothing per run.
#[derive(Default)]
struct StyledScratch {
    faces: Vec<FaceRun>,
    extents: Vec<Option<DecorationExtent>>,
}

/// Underline/strikethrough extent of one span: horizontal range plus the first glyph, whose
/// face provides the metrics.
struct DecorationExtent {
    x0: f32,
    x1: f32,
    glyph: LayoutGlyph,
}

impl Renderer {
    #[allow(clippy::too_many_arguments)] // one call site; splitting would only add indirection
    fn draw_styled(
        &mut self,
        inst: &mut Instances,
        s: f32,
        origin: (f32, f32),
        text: &str,
        family: &str,
        size: f32,
        spans: &[(Range<usize>, SpanStyle)],
    ) {
        let mut scratch = std::mem::take(&mut self.styled_scratch);
        face_runs_into(text, spans, &mut scratch.faces);
        let shaped = self
            .fonts()
            .shape_faces(text, family, size * s, &scratch.faces);
        let pending = self.fonts().discovery_running();
        let (ox, oy) = (origin.0 * s, snap(origin.1 * s));
        let fallback = spans.first().map(|(_, st)| SpanStyle::new(st.color));
        let decorated = spans.iter().any(|(_, st)| st.underline || st.strikethrough);
        let extents = &mut scratch.extents;
        extents.clear();
        if decorated {
            extents.resize_with(spans.len(), || None);
        }
        for line in &shaped.lines {
            for g in &line.glyphs {
                let idx = span_index_at(spans, g.start);
                if decorated
                    && let Some(i) = idx
                    && (spans[i].1.underline || spans[i].1.strikethrough)
                {
                    let (gx0, gx1) = (g.x, g.x + g.w);
                    match &mut extents[i] {
                        Some(e) => {
                            e.x0 = e.x0.min(gx0);
                            e.x1 = e.x1.max(gx1);
                        }
                        slot @ None => {
                            *slot = Some(DecorationExtent {
                                x0: gx0,
                                x1: gx1,
                                glyph: g.clone(),
                            });
                        }
                    }
                }
                if g.glyph_id == 0 && pending {
                    continue;
                }
                let Some(style) = idx.map(|i| spans[i].1).or(fallback) else {
                    continue;
                };
                let pg = g.physical((ox, oy + line.baseline), 1.0);
                let Some((kind, e)) = self.glyph_entry(pg.cache_key) else {
                    continue;
                };
                #[allow(clippy::cast_precision_loss)] // pixel coordinates
                let (gx, gy) = ((pg.x + e.left) as f32, (pg.y - e.top) as f32);
                inst.glyph(kind, e, gx, gy, style.color);
            }
            for (i, ext) in extents.iter_mut().enumerate() {
                let Some(ext) = ext.take() else { continue };
                let style = spans[i].1;
                let m = self.fonts().decoration_metrics(&ext.glyph, size * s);
                let (x0, x1) = (snap(ox + ext.x0), snap(ox + ext.x1));
                if x1 <= x0 {
                    continue;
                }
                let thickness = snap(m.thickness).max(1.0);
                let base = oy + line.baseline;
                let mut line_at = |top: f32| {
                    inst.quad(QuadInstance {
                        rect: [x0, snap(top), x1 - x0, thickness],
                        fill: style.color.to_array(),
                        border: [0; 4],
                        border_width: 0.0,
                    });
                };
                if style.underline {
                    line_at(base - m.underline_top);
                }
                if style.strikethrough {
                    line_at(base - m.x_height / 2.0 - thickness / 2.0);
                }
            }
        }
        self.styled_scratch = scratch;
    }
}

impl Renderer {
    /// Create a renderer drawing to `window`. `size` is the physical inner size.
    ///
    /// GPU initialization runs on the calling thread while `fonts` builds on its worker.
    pub fn new_for_window<W>(
        window: &Arc<W>,
        size: (u32, u32),
        fonts: FontLoader,
        options: RendererOptions,
    ) -> Result<Self, RenderError>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        // Outside the timed section: opening the private X connection is not GPU init.
        let target = crate::xconn::Target::new(window);
        let (init, gpu_init) = timed(|| -> Result<_, RenderError> {
            let (gpu, surface) = Gpu::create(options.gpu, |backends| {
                let mut desc =
                    wgpu::InstanceDescriptor::new_with_display_handle(Box::new(target.clone()));
                desc.backends = backends;
                let instance = wgpu::Instance::new(desc);
                let surface = instance
                    .create_surface(target.clone())
                    .map_err(|e| RenderError::Surface(e.to_string()))?;
                Ok((instance, Some(surface)))
            })?;
            let surface = surface.expect("window renderers always have a surface");
            let caps = surface.get_capabilities(&gpu.adapter);
            let view_formats_supported = gpu
                .adapter
                .get_downlevel_capabilities()
                .flags
                .contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS);
            let choice = choose_format(&caps.formats, view_formats_supported)
                .ok_or_else(|| RenderError::Surface("no 8-bit RGBA/BGRA surface format".into()))?;
            if choice.decode_srgb {
                eprintln!("nuce: warning: surface is sRGB-only; decoding colors in the shader");
            }
            let mut config = surface
                .get_default_config(&gpu.adapter, size.0.max(1), size.1.max(1))
                .ok_or_else(|| RenderError::Surface("surface not supported by adapter".into()))?;
            config.format = choice.surface;
            config.view_formats.clone_from(&choice.view_formats);
            config.present_mode = wgpu::PresentMode::Fifo;
            surface.configure(&gpu.device, &config);
            let target = target.clone();
            let state = SurfaceState {
                surface,
                config,
                view_format: choice.view_formats.first().copied(),
                recreate: Box::new(move |instance| {
                    instance
                        .create_surface(target.clone())
                        .map_err(|e| RenderError::Surface(e.to_string()))
                }),
            };
            Ok((gpu, state, choice))
        });
        let (gpu, surface, choice) = init?;
        let timings = RendererTimings {
            gpu: GpuTimings { gpu_init },
            font_init: None,
        };
        Ok(Self::build(
            gpu,
            Some(surface),
            &choice,
            fonts,
            options,
            timings,
        ))
    }

    /// Create a renderer that draws to in-memory images; no window or display server needed.
    pub fn new_offscreen(fonts: FontLoader, options: RendererOptions) -> Result<Self, RenderError> {
        let (gpu, gpu_init) = timed(|| {
            Gpu::create(options.gpu, |backends| {
                let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
                desc.backends = backends;
                Ok((wgpu::Instance::new(desc), None))
            })
            .map(|(gpu, _)| gpu)
        });
        let gpu = gpu?;
        let timings = RendererTimings {
            gpu: GpuTimings { gpu_init },
            font_init: None,
        };
        let choice = FormatChoice {
            surface: wgpu::TextureFormat::Rgba8Unorm,
            render: wgpu::TextureFormat::Rgba8Unorm,
            view_formats: Vec::new(),
            decode_srgb: false,
        };
        Ok(Self::build(gpu, None, &choice, fonts, options, timings))
    }

    fn build(
        gpu: Gpu,
        surface: Option<SurfaceState>,
        choice: &FormatChoice,
        fonts: FontLoader,
        options: RendererOptions,
        timings: RendererTimings,
    ) -> Self {
        let format = choice.render;
        let device = &gpu.device;
        let quad_module = device.create_shader_module(wgpu::include_wgsl!("quad.wgsl"));
        let glyph_module = device.create_shader_module(wgpu::include_wgsl!("glyph.wgsl"));
        let quad_pipeline = make_pipeline(
            device,
            &quad_module,
            "quads",
            "fs_main",
            std::mem::size_of::<QuadInstance>() as u64,
            &quad_attrs(),
            format,
        );
        let mask_pipeline = make_pipeline(
            device,
            &glyph_module,
            "glyph masks",
            "fs_mask",
            std::mem::size_of::<GlyphInstance>() as u64,
            &glyph_attrs(),
            format,
        );
        let color_pipeline = make_pipeline(
            device,
            &glyph_module,
            "color glyphs",
            "fs_color",
            std::mem::size_of::<GlyphInstance>() as u64,
            &glyph_attrs(),
            format,
        );
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mask_atlas = Atlas::new(device, wgpu::TextureFormat::R8Unorm, 1, MASK_ATLAS_MAX);
        let color_atlas = Atlas::new(device, wgpu::TextureFormat::Rgba8Unorm, 4, COLOR_ATLAS_MAX);
        Self {
            quad_buf: Growable::new(device, "quad instances"),
            mask_buf: Growable::new(device, "mask instances"),
            color_buf: Growable::new(device, "color instances"),
            gpu,
            surface,
            format,
            decode_srgb: choice.decode_srgb,
            quad_pipeline,
            mask_pipeline,
            color_pipeline,
            globals,
            mask_atlas,
            color_atlas,
            glyphs: HashMap::new(),
            atlas_full_logged: false,
            bind_groups: None,
            instances: Instances::default(),
            styled_scratch: StyledScratch::default(),
            fonts: Some(FontSlot::Loading(Box::new(fonts))),
            waker: options.waker,
            frames: 0,
            timings,
        }
    }

    /// Frames presented to the window so far (the on-demand-redraw observable).
    pub fn frames_presented(&self) -> u64 {
        self.frames
    }

    pub fn timings(&self) -> RendererTimings {
        self.timings
    }

    pub fn adapter_info(&self) -> wgpu::AdapterInfo {
        self.gpu.adapter.get_info()
    }

    pub fn adapter_kind(&self) -> AdapterKind {
        self.gpu.kind()
    }

    /// The font system; joins the font worker first if it is still loading.
    pub fn fonts(&mut self) -> &mut Fonts {
        if let Some(FontSlot::Loading(_)) = &self.fonts {
            let Some(FontSlot::Loading(loader)) = self.fonts.take() else {
                unreachable!("checked above")
            };
            let fonts = loader.join(self.waker.clone());
            self.timings.font_init = Some(fonts.init_time());
            self.fonts = Some(FontSlot::Ready(Box::new(fonts)));
        }
        match self.fonts.as_mut() {
            Some(FontSlot::Ready(f)) => f,
            _ => unreachable!("fonts are ready after joining"),
        }
    }

    /// Reconfigure the window surface for a new physical size.
    pub fn resize(&mut self, size: (u32, u32)) {
        if let Some(s) = &mut self.surface {
            let (w, h) = (size.0.max(1), size.1.max(1));
            if (s.config.width, s.config.height) != (w, h) {
                s.config.width = w;
                s.config.height = h;
                s.surface.configure(&self.gpu.device, &s.config);
            }
        }
    }

    /// Draw `scene` to the window surface at the given physical size and scale factor and
    /// present. Only `Skipped` when no frame could be acquired (transient).
    pub fn render_window(
        &mut self,
        scene: &Scene,
        size: (u32, u32),
        scale: f64,
    ) -> Result<FrameStatus, RenderError> {
        if size.0 == 0 || size.1 == 0 {
            return Ok(FrameStatus::ZeroSized);
        }
        self.resize(size);
        let s = self
            .surface
            .as_mut()
            .ok_or_else(|| RenderError::Surface("renderer has no window".into()))?;
        let mut attempt = 0;
        let (frame, suboptimal) = loop {
            let result = s.surface.get_current_texture();
            match classify(&result) {
                Acquire::Frame => {
                    let suboptimal = matches!(result, wgpu::CurrentSurfaceTexture::Suboptimal(_));
                    let (wgpu::CurrentSurfaceTexture::Success(f)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(f)) = result
                    else {
                        unreachable!("classified as Frame")
                    };
                    break (f, suboptimal);
                }
                Acquire::Occluded => return Ok(FrameStatus::Occluded),
                Acquire::Timeout => return Ok(FrameStatus::Skipped),
                // After one repair attempt, give up for now; the caller retries on a later redraw.
                Acquire::Reconfigure | Acquire::Recreate if attempt > 0 => {
                    return Ok(FrameStatus::Skipped);
                }
                Acquire::Reconfigure => {
                    attempt += 1;
                    s.surface.configure(&self.gpu.device, &s.config);
                }
                Acquire::Recreate => {
                    attempt += 1;
                    s.surface = (s.recreate)(&self.gpu.instance)?;
                    s.surface.configure(&self.gpu.device, &s.config);
                }
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: s.view_format,
            ..wgpu::TextureViewDescriptor::default()
        });
        let (width, height) = (frame.texture.width(), frame.texture.height());
        self.draw(scene, (width, height), scale, &view);
        self.gpu.queue.present(frame);
        if suboptimal {
            // The frame was presented; reconfigure so the next one matches the surface again.
            if let Some(s) = &self.surface {
                s.surface.configure(&self.gpu.device, &s.config);
            }
        }
        self.frames += 1;
        Ok(FrameStatus::Presented { width, height })
    }

    /// Render `scene` offscreen into an RGBA8 (sRGB-encoded) image of `size` physical pixels.
    pub fn render_offscreen(
        &mut self,
        scene: &Scene,
        size: (u32, u32),
        scale: f64,
    ) -> Result<Image, RenderError> {
        let (width, height) = (size.0.max(1), size.1.max(1));
        let device = self.gpu.device.clone();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.draw(scene, (width, height), scale, &view);

        let bytes_per_row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(bytes_per_row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.gpu.queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        rx.recv()
            .map_err(|e| RenderError::Readback(e.to_string()))?
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        let mapped = buffer
            .slice(..)
            .get_mapped_range()
            .map_err(|e| RenderError::Readback(e.to_string()))?;
        let row = (width * 4) as usize;
        let mut rgba = Vec::with_capacity(row * height as usize);
        for y in 0..height as usize {
            let start = y * bytes_per_row as usize;
            rgba.extend_from_slice(&mapped[start..start + row]);
        }
        drop(mapped);
        buffer.unmap();
        Ok(Image {
            width,
            height,
            rgba,
        })
    }

    fn glyph_entry(&mut self, key: CacheKey) -> Option<(Kind, Entry)> {
        if let Some(hit) = self.glyphs.get(&key) {
            return *hit;
        }
        let image = self.fonts().raster(key);
        let Some(img) = image else {
            self.glyphs.insert(key, None);
            return None;
        };
        let (w, h) = (img.placement.width, img.placement.height);
        let (kind, atlas) = match img.content {
            _ if w == 0 || h == 0 => {
                self.glyphs.insert(key, None);
                return None;
            }
            SwashContent::Mask => (Kind::Mask, &mut self.mask_atlas),
            SwashContent::Color => (Kind::Color, &mut self.color_atlas),
            SwashContent::SubpixelMask => {
                self.glyphs.insert(key, None);
                return None;
            }
        };
        let entry = atlas.insert(
            &self.gpu.device,
            &self.gpu.queue,
            w,
            h,
            img.placement.left,
            img.placement.top,
            &img.data,
        );
        if let Some(e) = entry {
            self.glyphs.insert(key, Some((kind, e)));
            Some((kind, e))
        } else {
            if !self.atlas_full_logged {
                self.atlas_full_logged = true;
                eprintln!("nuce: warning: glyph atlas is full; some glyphs are not drawn");
            }
            None
        }
    }

    #[allow(clippy::too_many_lines)] // one linear pass: scene -> instances -> pass
    fn draw(&mut self, scene: &Scene, size: (u32, u32), scale: f64, target: &wgpu::TextureView) {
        #[allow(clippy::cast_possible_truncation)] // scale factors are small
        let s = scale as f32;
        let mut inst = std::mem::take(&mut self.instances);
        inst.clear();

        for item in &scene.items {
            match item {
                Item::Rect {
                    rect,
                    fill,
                    border,
                    border_width,
                } => {
                    let (x0, y0) = (snap(rect.x * s), snap(rect.y * s));
                    let (x1, y1) = (snap((rect.x + rect.w) * s), snap((rect.y + rect.h) * s));
                    if x1 <= x0 || y1 <= y0 {
                        continue;
                    }
                    let bw = if *border_width > 0.0 {
                        snap(border_width * s).max(1.0)
                    } else {
                        0.0
                    };
                    inst.quad(QuadInstance {
                        rect: [x0, y0, x1 - x0, y1 - y0],
                        fill: fill.to_array(),
                        border: border.to_array(),
                        border_width: bw,
                    });
                }
                Item::Text {
                    x,
                    baseline,
                    text,
                    style,
                } => {
                    let shaped = self.fonts().shape(text, &style.family, style.size * s);
                    let pending = self.fonts().discovery_running();
                    let (ox, oy) = (x * s, snap(baseline * s));
                    for line in &shaped.lines {
                        for g in &line.glyphs {
                            if g.glyph_id == 0 && pending {
                                continue; // fallback fonts are still being discovered
                            }
                            let pg = g.physical((ox, oy + line.baseline), 1.0);
                            let Some((kind, e)) = self.glyph_entry(pg.cache_key) else {
                                continue;
                            };
                            #[allow(clippy::cast_precision_loss)] // pixel coordinates
                            let (gx, gy) = ((pg.x + e.left) as f32, (pg.y - e.top) as f32);
                            inst.glyph(kind, e, gx, gy, style.color);
                        }
                    }
                }
                Item::StyledText {
                    x,
                    baseline,
                    text,
                    family,
                    size: text_size,
                    spans,
                } => self.draw_styled(
                    &mut inst,
                    s,
                    (*x, *baseline),
                    text,
                    family,
                    *text_size,
                    spans,
                ),
                Item::Icon {
                    code_point,
                    bounds,
                    size: icon_size,
                    color,
                } => {
                    let mut utf8 = [0u8; 4];
                    let shaped = self.fonts().shape(
                        code_point.encode_utf8(&mut utf8),
                        codicon::FAMILY,
                        icon_size * s,
                    );
                    let Some(g) = shaped.lines.first().and_then(|l| l.glyphs.first()) else {
                        continue;
                    };
                    let pg = g.physical((0.0, 0.0), 1.0);
                    let Some((kind, e)) = self.glyph_entry(pg.cache_key) else {
                        continue;
                    };
                    // Center the glyph's ink box in the bounds, on whole device pixels.
                    #[allow(clippy::cast_precision_loss)] // pixel sizes
                    let (cx, cy) = (
                        (bounds.x + bounds.w / 2.0) * s - e.w as f32 / 2.0,
                        (bounds.y + bounds.h / 2.0) * s - e.h as f32 / 2.0,
                    );
                    inst.glyph(kind, e, snap(cx), snap(cy), *color);
                }
            }
        }

        let device = &self.gpu.device;
        let queue = &self.gpu.queue;
        queue.write_buffer(
            &self.globals,
            0,
            bytemuck::bytes_of(&Globals {
                #[allow(clippy::cast_precision_loss)] // surface sizes are small
                viewport: [size.0 as f32, size.1 as f32],
                decode_srgb: u32::from(self.decode_srgb),
                pad: 0,
            }),
        );
        self.quad_buf
            .upload(device, queue, bytemuck::cast_slice(&inst.quads));
        self.mask_buf
            .upload(device, queue, bytemuck::cast_slice(&inst.masks));
        self.color_buf
            .upload(device, queue, bytemuck::cast_slice(&inst.colors));

        let rebuild = self.bind_groups.as_ref().is_none_or(|b| {
            b.mask_generation != self.mask_atlas.generation
                || b.color_generation != self.color_atlas.generation
        });
        if rebuild {
            self.bind_groups = Some(BindGroups {
                quad: device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("quad bg"),
                    layout: &self.quad_pipeline.get_bind_group_layout(0),
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.globals.as_entire_binding(),
                    }],
                }),
                mask: device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("mask bg"),
                    layout: &self.mask_pipeline.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.globals.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&self.mask_atlas.view),
                        },
                    ],
                }),
                color: device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("color bg"),
                    layout: &self.color_pipeline.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.globals.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&self.color_atlas.view),
                        },
                    ],
                }),
                mask_generation: self.mask_atlas.generation,
                color_generation: self.color_atlas.generation,
            });
        }
        let groups = self
            .bind_groups
            .as_ref()
            .expect("bind groups were just built");

        let bg = scene.background;
        let channel = |v: u8| {
            let c = f64::from(v) / 255.0;
            if self.decode_srgb {
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            } else {
                c
            }
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: channel(bg.r),
                            g: channel(bg.g),
                            b: channel(bg.b),
                            a: f64::from(bg.a) / 255.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            for batch in &inst.batches {
                let (pipeline, bind_group, buffer) = match batch.kind {
                    Kind::Quad => (&self.quad_pipeline, &groups.quad, &self.quad_buf.buffer),
                    Kind::Mask => (&self.mask_pipeline, &groups.mask, &self.mask_buf.buffer),
                    Kind::Color => (&self.color_pipeline, &groups.color, &self.color_buf.buffer),
                };
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, bind_group, &[]);
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..4, batch.range.clone());
            }
        }
        queue.submit([encoder.finish()]);
        self.instances = inst;
    }
}
