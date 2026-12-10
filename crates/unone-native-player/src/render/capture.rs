//! Drawing the frame again into an offscreen texture and saving it as a PNG.
use super::{Gpu, R, Renderer};

impl Renderer {
    /// Draw the last prepared frame offscreen and write it to `path` as an
    /// RGBA PNG. If that prepare failed part way (the app captures an end
    /// frame on failure), the capture draws what it reached: this frame's
    /// sprites and early batches, last frame's particles, lighting, camera,
    /// projected geometry and UI.
    pub fn capture(&mut self, path: &std::path::Path) -> R<()> {
        let readback = Readback::new(&self.gpu);
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        self.draw(&mut encoder, &readback.view);
        let pixels = readback.finish(&self.gpu, encoder)?;
        write_png(path, self.gpu.config.width, self.gpu.config.height, &pixels)
    }
}

/// A surface-sized texture to draw into and the buffer it is copied to.
struct Readback {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    buffer: wgpu::Buffer,
    /// Bytes per buffer row: a texel row padded to wgpu's 256-byte alignment.
    stride: u32,
    size: wgpu::Extent3d,
}

impl Readback {
    fn new(gpu: &Gpu) -> Self {
        let width = gpu.config.width;
        let height = gpu.config.height;
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("native-capture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: gpu.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let stride = (width * 4).div_ceil(256) * 256;
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: stride as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self { texture, view, buffer, stride, size }
    }

    /// Copy what `encoder` drew back to the CPU: tightly packed RGBA rows.
    fn finish(self, gpu: &Gpu, mut encoder: wgpu::CommandEncoder) -> R<Vec<u8>> {
        let Self { texture, buffer, stride, size, .. } = self;
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(size.height),
                },
            },
            size,
        );
        let submission = gpu.queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |v| {
            let _ = tx.send(v);
        });
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(std::time::Duration::from_secs(10)),
            })
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(std::time::Duration::from_secs(1))
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let mapped = buffer
            .slice(..)
            .get_mapped_range()
            .map_err(|e| e.to_string())?;
        let mut pixels = Vec::new();
        for row in mapped.chunks_exact(stride as usize) {
            pixels.extend_from_slice(&row[..size.width as usize * 4]);
        }
        drop(mapped);
        buffer.unmap();
        if matches!(
            gpu.config.format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        ) {
            for p in pixels.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
        }
        Ok(pixels)
    }
}

fn write_png(path: &std::path::Path, width: u32, height: u32, pixels: &[u8]) -> R<()> {
    let mut encoder = png::Encoder::new(
        std::fs::File::create(path).map_err(|e| e.to_string())?,
        width,
        height,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .map_err(|e| e.to_string())?
        .write_image_data(pixels)
        .map_err(|e| e.to_string())?;
    Ok(())
}
