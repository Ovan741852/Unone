//! How fast the GPU runs: a small work that is always the same, done after a timed frame and timed by itself.
//!
//! A GPU with little to do slows its clock to save power, a phone's so far that a light frame takes nearly as long as a
//! heavy one. A frame's milliseconds say what it needs only next to this work's.
use std::sync::{Arc, OnceLock};

/// About a tenth of a millisecond of one core.
const ROUNDS: u32 = 5000;
const WIDTH: u32 = 32;

type Work = (wgpu::ComputePipeline, wgpu::BindGroup);

pub(super) struct Gauge(Arc<OnceLock<Work>>);

impl Gauge {
    /// Its program is built beside the frames; until then it does nothing. None where the adapter runs no such work.
    pub(super) fn new(device: &wgpu::Device) -> Option<Self> {
        let limits = device.limits();
        if limits.max_compute_invocations_per_workgroup < WIDTH || limits.max_storage_buffers_per_shader_stage == 0 {
            return None;
        }
        let made = Arc::new(OnceLock::new());
        let (slot, device) = (made.clone(), device.clone());
        std::thread::Builder::new().name("unone-gauge".into()).spawn(move || { slot.get_or_init(|| build(&device)); }).ok()?;
        Some(Self(made))
    }

    /// Writes when it began and ended at `at` and after. Whether there was anything to run.
    pub(super) fn run(&self, encoder: &mut wgpu::CommandEncoder, queries: &wgpu::QuerySet, at: u32) -> bool {
        let Some((pipeline, group)) = self.0.get() else { return false };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gauge"),
            timestamp_writes: Some(wgpu::ComputePassTimestampWrites { query_set: queries, beginning_of_pass_write_index: Some(at), end_of_pass_write_index: Some(at + 1) }),
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
        true
    }
}

/// Each round needs the one before, so the time is the clock's alone, however many cores there are.
fn build(device: &wgpu::Device) -> Work {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("gauge"), source: wgpu::ShaderSource::Wgsl(format!("
        @group(0) @binding(0) var<storage, read_write> kept: array<u32, {WIDTH}>;
        @compute @workgroup_size({WIDTH}) fn main(@builtin(local_invocation_index) i: u32) {{
            var x = kept[i] + i;
            for (var n = 0u; n < {ROUNDS}u; n++) {{ x = x * 1664525u + 1013904223u; x ^= x >> 13u; }}
            kept[i] = x;
        }}").into()) });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("gauge"), layout: None, module: &module, entry_point: Some("main"), compilation_options: Default::default(), cache: None });
    let kept = device.create_buffer(&wgpu::BufferDescriptor { label: Some("gauge"), size: u64::from(WIDTH) * 4, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gauge"), layout: &pipeline.get_bind_group_layout(0), entries: &[wgpu::BindGroupEntry { binding: 0, resource: kept.as_entire_binding() }] });
    (pipeline, group)
}

#[cfg(test)]
mod tests {
    use crate::render::clock::{GAUGE, GpuClock};

    #[test]
    #[ignore = "requires a native GPU; run explicitly on a verified host"]
    fn the_same_work_is_timed_after_a_frame_and_is_not_part_of_it() {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let wanted = wgpu::DeviceDescriptor { required_features: GpuClock::FEATURE, ..Default::default() };
        let (device, queue) = pollster::block_on(adapter.request_device(&wanted)).unwrap();
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None, size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::RENDER_ATTACHMENT, view_formats: &[] });
        let view = target.create_view(&Default::default());
        let mut clock = GpuClock::default();
        clock.start(&device, &queue);
        let (mut gauged, begun) = (Vec::new(), std::time::Instant::now());
        while gauged.len() < 8 {
            assert!(begun.elapsed().as_secs() < 20, "{gauged:?}");
            clock.begin(true);
            let mut encoder = device.create_command_encoder(&Default::default());
            drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None, timestamp_writes: clock.pass("world"), depth_stencil_attachment: None, occlusion_query_set: None, multiview_mask: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, depth_slice: None, resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })] }));
            queue.submit([encoder.finish()]);
            clock.submitted(&device, &queue);
            std::thread::sleep(std::time::Duration::from_millis(5));
            gauged.extend(clock.times(&device, &queue).iter().filter_map(|frame| Some((*frame.get(GAUGE)?, *frame.get("frame")?))));
        }
        assert!(gauged.iter().all(|(gauge, frame)| *gauge > 0.001 && *gauge < 20. && *frame < 20.), "{gauged:?}");
    }
}
