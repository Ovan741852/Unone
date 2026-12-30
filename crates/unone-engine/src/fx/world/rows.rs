//! The numbers hosts draw live pieces from: a row per slot, and a block of places per moved piece. What observations
//! hash of effects is the same numbers.
use super::super::layout::*;
use super::{CompiledKind, Piece};
use crate::Vec3;
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

/// Where a moved piece's point was, by age, oldest first.
#[derive(Debug, Clone, Default)]
struct Record {
    places: VecDeque<(f64, Vec3)>,
}

/// Per kind: how many pieces live, and a hash of their inputs.
pub type Observed = BTreeMap<String, (usize, String)>;

/// f32 little-endian arrays; each is shared until it changes, so a host copies it only when its revision moves.
#[derive(Debug, Default)]
pub struct FxDrawBytes {
    pub program_revision: u64,
    /// The compiled table: its directory, then every part's block (fx/layout.rs). Changes with `program_revision`.
    pub texels: Arc<[u8]>,
    /// Changes whenever a row, record or member list does.
    pub revision: u64,
    /// `layout::ROW_FLOATS` per slot; a free slot is zeros.
    pub rows: Arc<[u8]>,
    /// `layout::FX_RECORD` entries of (age, x, y, z) per record.
    pub records: Arc<[u8]>,
    /// Per kind (first, count) into the list that follows, then the slots of each kind's pieces.
    pub members: Arc<[u8]>,
    encoded: std::sync::OnceLock<[String; 4]>,
}

impl FxDrawBytes {
    /// Base64 of texels, rows, records and members for hosts without memory views, encoded once per revision.
    pub fn encoded(&self) -> &[String; 4] {
        self.encoded.get_or_init(|| {
            use base64::Engine as _;
            let engine = &base64::engine::general_purpose::STANDARD;
            [engine.encode(&self.texels), engine.encode(&self.rows), engine.encode(&self.records), engine.encode(&self.members)]
        })
    }
}

/// Every change raises `revision`; what is built from the rows is kept until then.
#[derive(Debug, Clone, Default)]
pub(super) struct Rows {
    /// One row of `ROW_FLOATS` per slot.
    rows: Vec<f32>,
    records: Vec<Option<Record>>,
    /// One block of `FX_RECORD * 4` floats per record.
    record_rows: Vec<f32>,
    revision: u64,
    /// `observed` as of a revision, so an unchanged frame does not hash every row again.
    observed: RefCell<Option<(u64, Observed)>>,
    bytes: RefCell<Option<Arc<FxDrawBytes>>>,
}

impl Rows {
    pub fn clear(&mut self) {
        self.rows.clear();
        self.records.clear();
        self.record_rows.clear();
        self.revision += 1;
    }

    pub fn add_slot(&mut self) {
        self.records.push(None);
        self.rows.extend(std::iter::repeat_n(0.0, ROW_FLOATS));
    }

    /// The slot's piece is gone, with its record.
    pub fn free(&mut self, slot: usize, record: Option<usize>) {
        if let Some(record) = record {
            self.records[record] = None;
        }
        self.rows[slot * ROW_FLOATS..(slot + 1) * ROW_FLOATS].fill(0.0);
        self.revision += 1;
    }

    pub fn write(&mut self, slot: usize, piece: &Piece, kind: &CompiledKind) {
        let row = &mut self.rows[slot * ROW_FLOATS..(slot + 1) * ROW_FLOATS];
        let (born_hi, born_lo) = split(piece.born);
        let record_len = piece.record.and_then(|r| self.records[r].as_ref()).map_or(0, |r| r.places.len());
        let values: [f64; 20] = [
            f64::from(born_hi),
            f64::from(born_lo),
            piece.life.unwrap_or(-1.0),
            f64::from(piece.seed),
            piece.finished.unwrap_or(-1.0),
            0.0,
            kind.fade_in,
            kind.fade_out,
            piece.point.x,
            piece.point.y,
            piece.point.z,
            piece.facing,
            piece.birth_point.x,
            piece.birth_point.y,
            piece.birth_point.z,
            piece.birth_facing,
            kind.clock as f64,
            piece.kind as f64,
            piece.record.map_or(-1.0, |r| r as f64),
            record_len as f64,
        ];
        for (out, value) in row.iter_mut().zip(values) {
            *out = value as f32;
        }
        for (out, value) in row[20..].iter_mut().zip(piece.params.iter().chain(std::iter::repeat(&0.0))) {
            *out = *value as f32;
        }
        self.revision += 1;
    }

    /// Starts to record where the slot's piece goes, from `place`, where it stood from birth until `age`.
    pub fn start_record(&mut self, slot: usize, age: f64, place: Vec3) -> usize {
        let record = match self.records.iter().position(Option::is_none) {
            Some(free) => free,
            None => {
                self.records.push(None);
                self.records.len() - 1
            }
        };
        let mut places = VecDeque::new();
        places.push_back((0.0, place));
        if age > 0.0 {
            places.push_back((age, place));
        }
        self.records[record] = Some(Record { places });
        let needed = self.records.len() * FX_RECORD * 4;
        if self.record_rows.len() < needed {
            self.record_rows.resize(needed, 0.0);
        }
        self.write_record(slot, record);
        record
    }

    /// The slot's piece is at `point` at `age`.
    pub fn note(&mut self, slot: usize, index: usize, age: f64, point: Vec3) {
        let Some(record) = self.records[index].as_mut() else { return };
        match record.places.back_mut() {
            Some((last, place)) if *last >= age => *place = point,
            _ => record.places.push_back((age, point)),
        }
        while record.places.len() > FX_RECORD {
            record.places.pop_front();
        }
        self.write_record(slot, index);
    }

    fn write_record(&mut self, slot: usize, index: usize) {
        let Some(record) = &self.records[index] else { return };
        let block = &mut self.record_rows[index * FX_RECORD * 4..(index + 1) * FX_RECORD * 4];
        for (k, (age, place)) in record.places.iter().enumerate() {
            block[k * 4..k * 4 + 4].copy_from_slice(&[*age as f32, place.x as f32, place.y as f32, place.z as f32]);
        }
        let len = record.places.len() as f32;
        self.rows[slot * ROW_FLOATS + 19] = len;
        self.revision += 1;
    }

    /// Per kind: alive count and a hash of every live piece's row and record, so observation digests cover effects
    /// without listing pieces.
    pub fn observed(&self, kinds: &[CompiledKind], alive: &[VecDeque<usize>], record_of: impl Fn(usize) -> Option<usize>) -> Observed {
        if let Some((revision, observed)) = &*self.observed.borrow()
            && *revision == self.revision
        {
            return observed.clone();
        }
        let out = self.hash(kinds, alive, record_of);
        *self.observed.borrow_mut() = Some((self.revision, out.clone()));
        out
    }

    fn hash(&self, kinds: &[CompiledKind], alive: &[VecDeque<usize>], record_of: impl Fn(usize) -> Option<usize>) -> Observed {
        let mut out = BTreeMap::new();
        for (index, kind) in kinds.iter().enumerate() {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            let mut feed = |value: f32| {
                for byte in value.to_bits().to_le_bytes() {
                    hash ^= u64::from(byte);
                    hash = hash.wrapping_mul(0x0100_0000_01b3);
                }
            };
            for slot in &alive[index] {
                for value in &self.rows[slot * ROW_FLOATS..(slot + 1) * ROW_FLOATS] {
                    feed(*value);
                }
                if let Some(record) = record_of(*slot) {
                    for value in &self.record_rows[record * FX_RECORD * 4..(record + 1) * FX_RECORD * 4] {
                        feed(*value);
                    }
                }
            }
            out.insert(kind.name.clone(), (alive[index].len(), format!("{hash:016x}")));
        }
        out
    }

    /// What a host copies, built again only after a change. `alive` has the slots of each kind's pieces, oldest first.
    pub fn bytes(&self, program_revision: u64, texels: &Arc<[u8]>, alive: &[VecDeque<usize>]) -> Arc<FxDrawBytes> {
        let current = self
            .bytes
            .borrow()
            .as_ref()
            .filter(|bytes| bytes.revision == self.revision && bytes.program_revision == program_revision)
            .cloned();
        current.unwrap_or_else(|| {
            let floats = |values: &[f32]| -> Arc<[u8]> { values.iter().flat_map(|v| v.to_le_bytes()).collect() };
            // Per kind its first place in the list and its count, then the slots of its pieces, oldest first.
            let kinds = alive.len();
            let mut members = Vec::with_capacity(2 * kinds + alive.iter().map(VecDeque::len).sum::<usize>());
            let mut at = 0;
            for slots in alive {
                members.extend([at as f32, slots.len() as f32]);
                at += slots.len();
            }
            for slots in alive {
                members.extend(slots.iter().map(|slot| *slot as f32));
            }
            let bytes = Arc::new(FxDrawBytes {
                program_revision: program_revision,
                texels: texels.clone(),
                revision: self.revision,
                rows: floats(&self.rows),
                records: floats(&self.record_rows),
                members: floats(&members),
                encoded: std::sync::OnceLock::new(),
            });
            *self.bytes.borrow_mut() = Some(bytes.clone());
            bytes
        })
    }
}
