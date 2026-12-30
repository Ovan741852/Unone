//! Submitted batches on their way to a result, one ticket each.
use std::{collections::BTreeMap, time::Instant};

use serde::Serialize;
use serde_json::json;

use super::{SpatialTask, refusal::Refusal};
use crate::spatial::{SpatialBatch, SpatialBatchResult};

pub(super) const MAX_TICKETS: usize = 16;

/// How far a batch is.
enum Stage {
    /// Submitted in the update that still runs.
    Submitted,
    /// Ready for the external host, which has not fetched it.
    Queued,
    /// The external host has it.
    Fetched,
    /// Has its result, which the game may take from the next tick on.
    Completed(SpatialBatchResult),
    Delivered(SpatialBatchResult),
}

pub(super) struct Ticket {
    submitted: u64,
    batch: SpatialBatch,
    /// Digest of the frozen batch (index content digest, version, queries).
    batch_digest: String,
    stage: Stage,
    manager_ms: ManagerTimings,
}

/// What this system's own work on a batch cost.
#[derive(Clone, Default, Serialize)]
pub(super) struct ManagerTimings {
    pub snapshot: f64,
    pub validation: f64,
    pub result_validation: f64,
    pub result_apply: f64,
}

impl Ticket {
    pub(super) fn new(frame: u64, batch: SpatialBatch, batch_digest: String, manager_ms: ManagerTimings) -> Self {
        Self { submitted: frame, batch, batch_digest, stage: Stage::Submitted, manager_ms }
    }

    pub(super) fn batch(&self) -> &SpatialBatch {
        &self.batch
    }

    pub(super) fn manager_ms(&self) -> &ManagerTimings {
        &self.manager_ms
    }

    pub(super) fn result(&self) -> Option<&SpatialBatchResult> {
        match &self.stage {
            Stage::Completed(result) | Stage::Delivered(result) => Some(result),
            Stage::Submitted | Stage::Queued | Stage::Fetched => None,
        }
    }

    fn is_delivered(&self) -> bool {
        matches!(self.stage, Stage::Delivered(_))
    }
}

#[derive(Default)]
pub(super) struct Tickets {
    live: BTreeMap<u64, Ticket>,
}

/// A free place among the tickets.
pub(super) struct Room<'a>(&'a mut BTreeMap<u64, Ticket>);

impl Room<'_> {
    pub(super) fn add(self, id: u64, ticket: Ticket) {
        self.0.insert(id, ticket);
    }
}

impl Tickets {
    pub(super) fn len(&self) -> usize {
        self.live.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    /// Batches without a result yet.
    pub(super) fn pending(&self) -> usize {
        self.live.values().filter(|ticket| ticket.result().is_none()).count()
    }

    /// Room for one more ticket: the only way to add one.
    pub(super) fn room(&mut self) -> Result<Room<'_>, Refusal> {
        if self.live.len() >= MAX_TICKETS { Err(Refusal::HeldTickets) } else { Ok(Room(&mut self.live)) }
    }

    pub(super) fn get(&self, id: u64) -> &Ticket {
        &self.live[&id]
    }

    /// Hands the result over and forgets the ticket.
    pub(super) fn take(&mut self, id: u64) -> Result<SpatialBatchResult, Refusal> {
        let ticket = self.live.remove(&id).ok_or(Refusal::TicketUnknown)?;
        match ticket.stage {
            Stage::Delivered(result) => Ok(result),
            _ => {
                self.live.insert(id, ticket);
                Err(Refusal::ResultNextTick)
            }
        }
    }

    pub(super) fn cancel(&mut self, id: u64) -> Result<(), Refusal> {
        self.live.remove(&id).map(drop).ok_or(Refusal::TicketUnknown)
    }

    pub(super) fn clear(&mut self) {
        self.live.clear();
    }

    /// What earlier frames submitted can be taken in `frame`.
    pub(super) fn deliver(&mut self, frame: u64) {
        for ticket in self.live.values_mut().filter(|ticket| ticket.submitted < frame) {
            ticket.stage = match std::mem::replace(&mut ticket.stage, Stage::Submitted) {
                Stage::Completed(result) => Stage::Delivered(result),
                stage => stage,
            };
        }
    }

    /// What the update submitted, in order.
    pub(super) fn submitted(&self) -> Vec<u64> {
        self.live.iter().filter(|(_, ticket)| matches!(ticket.stage, Stage::Submitted)).map(|(id, _)| *id).collect()
    }

    /// Queues what the update submitted for the external host.
    pub(super) fn queue_submitted(&mut self) {
        for ticket in self.live.values_mut().filter(|ticket| matches!(ticket.stage, Stage::Submitted)) {
            ticket.stage = Stage::Queued;
        }
    }

    /// Hands every queued batch to the external host, once.
    pub(super) fn fetch(&mut self) -> Vec<SpatialTask> {
        let queued = self.live.iter_mut().filter(|(_, ticket)| matches!(ticket.stage, Stage::Queued));
        let fetched = queued.map(|(id, ticket)| {
            ticket.stage = Stage::Fetched;
            SpatialTask { id: *id, batch: ticket.batch.clone() }
        });
        fetched.collect()
    }

    /// The ticket an external completion is for.
    pub(super) fn awaiting(&self, id: u64) -> Result<&Ticket, Refusal> {
        let ticket = self.live.get(&id).ok_or(Refusal::CompletionUnknown)?;
        if matches!(ticket.stage, Stage::Fetched) { Ok(ticket) } else { Err(Refusal::CompletionInvalid) }
    }

    /// Keeps a validated result, which took `validation_ms` to check.
    pub(super) fn complete(&mut self, id: u64, result: SpatialBatchResult, validation_ms: f64) {
        let started = Instant::now();
        let ticket = self.live.get_mut(&id).expect("a validated ticket is live");
        ticket.stage = Stage::Completed(result);
        ticket.manager_ms.result_validation = validation_ms;
        ticket.manager_ms.result_apply = super::elapsed_ms(started);
    }

    pub(super) fn snapshot(&self) -> Vec<serde_json::Value> {
        let describe = |(id, ticket): (&u64, &Ticket)| {
            json!({
                "id": id, "submit_tick": ticket.submitted, "delivered": ticket.is_delivered(),
                "version": ticket.batch.version, "body_count": ticket.batch.bodies.len(),
                "query_count": ticket.batch.queries.len(), "batch_sha256": ticket.batch_digest,
            })
        };
        self.live.iter().map(describe).collect()
    }
}
