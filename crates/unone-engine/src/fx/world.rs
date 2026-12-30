//! Live pieces, the clocks they age on, and the rows the Web player draws them from.
use super::compile::{CompiledKind, FxProgram, Life};
use super::def::{FxKind, FxSettings, FxUp};
use super::eval::{self, Frame, Instance, Table};
use super::layout::*;
use crate::Vec3;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Clock {
    pub time: f64,
    pub rate: f64,
}

#[derive(Debug, Clone)]
struct Piece {
    kind: usize,
    /// Its clock's time at birth.
    born: f64,
    life: Option<f64>,
    /// The age `finish` was called at.
    finished: Option<f64>,
    point: Vec3,
    facing: f64,
    birth_point: Vec3,
    birth_facing: f64,
    params: Vec<f64>,
    seed: u32,
    /// Order of birth among all pieces, for making room.
    serial: u64,
    record: Option<usize>,
}

/// Where a moved piece's point was, by age, oldest first.
#[derive(Debug, Clone, Default)]
struct Record {
    places: VecDeque<(f64, Vec3)>,
}

/// What `api.fx.emit` and `update` take.
#[derive(Debug, Clone, Default)]
pub struct FxInputs {
    pub at: Option<Vec3>,
    pub facing: Option<f64>,
    pub params: Vec<(String, Vec<f64>)>,
    pub seed: Option<u64>,
}

/// A piece at an age, as `api.fx.sample` reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct FxSample {
    pub age: f64,
    pub ended_at: Option<f64>,
    pub fade: f64,
    /// Per part: its point, the channels its shape reads, by name, and a span ribbon's stations when the CPU can place
    /// them (with a jag, or with no bend): those of its first instance.
    #[allow(clippy::type_complexity)]
    pub parts: BTreeMap<String, (Vec3, BTreeMap<&'static str, f64>, Option<Vec<Vec3>>)>,
}

/// Per kind: how many pieces live, and a hash of their inputs.
type Observed = BTreeMap<String, (usize, String)>;

#[derive(Debug, Clone, Default)]
pub(crate) struct FxWorld {
    kinds: crate::Shared<BTreeMap<String, FxKind>>,
    program: Arc<FxProgram>,
    settings: FxSettings,
    clocks: Vec<Clock>,
    slots: Vec<Option<Piece>>,
    generations: Vec<u32>,
    free: Vec<usize>,
    alive: Vec<VecDeque<usize>>,
    seeds: Vec<u64>,
    dropped: Vec<u64>,
    serial: u64,
    /// One row of `ROW_FLOATS` per slot.
    rows: Vec<f32>,
    records: Vec<Option<Record>>,
    /// One block of `FX_RECORD * 4` floats per record.
    record_rows: Vec<f32>,
    /// Rises on every change to rows, records or the kinds' members.
    revision: u64,
    /// Rises when the kinds change.
    program_revision: u64,
    /// Kinds that overflowed since the last call to `take_warnings`.
    warnings: Vec<String>,
    warned: Vec<bool>,
    /// `observed` as of `revision`, so an unchanged frame does not hash every row again.
    observed_cache: std::cell::RefCell<Option<(u64, Observed)>>,
    /// The table as little-endian bytes, made once per set of kinds.
    texel_bytes: Arc<[u8]>,
    draw_cache: std::cell::RefCell<Option<Arc<FxDrawBytes>>>,
}

/// What a host draws effects from (the official Web player): this frame's clocks and the bytes below.
#[derive(Debug, Clone)]
pub struct FxDraw {
    pub z_up: bool,
    /// Each clock's time in seconds, in the table's clock order (0 is "engine").
    pub clocks: Vec<f64>,
    pub bytes: Arc<FxDrawBytes>,
}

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

fn invalid(message: impl std::fmt::Display) -> String {
    format!("FX_INVALID: {message}")
}

fn finite_vec(v: Vec3, what: &str) -> Result<Vec3, String> {
    if [v.x, v.y, v.z].iter().all(|n| n.is_finite() && n.abs() <= 1.0e7) { Ok(v) } else { Err(invalid(format!("{what} must be finite"))) }
}

impl FxWorld {
    /// Replaces the kinds; every live piece ends, as a new scene would end them. Kinds were checked when the scene was.
    /// The scene's effect kinds, as every observation shares them.
    pub fn kinds(&self) -> &crate::Shared<BTreeMap<String, FxKind>> {
        &self.kinds
    }

    /// The clocks the kinds name, "engine" first.
    pub fn clock_names(&self) -> &[String] {
        &self.program.clocks
    }

    /// What the project declares.
    pub fn set_settings(&mut self, settings: FxSettings) {
        self.settings = settings;
    }

    pub fn set_kinds(&mut self, kinds: BTreeMap<String, FxKind>, shaders: &BTreeMap<String, crate::ShaderMaterialDefinition>) {
        let program = super::compile::compile(&kinds, shaders).unwrap_or_default();
        let count = program.kinds.len();
        self.clocks = program.clocks.iter().map(|_| Clock { time: 0.0, rate: 1.0 }).collect();
        self.kinds = crate::Shared::new(kinds);
        self.program = Arc::new(program);
        self.slots.clear();
        self.generations.clear();
        self.free.clear();
        self.alive = vec![VecDeque::new(); count];
        self.seeds = vec![0; count];
        self.dropped = vec![0; count];
        self.warned = vec![false; count];
        self.rows.clear();
        self.records.clear();
        self.record_rows.clear();
        self.texel_bytes = self.program.texels.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        self.revision += 1;
        self.program_revision += 1;
    }

    fn z_up(&self) -> bool {
        self.settings.up == FxUp::Z
    }

    fn kind(&self, name: &str) -> Result<usize, String> {
        self.program.by_name.get(name).copied().ok_or_else(|| {
            let known: Vec<&str> = self.program.by_name.keys().map(String::as_str).collect();
            format!(
                "FX_KIND_UNKNOWN: \"{name}\" is not in scene.fx_kinds; declared: {}",
                if known.is_empty() { "none".into() } else { known.join(", ") }
            )
        })
    }

    fn clock_index(&self, name: &str) -> Result<usize, String> {
        if self.program.kinds.is_empty() {
            return Err("FX_KIND_UNKNOWN: the scene declares no fx_kinds, so it has no effect clocks".into());
        }
        self.program
            .clocks
            .iter()
            .position(|c| c == name)
            .ok_or_else(|| format!("FX_CLOCK_UNKNOWN: no kind names the clock \"{name}\"; clocks: {}", self.program.clocks.join(", ")))
    }

    pub fn time(&self, name: &str) -> Result<f64, String> {
        Ok(self.clocks[self.clock_index(name)?].time)
    }

    pub fn set_clock(&mut self, name: &str, rate: Option<f64>, time: Option<f64>) -> Result<(), String> {
        let index = self.clock_index(name)?;
        if let Some(rate) = rate {
            if !rate.is_finite() || !(0.0..=100.0).contains(&rate) {
                return Err(invalid("a clock's rate is 0 (paused) to 100"));
            }
            self.clocks[index].rate = rate;
        }
        if let Some(time) = time {
            if !time.is_finite() || time.abs() > 1.0e9 {
                return Err(invalid("a clock's time must be finite"));
            }
            self.clocks[index].time = time;
        }
        Ok(())
    }

    /// One fixed frame: clocks move, moved pieces note where they are, ended pieces go and their `then` kinds come.
    pub fn advance(&mut self, seconds: f64) {
        if self.program.kinds.is_empty() {
            return;
        }
        for clock in &mut self.clocks {
            clock.time += seconds * clock.rate;
        }
        let mut ended = Vec::new();
        for slot in 0..self.slots.len() {
            let Some(piece) = &self.slots[slot] else { continue };
            let kind = &self.program.kinds[piece.kind];
            let age = self.clocks[kind.clock].time - piece.born;
            if let Some((_, end)) = eval::death(piece.life, piece.finished, kind.fade_out)
                && age >= end
            {
                ended.push((slot, piece.finished.is_none().then_some(kind.then).flatten()));
                continue;
            }
            if let (Some(record), None) = (piece.record, piece.finished) {
                let point = piece.point;
                self.note(record, age, point);
                self.write_record(slot);
            }
        }
        for (slot, then) in ended {
            let piece = self.slots[slot].clone().expect("live piece");
            self.release(slot);
            if let Some(then) = then {
                let inputs =
                    FxInputs { at: Some(piece.point), facing: Some(piece.facing), params: Vec::new(), seed: Some(u64::from(piece.seed)) };
                let params = piece.params.clone();
                if let Ok(id) = self.emit_index(then, &inputs) {
                    // The follow-on keeps the parameters both kinds declare.
                    self.inherit(&id, piece.kind, &params);
                }
            }
        }
    }

    fn inherit(&mut self, id: &str, from: usize, params: &[f64]) {
        let Some(slot) = self.slot_of(id) else { return };
        let program = self.program.clone();
        let source = &program.kinds[from];
        let piece = self.slots[slot].as_mut().expect("live piece");
        let target = &program.kinds[piece.kind];
        for (name, param) in &target.params {
            if let Some(given) = source.params.get(name)
                && given.width == param.width
            {
                piece.params[param.offset..param.offset + param.width].copy_from_slice(&params[given.offset..given.offset + given.width]);
            }
        }
        self.write_row(slot);
    }

    fn note(&mut self, record: usize, age: f64, point: Vec3) {
        let Some(record) = self.records[record].as_mut() else { return };
        match record.places.back_mut() {
            Some((last, place)) if *last >= age => *place = point,
            _ => record.places.push_back((age, point)),
        }
        while record.places.len() > FX_RECORD {
            record.places.pop_front();
        }
    }

    pub fn emit(&mut self, kind: &str, inputs: &FxInputs) -> Result<String, String> {
        let index = self.kind(kind)?;
        self.emit_index(index, inputs)
    }

    fn emit_index(&mut self, index: usize, inputs: &FxInputs) -> Result<String, String> {
        let program = self.program.clone();
        let kind = &program.kinds[index];
        let point = finite_vec(inputs.at.ok_or_else(|| invalid("emit needs \"at\", the piece's point"))?, "at")?;
        let facing = inputs.facing.unwrap_or(0.0);
        if !facing.is_finite() {
            return Err(invalid("facing must be a finite number of radians"));
        }
        let mut params = kind.defaults.clone();
        Self::apply_params(kind, &mut params, &inputs.params)?;
        let life = match kind.life {
            Life::Seconds(seconds) => Some(seconds),
            Life::Param(offset) => {
                let seconds = params[offset];
                // Parameters are finite, so this also refuses nothing else.
                if seconds <= 0.0 {
                    return Err(invalid(format!("life comes from a parameter and must be seconds above 0, not {seconds}")));
                }
                Some(seconds)
            }
            Life::Held => None,
        };
        let seed = match inputs.seed {
            Some(seed) => seed,
            None => {
                self.seeds[index] += 1;
                self.seeds[index].wrapping_mul(0x9e37_79b9).wrapping_add(index as u64)
            }
        };
        self.make_room(index);
        let slot = match self.free.pop() {
            Some(slot) => slot,
            None => {
                self.slots.push(None);
                self.generations.push(0);
                self.records.push(None);
                self.rows.extend(std::iter::repeat_n(0.0, ROW_FLOATS));
                self.slots.len() - 1
            }
        };
        self.serial += 1;
        self.slots[slot] = Some(Piece {
            kind: index,
            born: self.clocks[kind.clock].time,
            life,
            finished: None,
            point,
            facing,
            birth_point: point,
            birth_facing: facing,
            params,
            seed: seed24(seed),
            serial: self.serial,
            record: None,
        });
        self.alive[index].push_back(slot);
        self.write_row(slot);
        Ok(self.id(slot))
    }

    fn apply_params(kind: &CompiledKind, params: &mut [f64], given: &[(String, Vec<f64>)]) -> Result<(), String> {
        for (name, values) in given {
            let param = kind.params.get(name).ok_or_else(|| {
                let known: Vec<&str> = kind.params.keys().map(String::as_str).collect();
                invalid(format!(
                    "\"{name}\" is not a parameter of \"{}\"; it declares: {}",
                    kind.name,
                    if known.is_empty() { "none".into() } else { known.join(", ") }
                ))
            })?;
            if values.len() != param.width {
                return Err(invalid(format!(
                    "parameter \"{name}\" of \"{}\" is {}",
                    kind.name,
                    if param.width == 1 { "a number" } else { "a Vec3" }
                )));
            }
            if values.iter().any(|v| !v.is_finite() || v.abs() > f32::MAX as f64) {
                return Err(invalid(format!("parameter \"{name}\" must be finite")));
            }
            params[param.offset..param.offset + param.width].copy_from_slice(values);
        }
        Ok(())
    }

    /// Stops the oldest piece of a full kind, or the oldest of all when the world is full.
    fn make_room(&mut self, index: usize) {
        let kind = &self.program.kinds[index];
        if self.alive[index].len() >= kind.max_alive as usize {
            let oldest = self.alive[index][0];
            self.drop_piece(index, oldest, format!("kind \"{}\" is full at max_alive {}", kind.name, kind.max_alive));
        }
        let total: usize = self.alive.iter().map(VecDeque::len).sum();
        if total >= self.settings.max_pieces.get() as usize {
            let oldest = self
                .alive
                .iter()
                .filter_map(|alive| alive.front())
                .min_by_key(|slot| self.slots[**slot].as_ref().map_or(u64::MAX, |p| p.serial))
                .copied();
            if let Some(slot) = oldest {
                let kind = self.slots[slot].as_ref().expect("live piece").kind;
                self.drop_piece(kind, slot, format!("the world is full at fx.max_pieces {}", self.settings.max_pieces));
            }
        }
    }

    fn drop_piece(&mut self, kind: usize, slot: usize, why: String) {
        self.dropped[kind] += 1;
        if !self.warned[kind] {
            self.warned[kind] = true;
            self.warnings.push(format!("FX_DROPPED: {why}, so the oldest piece was stopped to make room. Raise the limit, or emit fewer"));
        }
        self.release(slot);
    }

    /// Warnings to show once, from emits that had to make room.
    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    fn id(&self, slot: usize) -> String {
        format!("fx:{slot}:{}", self.generations[slot])
    }

    fn slot_of(&self, id: &str) -> Option<usize> {
        let mut parts = id.strip_prefix("fx:")?.split(':');
        let slot: usize = parts.next()?.parse().ok()?;
        let generation: u32 = parts.next()?.parse().ok()?;
        (parts.next().is_none() && self.generations.get(slot) == Some(&generation) && self.slots[slot].is_some()).then_some(slot)
    }

    fn release(&mut self, slot: usize) {
        let Some(piece) = self.slots[slot].take() else { return };
        self.alive[piece.kind].retain(|s| *s != slot);
        if let Some(record) = piece.record {
            self.records[record] = None;
        }
        self.generations[slot] = self.generations[slot].wrapping_add(1);
        self.free.push(slot);
        self.rows[slot * ROW_FLOATS..(slot + 1) * ROW_FLOATS].fill(0.0);
        self.revision += 1;
    }

    pub fn update(&mut self, id: &str, inputs: &FxInputs) -> Result<bool, String> {
        let Some(slot) = self.slot_of(id) else { return Ok(false) };
        let program = self.program.clone();
        let piece = self.slots[slot].as_mut().expect("live piece");
        let kind = &program.kinds[piece.kind];
        let age = self.clocks[kind.clock].time - piece.born;
        let mut params = piece.params.clone();
        Self::apply_params(kind, &mut params, &inputs.params)?;
        let point = inputs.at.map(|at| finite_vec(at, "at")).transpose()?;
        if inputs.facing.is_some_and(|f| !f.is_finite()) {
            return Err(invalid("facing must be a finite number of radians"));
        }
        let moved = point.is_some_and(|p| p != piece.point) || inputs.facing.is_some_and(|f| f != piece.facing);
        let start_record = moved && kind.records && piece.record.is_none() && piece.finished.is_none();
        let before = piece.point;
        piece.params = params;
        if let Some(point) = point {
            piece.point = point;
        }
        if let Some(facing) = inputs.facing {
            piece.facing = facing;
        }
        if start_record {
            let record = match self.records.iter().position(Option::is_none) {
                Some(free) => free,
                None => {
                    self.records.push(None);
                    self.records.len() - 1
                }
            };
            let mut places = VecDeque::new();
            places.push_back((0.0, before));
            if age > 0.0 {
                places.push_back((age, before));
            }
            self.records[record] = Some(Record { places });
            let needed = self.records.len() * FX_RECORD * 4;
            if self.record_rows.len() < needed {
                self.record_rows.resize(needed, 0.0);
            }
            self.slots[slot].as_mut().expect("live piece").record = Some(record);
            self.write_record(slot);
        }
        self.write_row(slot);
        Ok(true)
    }

    pub fn finish(&mut self, id: &str) -> bool {
        let Some(slot) = self.slot_of(id) else { return false };
        let piece = self.slots[slot].as_mut().expect("live piece");
        if piece.finished.is_none() {
            let kind = &self.program.kinds[piece.kind];
            piece.finished = Some((self.clocks[kind.clock].time - piece.born).max(0.0));
            self.write_row(slot);
        }
        true
    }

    pub fn stop(&mut self, id: &str) -> bool {
        let Some(slot) = self.slot_of(id) else { return false };
        self.release(slot);
        true
    }

    pub fn sample(&self, id: &str, age: Option<f64>) -> Result<Option<FxSample>, String> {
        let Some(slot) = self.slot_of(id) else { return Ok(None) };
        let piece = self.slots[slot].as_ref().expect("live piece");
        let kind = &self.program.kinds[piece.kind];
        let age = match age {
            Some(age) if age.is_finite() => age,
            Some(_) => return Err(invalid("sample's age must be a finite number of seconds")),
            None => self.clocks[kind.clock].time - piece.born,
        };
        let death = eval::death(piece.life, piece.finished, kind.fade_out);
        let fade = eval::fade(age, kind.fade_in, death);
        let table = Table(&self.program.texels);
        let mut parts = BTreeMap::new();
        for part in &kind.parts {
            let count = table.header(part.address, 0)[1] as u32;
            let instance = Instance { params: &piece.params, seed: piece.seed, part: part.random_part, index: 0, count };
            let (origin, facing) = if part.world { (piece.birth_point, piece.birth_facing) } else { (piece.point, piece.facing) };
            let mut frame = Frame::new(origin, facing, self.z_up());
            let mut shown = 1.0;
            if part.parent.is_some() {
                let (branch, hidden) = table.branch_frame(part.address, age, &instance, &frame);
                frame = branch;
                if hidden {
                    shown = 0.0;
                }
            }
            let point = table.path(part.address, age, &instance, &frame);
            let mut channels = BTreeMap::new();
            for (name, slot) in sampled_channels(part.shape) {
                channels.insert(*name, table.channel(part.address, *slot, age, 0.0, &instance));
            }
            if let Some(alpha) = channels.get_mut("alpha") {
                *alpha *= fade * shown;
            }
            let stations = table.stations(part.address, age, &instance, &frame);
            parts.insert(part.name.clone(), (point, channels, stations));
        }
        Ok(Some(FxSample { age, ended_at: death.map(|(_, end)| end), fade, parts }))
    }

    pub fn stats(&self) -> serde_json::Value {
        let by_kind: serde_json::Map<String, serde_json::Value> = self
            .program
            .kinds
            .iter()
            .enumerate()
            .map(|(index, kind)| (kind.name.clone(), serde_json::json!({"alive": self.alive[index].len(), "dropped": self.dropped[index]})))
            .collect();
        serde_json::json!({
            "alive": self.alive(),
            "max": self.settings.max_pieces.get(),
            "dropped": self.dropped.iter().sum::<u64>(),
            "by_kind": by_kind,
        })
    }

    pub fn alive(&self) -> usize {
        self.alive.iter().map(VecDeque::len).sum()
    }

    /// What a drawing host reads this frame, or None without kinds. The bytes are built again only after a change.
    pub fn draw(&self) -> Option<FxDraw> {
        if self.program.kinds.is_empty() {
            return None;
        }
        let current = self
            .draw_cache
            .borrow()
            .as_ref()
            .filter(|bytes| bytes.revision == self.revision && bytes.program_revision == self.program_revision)
            .cloned();
        let bytes = current.unwrap_or_else(|| {
            let floats = |values: &[f32]| -> Arc<[u8]> { values.iter().flat_map(|v| v.to_le_bytes()).collect() };
            // Per kind its first place in the list and its count, then the slots of its pieces, oldest first.
            let kinds = self.alive.len();
            let mut members = Vec::with_capacity(2 * kinds + self.alive());
            let mut at = 0;
            for alive in &self.alive {
                members.extend([at as f32, alive.len() as f32]);
                at += alive.len();
            }
            for alive in &self.alive {
                members.extend(alive.iter().map(|slot| *slot as f32));
            }
            let bytes = Arc::new(FxDrawBytes {
                program_revision: self.program_revision,
                texels: self.texel_bytes.clone(),
                revision: self.revision,
                rows: floats(&self.rows),
                records: floats(&self.record_rows),
                members: floats(&members),
                encoded: std::sync::OnceLock::new(),
            });
            *self.draw_cache.borrow_mut() = Some(bytes.clone());
            bytes
        });
        Some(FxDraw { z_up: self.z_up(), clocks: self.clocks.iter().map(|clock| clock.time).collect(), bytes })
    }

    fn write_row(&mut self, slot: usize) {
        let Some(piece) = &self.slots[slot] else { return };
        let kind = &self.program.kinds[piece.kind];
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

    fn write_record(&mut self, slot: usize) {
        let Some(piece) = &self.slots[slot] else { return };
        let Some(index) = piece.record else { return };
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
    pub fn observed(&self) -> Observed {
        if let Some((revision, observed)) = &*self.observed_cache.borrow()
            && *revision == self.revision
        {
            return observed.clone();
        }
        let out = self.hash_rows();
        *self.observed_cache.borrow_mut() = Some((self.revision, out.clone()));
        out
    }

    fn hash_rows(&self) -> Observed {
        let mut out = BTreeMap::new();
        for (index, kind) in self.program.kinds.iter().enumerate() {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            let mut feed = |value: f32| {
                for byte in value.to_bits().to_le_bytes() {
                    hash ^= u64::from(byte);
                    hash = hash.wrapping_mul(0x0100_0000_01b3);
                }
            };
            for slot in &self.alive[index] {
                for value in &self.rows[slot * ROW_FLOATS..(slot + 1) * ROW_FLOATS] {
                    feed(*value);
                }
                if let Some(record) = self.slots[*slot].as_ref().and_then(|p| p.record) {
                    for value in &self.record_rows[record * FX_RECORD * 4..(record + 1) * FX_RECORD * 4] {
                        feed(*value);
                    }
                }
            }
            out.insert(kind.name.clone(), (self.alive[index].len(), format!("{hash:016x}")));
        }
        out
    }

    pub fn observation(&self) -> Option<FxObservation> {
        if self.program.kinds.is_empty() {
            return None;
        }
        let clocks = self
            .program
            .clocks
            .iter()
            .zip(&self.clocks)
            .map(|(name, clock)| (name.clone(), crate::values::quantize_observation(clock.time)))
            .collect();
        let kinds = self.observed().into_iter().map(|(name, (alive, inputs))| (name, FxKindObservation { alive, inputs })).collect();
        Some(FxObservation { clocks, kinds })
    }
}

/// What observations carry of effects.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct FxObservation {
    pub clocks: BTreeMap<String, f64>,
    pub kinds: BTreeMap<String, FxKindObservation>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct FxKindObservation {
    pub alive: usize,
    /// A hash of every live piece's inputs.
    pub inputs: String,
}

/// The channels `sample` reports for a shape, and their slots.
fn sampled_channels(shape: u32) -> &'static [(&'static str, usize)] {
    match shape as f64 {
        s if s == SHAPE_QUAD => {
            &[("alpha", S_ALPHA), ("width", S_WIDTH), ("height", S_HEIGHT), ("spin", S_SPIN), ("tilt", S_TILT), ("roll", S_ROLL)]
        }
        s if s == SHAPE_RING => {
            &[("alpha", S_ALPHA), ("radius", S_RADIUS), ("width", S_WIDTH), ("start", S_START), ("sweep", S_SWEEP), ("ripple", S_RIPPLE)]
        }
        s if s == SHAPE_DISC => &[("alpha", S_ALPHA), ("radius", S_RADIUS), ("start", S_START), ("sweep", S_SWEEP)],
        _ => &[("alpha", S_ALPHA), ("width", S_WIDTH), ("length", S_LENGTH), ("bend", S_BEND), ("lift", S_LIFT), ("reveal", S_REVEAL)],
    }
}
