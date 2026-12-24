//! Pictures of held groups are decoded on a thread of their own, so a page
//! that is prepared ahead costs the frames before it only the uploads.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::mpsc::{Receiver, Sender, channel},
};

use super::{R, texture_decode::{Pixels, read_texture}};

/// Pictures handed to the thread at once; each waits for its upload as pixels.
const QUEUE: usize = 4;
/// Finished pictures nobody came for (their group was released) beyond this many are dropped.
const UNCLAIMED: usize = 16;

/// A decoded picture: its size, GPU bytes and pixels.
pub(super) type Decoded = ((u32, u32), u64, Option<Pixels>);

pub(super) struct DecodeAhead {
    /// None when the thread could not start.
    jobs: Option<Sender<(String, Vec<u8>, u64)>>,
    results: Receiver<(String, R<Decoded>)>,
    pending: BTreeSet<String>,
    done: BTreeMap<String, R<Decoded>>,
}

impl DecodeAhead {
    pub(super) fn new(features: wgpu::Features, max_side: u32) -> Self {
        let (jobs, work) = channel::<(String, Vec<u8>, u64)>();
        let (send, results) = channel();
        // Ends with the renderer, when `jobs` is dropped.
        let started = std::thread::Builder::new().name("unone-pictures".into()).spawn(move || {
            for (id, bytes, max_bytes) in work {
                let decoded = read_texture(&bytes, features, max_bytes, max_side);
                if send.send((id, decoded)).is_err() { return; }
            }
        });
        let jobs = started.is_ok().then_some(jobs);
        Self { jobs, results, pending: BTreeSet::new(), done: BTreeMap::new() }
    }

    pub(super) fn available(&self) -> bool {
        self.jobs.is_some()
    }

    /// The decoded picture `id` once it is there; until then its decode is queued when there is room.
    /// Over `max_bytes` it comes without pixels.
    pub(super) fn take<'a>(&mut self, id: &str, max_bytes: u64, bytes: impl FnOnce() -> R<&'a [u8]>) -> R<Option<Decoded>> {
        while let Ok((id, decoded)) = self.results.try_recv() {
            self.pending.remove(&id);
            if self.done.len() >= UNCLAIMED { self.done.clear(); }
            self.done.insert(id, decoded);
        }
        if let Some(decoded) = self.done.remove(id) { return decoded.map(Some); }
        if self.pending.contains(id) || self.pending.len() >= QUEUE { return Ok(None); }
        let bytes = bytes()?;
        match &self.jobs {
            Some(jobs) if jobs.send((id.to_owned(), bytes.to_vec(), max_bytes)).is_ok() => { self.pending.insert(id.to_owned()); }
            _ => self.jobs = None,
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_arrive_later_and_a_broken_one_says_why() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(6, 4, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let mut ahead = DecodeAhead::new(wgpu::Features::empty(), 4096);
        let mut wait = |id: &str, bytes: &[u8]| loop {
            match ahead.take(id, u64::MAX, || Ok(bytes)) {
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(1)),
                other => return other.map(Option::unwrap),
            }
        };
        let (size, bytes, pixels) = wait("a", &png).unwrap();
        assert_eq!((size, bytes, pixels.is_some()), ((6, 4), 96, true));
        assert!(wait("b", b"not a picture").is_err());
        assert!(ahead.take("c", 1, || Err("gone".into())).is_err());
        for id in ["1", "2", "3", "4", "5", "6"] { assert!(ahead.take(id, 1, || Ok(&png)).unwrap().is_none()); }
        assert!(ahead.pending.len() <= QUEUE);
    }
}
