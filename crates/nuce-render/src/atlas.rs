//! Glyph atlas: a shelf-packed texture that grows (doubling) on demand. Eviction is deferred.

/// Where a glyph lives in the atlas and how to place it relative to the pen position.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Entry {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// Horizontal bearing: pixels from the pen position to the bitmap's left edge.
    pub left: i32,
    /// Vertical bearing: pixels from the baseline up to the bitmap's top edge.
    pub top: i32,
}

struct Shelf {
    y: u32,
    height: u32,
    next_x: u32,
}

pub(crate) struct Atlas {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub size: u32,
    format: wgpu::TextureFormat,
    bytes_per_pixel: u32,
    max_size: u32,
    shelves: Vec<Shelf>,
    next_shelf_y: u32,
    /// Incremented whenever the texture is replaced, so bind groups can be rebuilt.
    pub generation: u64,
}

const INITIAL_SIZE: u32 = 512;
const PAD: u32 = 1;

fn make_texture(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    size: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("glyph atlas"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

impl Atlas {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        bytes_per_pixel: u32,
        max_size: u32,
    ) -> Self {
        let max_size = device.limits().max_texture_dimension_2d.min(max_size);
        let (texture, view) = make_texture(device, format, INITIAL_SIZE);
        Self {
            texture,
            view,
            size: INITIAL_SIZE,
            format,
            bytes_per_pixel,
            max_size,
            shelves: Vec::new(),
            next_shelf_y: 0,
            generation: 0,
        }
    }

    fn try_alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let (pw, ph) = (w + PAD, h + PAD);
        if pw > self.size {
            return None;
        }
        for shelf in &mut self.shelves {
            if shelf.height >= ph && shelf.next_x + pw <= self.size {
                let x = shelf.next_x;
                shelf.next_x += pw;
                return Some((x, shelf.y));
            }
        }
        if self.next_shelf_y + ph <= self.size {
            let y = self.next_shelf_y;
            self.next_shelf_y += ph;
            self.shelves.push(Shelf {
                y,
                height: ph,
                next_x: pw,
            });
            return Some((0, y));
        }
        None
    }

    fn grow(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
        if self.size >= self.max_size {
            return false;
        }
        let new_size = (self.size * 2).min(self.max_size);
        let (texture, view) = make_texture(device, self.format, new_size);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_texture(
            self.texture.as_image_copy(),
            texture.as_image_copy(),
            wgpu::Extent3d {
                width: self.size,
                height: self.size,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        self.texture = texture;
        self.view = view;
        self.size = new_size;
        self.generation += 1;
        true
    }

    /// Store a `w`x`h` bitmap (tightly packed) and return its entry; `None` if the atlas is
    /// full at the maximum texture size (eviction is not implemented yet).
    #[allow(clippy::too_many_arguments)] // bitmap + placement + GPU handles, all needed
    pub fn insert(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        w: u32,
        h: u32,
        left: i32,
        top: i32,
        data: &[u8],
    ) -> Option<Entry> {
        let (x, y) = loop {
            if let Some(pos) = self.try_alloc(w, h) {
                break pos;
            }
            if !self.grow(device, queue) {
                return None;
            }
        };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * self.bytes_per_pixel),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        Some(Entry {
            x,
            y,
            w,
            h,
            left,
            top,
        })
    }
}
