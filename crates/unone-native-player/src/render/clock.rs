//! How long the GPU spends on each pass of a frame, for reports (`--gpu-times`).
use super::gauge::Gauge;
use std::{cell::RefCell, collections::BTreeMap, sync::{Arc, atomic::{AtomicU8, Ordering}}};

/// Passes timed in one frame, and the gauge after them; later ones go untimed.
const PASSES: u32 = 31;
const QUERIES: u32 = (PASSES + 1) * 2;
const BYTES: u64 = QUERIES as u64 * 8;
/// The time until only the last pass is left, which paints the screen itself. The world keeps its pace by it: a busy GPU starts on
/// a frame's corners while it paints the one before, so that the time of all passes is longer than what one frame costs.
pub(super) const UNTIL_SCREEN: &str = "until_screen";
/// The name the gauge's time goes by.
pub(super) const GAUGE: &str = "gauge";
/// Frames whose times are still on their way; with so many under way a frame goes untimed.
const UNDER_WAY: usize = 6;
/// A timed frame's way: the GPU draws it, its times are read, they are here or never will be.
const DRAWING: u8 = 0;
const DRAWN: u8 = 1;
const READING: u8 = 2;
const READY: u8 = 3;
const FAILED: u8 = 4;

/// Off unless the run asked for GPU times and the adapter can take them: then it hands out no timestamps.
#[derive(Default)]
pub(super) struct GpuClock {
    timer: Option<Timer>,
}

struct Timer {
    /// `QUERIES` for each place.
    queries: wgpu::QuerySet,
    gauge: Option<Gauge>,
    /// Nanoseconds of one tick.
    period: f64,
    /// This frame's passes, in the order they began; None when it is not timed.
    passes: RefCell<Option<Vec<&'static str>>>,
    /// Oldest first.
    under_way: Vec<Frame>,
    /// The places no frame on its way has; the last one is the next timed frame's.
    idle: Vec<Place>,
}

/// Where the times of one frame are written and read.
struct Place {
    first: u32,
    resolved: wgpu::Buffer,
    read: wgpu::Buffer,
}

impl Place {
    fn new(device: &wgpu::Device, at: usize) -> Self {
        let buffer = |usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some("pass times"), size: BYTES, usage, mapped_at_creation: false });
        Self {
            first: at as u32 * QUERIES,
            resolved: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            read: buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
        }
    }
}

struct Frame {
    place: Place,
    passes: Vec<&'static str>,
    gauged: bool,
    state: Arc<AtomicU8>,
}

impl GpuClock {
    pub(super) const FEATURE: wgpu::Features = wgpu::Features::TIMESTAMP_QUERY;

    /// Runs when the device was made with `FEATURE`.
    pub(super) fn start(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self.timer.is_some() {
            return;
        }
        self.timer = device.features().contains(Self::FEATURE).then(|| Timer {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("pass times"), ty: wgpu::QueryType::Timestamp, count: QUERIES * UNDER_WAY as u32 }),
            gauge: Gauge::new(device),
            period: f64::from(queue.get_timestamp_period()),
            passes: RefCell::default(),
            under_way: Vec::new(),
            idle: (0..UNDER_WAY).map(|at| Place::new(device, at)).collect(),
        });
    }

    /// A frame starts, `timed` or not: whatever was drawn and never closed (a capture) is not part of it.
    pub(super) fn begin(&self, timed: bool) {
        if let Some(timer) = &self.timer {
            *timer.passes.borrow_mut() = (timed && !timer.idle.is_empty()).then(Vec::new);
        }
    }

    /// The timestamps of the pass about to begin. Passes of one name add up.
    pub(super) fn pass(&self, name: &'static str) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let timer = self.timer.as_ref()?;
        let first = timer.idle.last()?.first;
        let mut passes = timer.passes.borrow_mut();
        let passes = passes.as_mut()?;
        let at = passes.len() as u32 * 2;
        if at >= PASSES * 2 {
            return None;
        }
        passes.push(name);
        Some(wgpu::RenderPassTimestampWrites { query_set: &timer.queries, beginning_of_pass_write_index: Some(first + at), end_of_pass_write_index: Some(first + at + 1) })
    }

    /// The frame is on its way to the GPU, and the gauge goes after it. The times are asked for once both are done: asked for
    /// at once, the pass that paints the window's own picture has no end yet on Metal, and a page has no other.
    pub(super) fn submitted(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let Some(timer) = &mut self.timer else { return };
        let passes = timer.passes.take().unwrap_or_default();
        if passes.is_empty() {
            return;
        }
        let Some(place) = timer.idle.pop() else { return };
        let mut encoder = device.create_command_encoder(&Default::default());
        let end = place.first + passes.len() as u32 * 2;
        let gauged = timer.gauge.as_ref().is_some_and(|gauge| gauge.run(&mut encoder, &timer.queries, end));
        queue.submit([encoder.finish()]);
        let state = Arc::new(AtomicU8::new(DRAWING));
        let told = state.clone();
        queue.on_submitted_work_done(move || told.store(DRAWN, Ordering::Release));
        timer.under_way.push(Frame { place, passes, gauged, state });
    }

    /// How many frames were timed whose times have not come back.
    pub(super) fn under_way(&self) -> usize {
        self.timer.as_ref().map_or(0, |timer| timer.under_way.len())
    }

    /// The times of the frames that have come back since the last call, in milliseconds, "frame" from the first pass's start to the last one's end and `GAUGE` after it.
    pub(super) fn times(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<BTreeMap<&'static str, f64>> {
        let Some(timer) = &mut self.timer else { return Vec::new() };
        let _ = device.poll(wgpu::PollType::Poll);
        for frame in timer.under_way.iter().filter(|frame| frame.state.load(Ordering::Acquire) == DRAWN) {
            frame.read(device, queue, &timer.queries);
        }
        let mut frames = Vec::new();
        while timer.under_way.first().is_some_and(|frame| matches!(frame.state.load(Ordering::Acquire), READY | FAILED)) {
            let frame = timer.under_way.remove(0);
            frames.extend(frame.times(timer.period));
            timer.idle.push(frame.place);
        }
        frames
    }
}

impl Frame {
    /// Has the times brought to where they can be read.
    fn read(&self, device: &wgpu::Device, queue: &wgpu::Queue, queries: &wgpu::QuerySet) {
        let Place { first, resolved, read } = &self.place;
        let written = self.passes.len() as u32 * 2 + if self.gauged { 2 } else { 0 };
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.resolve_query_set(queries, *first..first + written, resolved, 0);
        encoder.copy_buffer_to_buffer(resolved, 0, read, 0, BYTES);
        queue.submit([encoder.finish()]);
        self.state.store(READING, Ordering::Release);
        let told = self.state.clone();
        read.slice(..).map_async(wgpu::MapMode::Read, move |result| told.store(if result.is_ok() { READY } else { FAILED }, Ordering::Release));
    }

    fn times(&self, period: f64) -> Option<BTreeMap<&'static str, f64>> {
        if self.state.load(Ordering::Acquire) == FAILED {
            return None;
        }
        let read = &self.place.read;
        let ticks: Option<Vec<u64>> = read.slice(..).get_mapped_range().ok()
            .map(|bytes| bytes.chunks_exact(8).map(|tick| u64::from_le_bytes(tick.try_into().expect("eight bytes"))).collect());
        read.unmap();
        let ticks = ticks?;
        let (passes, gauge) = ticks.split_at(self.passes.len() * 2);
        let mut times = spans(&self.passes, passes, period)?;
        if let (true, [from, to, ..]) = (self.gauged, gauge) && from < to {
            times.insert(GAUGE, (to - from) as f64 * period / 1e6);
        }
        Some(times)
    }
}

/// The time of each pass and of the whole frame, in milliseconds. A GPU works on the next pass's corners while it still
/// paints this one, so a pass counts from where the one before it ended. A pass without an end is left out.
fn spans(passes: &[&'static str], ticks: &[u64], period: f64) -> Option<BTreeMap<&'static str, f64>> {
    let ms = |from: u64, to: u64| to.saturating_sub(from) as f64 * period / 1e6;
    let mut ran: Vec<_> = passes.iter().zip(ticks.chunks_exact(2)).map(|(name, pass)| (*name, pass[0], pass[1]))
        .filter(|(_, from, to)| *from > 0 && to > from).collect();
    ran.sort_by_key(|(_, _, to)| *to);
    let start = ran.iter().map(|(_, from, _)| *from).min()?;
    let until = ran.iter().rev().nth(1).map(|(_, _, to)| *to);
    let (mut times, mut before) = (BTreeMap::new(), start);
    for (name, from, to) in ran {
        *times.entry(name).or_insert(0.) += ms(from.max(before), to);
        before = to;
    }
    times.insert("frame", ms(start, before));
    if let Some(until) = until {
        times.insert(UNTIL_SCREEN, ms(start, until));
    }
    Some(times)
}

#[cfg(test)]
mod tests {
    use super::{UNTIL_SCREEN, spans};

    #[test]
    fn a_pass_counts_from_the_end_of_the_one_before_and_one_name_adds_up() {
        let times = spans(&["world", "bloom", "bloom"], &[1000, 3000, 1200, 3500, 3600, 4000, 9999], 1000.).unwrap();
        assert_eq!(times, [("world", 2.), ("bloom", 0.9), ("frame", 3.), (UNTIL_SCREEN, 2.5)].into());
    }

    #[test]
    fn a_pass_without_an_end_is_left_out() {
        assert_eq!(spans(&["world", "ui"], &[1000, 3000, 2000, 1500], 1000.).unwrap(), [("world", 2.), ("frame", 2.)].into());
        assert!(spans(&["world"], &[0, 0], 1.).is_none());
        assert!(spans(&[], &[], 1.).is_none());
    }
}
