//! Pixels on their way into textures. All of it can be done on any thread, so a frame that shows a new picture only
//! binds it: making the texture and filling what the GPU copies from takes longer than drawing the frame.

/// A part of a texture, its rows without a gap between them.
pub(crate) struct Piece<'a> {
    /// Which of the texture's sizes, from the largest.
    pub(crate) level: u32,
    pub(crate) origin: [u32; 2],
    pub(crate) size: [u32; 2],
    pub(crate) row_bytes: u32,
    /// Rows of blocks where the format has them.
    pub(crate) rows: u32,
    pub(crate) data: &'a [u8],
}

/// A texture that shaders sample, of `size` and with `levels` sizes.
pub(crate) fn texture(device: &wgpu::Device, label: &str, format: wgpu::TextureFormat, size: [u32; 2], levels: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: extent(size),
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// Has the GPU copy the pieces into `texture`, all of them from one buffer. What is submitted after this sees them.
pub(crate) fn fill(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture, pieces: &[Piece]) {
    if pieces.is_empty() { return; }
    let mut length = 0;
    let layouts: Vec<_> = pieces.iter().map(|piece| {
        let row = piece.row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let layout = wgpu::TexelCopyBufferLayout { offset: length, bytes_per_row: Some(row), rows_per_image: Some(piece.rows) };
        length += u64::from(row) * u64::from(piece.rows);
        layout
    }).collect();
    let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some("pixels on their way"), size: length, usage: wgpu::BufferUsages::COPY_SRC, mapped_at_creation: true });
    {
        let mut mapped = buffer.get_mapped_range_mut(..).expect("a new buffer is mapped");
        for (piece, layout) in pieces.iter().zip(&layouts) {
            let mut at = layout.offset as usize;
            for row in piece.data.chunks_exact(piece.row_bytes as usize) {
                mapped.slice(at..at + row.len()).copy_from_slice(row);
                at += layout.bytes_per_row.expect("set above") as usize;
            }
        }
    }
    buffer.unmap();
    let mut encoder = device.create_command_encoder(&Default::default());
    for (piece, layout) in pieces.iter().zip(layouts) {
        let origin = wgpu::Origin3d { x: piece.origin[0], y: piece.origin[1], z: 0 };
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout },
            wgpu::TexelCopyTextureInfo { texture, mip_level: piece.level, origin, aspect: wgpu::TextureAspect::All },
            extent(piece.size),
        );
    }
    queue.submit([encoder.finish()]);
}

fn extent([width, height]: [u32; 2]) -> wgpu::Extent3d {
    wgpu::Extent3d { width, height, depth_or_array_layers: 1 }
}
