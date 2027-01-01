//! The `api.hostTime` descriptors. Their bindings are in
//! runtime/bindings/host_time.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn descriptors() -> Vec<ApiDescriptor> {
    vec![descriptor(
        "hostTime.sample",
        "host time",
        "Demand-sample opt-in runtime-origin elapsed host milliseconds, or consume its exact replay sample.",
        "Port rules that explicitly read elapsed host time at individual callsites; tag each read for strict replay.",
        "Not fixed update dt, OS uptime, a media device clock or a background-job clock. Keep game clock domains and u32 policy in Luau.",
        vec![parameter("tag", "string", "1..128 nonblank UTF-8 bytes; exact ordered replay label")],
        "number",
        vec!["Live reads a monotonic source per call; record also appends bounded tape; replay advances only the matching recorded sample"],
        "Only start/update/onHide/onShow/onReload. Absent project.host_time is disabled. Timestamps are floor elapsed milliseconds in 0..2^53-1, no wrap; floor is not a resolution guarantee. Faults require full runtime load.",
        vec![
            "HOST_TIME_DISABLED",
            "HOST_TIME_REPLAY_MISMATCH",
            "HOST_TIME_TERMINAL",
            "HOST_TIME_LIMIT",
            "HOST_TIME_PHASE",
            "UI_PURE_VIEW inside renderItem",
        ],
        "local now = api.hostTime.sample('scheduler/entry')",
        vec!["observation.set"],
    )]
}
