//! Bounds and finiteness of bodies, batches and results, with a plain or a
//! detailed (input diagnostic) error.
use super::{
    cpu::{dot, eligible},
    *,
};

fn validate_point(point: [f32; 3], label: &str) -> Result<(), String> {
    if point
        .iter()
        .any(|value| !value.is_finite() || value.abs() > MAX_COORDINATE)
    {
        return Err(format!(
            "{label} must have finite coordinates within +/-{MAX_COORDINATE}"
        ));
    }
    Ok(())
}

fn validate_radius(radius: f32, label: &str) -> Result<(), String> {
    if !radius.is_finite() || !(0.0..=MAX_COORDINATE).contains(&radius) {
        return Err(format!(
            "{label} must be finite and in 0..={MAX_COORDINATE}"
        ));
    }
    Ok(())
}

pub fn validate_bodies(bodies: &[SpatialBody]) -> Result<(), String> {
    validate_bodies_detailed(bodies).map_err(|issue| issue.message)
}

// Labels are built only on failure: validators run over up to MAX_BODIES
// records per batch, and eager path strings dominated their allocation cost.
pub(super) fn point_detailed(point: [f32; 3], labels: impl FnOnce() -> (String, String)) -> Result<(), crate::diagnostics::InputDiagnostic> {
    if point.iter().all(|value| value.is_finite() && value.abs() <= MAX_COORDINATE) {
        return Ok(());
    }
    let (legacy, path) = labels();
    if let Err(message) = validate_point(point, &legacy) {
        let actual = point.iter().map(|value| finite_fact(*value)).collect::<Vec<_>>();
        return Err(crate::diagnostics::InputDiagnostic::new(message, path, serde_json::json!(actual),
            serde_json::json!({"type":"vector3","finite":true,"coordinate_abs_max":MAX_COORDINATE})));
    }
    Ok(())
}

fn finite_fact(value: f32) -> serde_json::Value {
    if value.is_finite() { serde_json::json!(value) } else { serde_json::json!(value.to_string()) }
}

fn radius_detailed(radius: f32, labels: impl FnOnce() -> (String, String)) -> Result<(), crate::diagnostics::InputDiagnostic> {
    if radius.is_finite() && (0.0..=MAX_COORDINATE).contains(&radius) {
        return Ok(());
    }
    let (legacy, path) = labels();
    validate_radius(radius, &legacy).map_err(|message| crate::diagnostics::InputDiagnostic::new(message, path,
        finite_fact(radius), serde_json::json!({"finite":true,"min":0,"max":MAX_COORDINATE})))
}

pub(crate) fn validate_bodies_detailed(bodies: &[SpatialBody]) -> Result<(), crate::diagnostics::InputDiagnostic> {
    use crate::diagnostics::InputDiagnostic;
    if bodies.len() > MAX_BODIES {
        return Err(InputDiagnostic::new(format!("body count exceeds {MAX_BODIES}"), "bodies",
            serde_json::json!(bodies.len()), serde_json::json!({"max_count":MAX_BODIES})));
    }
    let mut ids = HashSet::with_capacity(bodies.len());
    for (index, body) in bodies.iter().enumerate() {
        let path = || format!("bodies[{}]", index + 1);
        if !ids.insert(body.id) {
            return Err(InputDiagnostic::new(format!("duplicate body ID {}", body.id), format!("{}.id", path()),
                serde_json::json!(body.id), serde_json::json!({"unique":true})));
        }
        point_detailed(body.position, || (format!("bodies[{index}].position"), format!("{}.position", path())))?;
        radius_detailed(body.radius, || (format!("bodies[{index}].radius"), format!("{}.radius", path())))?;
        if let Some(previous) = body.previous_position {
            point_detailed(previous, || (format!("bodies[{index}].previous_position"), format!("{}.previous_position", path())))?;
        }
    }
    Ok(())
}

pub fn validate_batch(batch: &SpatialBatch) -> Result<(), String> {
    validate_batch_detailed(batch).map_err(|issue| issue.message)
}

pub(crate) fn validate_batch_detailed(batch: &SpatialBatch) -> Result<(), crate::diagnostics::InputDiagnostic> {
    use crate::diagnostics::InputDiagnostic;
    validate_bodies_detailed(&batch.bodies)?;
    if batch.queries.len() > MAX_QUERIES {
        return Err(InputDiagnostic::new(format!("query count exceeds {MAX_QUERIES}"), "queries",
            serde_json::json!(batch.queries.len()), serde_json::json!({"max_count":MAX_QUERIES})));
    }
    for (index, query) in batch.queries.iter().enumerate() {
        let path = || format!("queries[{}]", index + 1);
        match query {
            SpatialQuery::Nearest { point, max_distance, .. } => {
                point_detailed(*point, || (format!("queries[{index}].point"), format!("{}.point", path())))?;
                if !max_distance.is_finite() || *max_distance < 0.0 {
                    return Err(InputDiagnostic::new(format!("queries[{index}].max_distance must be finite and nonnegative"),
                        format!("{}.max_distance", path()), finite_fact(*max_distance), serde_json::json!({"finite":true,"min":0})));
                }
            }
            SpatialQuery::OverlapSphere { center, radius, .. } => {
                point_detailed(*center, || (format!("queries[{index}].center"), format!("{}.center", path())))?;
                radius_detailed(*radius, || (format!("queries[{index}].radius"), format!("{}.radius", path())))?;
            }
            SpatialQuery::SweepSphere { from, to, radius, .. } => {
                point_detailed(*from, || (format!("queries[{index}].from"), format!("{}.from", path())))?;
                point_detailed(*to, || (format!("queries[{index}].to"), format!("{}.to", path())))?;
                radius_detailed(*radius, || (format!("queries[{index}].radius"), format!("{}.radius", path())))?;
            }
        }
    }
    Ok(())
}

/// Validate an executor's result envelope before exposing it to a caller. This
/// checks structure, IDs, filters, ordering and finite geometry, not geometric
/// completeness or whether a backend selected the correct closest contact.
pub fn validate_result(batch: &SpatialBatch, result: &SpatialBatchResult) -> Result<(), String> {
    validate_result_detailed(batch, result).map_err(|issue| issue.message)
}

pub(crate) fn validate_result_detailed(batch: &SpatialBatch, result: &SpatialBatchResult) -> Result<(), crate::diagnostics::InputDiagnostic> {
    use crate::diagnostics::InputDiagnostic;
    validate_batch_detailed(batch)?;
    if result.version != batch.version {
        return Err(InputDiagnostic::new("spatial result version does not match the batch", "result.version", serde_json::json!(result.version), serde_json::json!(batch.version)));
    }
    if result.results.len() != batch.queries.len() {
        return Err(InputDiagnostic::new("spatial result count does not match the query count", "result.results", serde_json::json!(result.results.len()), serde_json::json!({"count":batch.queries.len()})));
    }
    let bodies: HashMap<_, _> = batch.bodies.iter().map(|body| (body.id, body)).collect();
    for (index, (query, output)) in batch.queries.iter().zip(&result.results).enumerate() {
        let path = || format!("result.results[{}].hits",index+1);
        let (mask, exclude_id, max_hits, is_sweep) = match query {
            SpatialQuery::Nearest { mask, exclude_id, .. } => (*mask, *exclude_id, 1, false),
            SpatialQuery::OverlapSphere { mask, exclude_id, .. } => (*mask, *exclude_id, MAX_HITS, false),
            SpatialQuery::SweepSphere { mask, exclude_id, .. } => (*mask, *exclude_id, 1, true),
        };
        if output.hits.len() > max_hits {
            return Err(InputDiagnostic::new(format!("spatial result[{index}] exceeds {max_hits} hits"),path(),serde_json::json!(output.hits.len()),serde_json::json!({"max_count":max_hits})));
        }
        let mut previous_id = None;
        for (hit_index,hit) in output.hits.iter().enumerate() {
            let path = || format!("{}[{}]",path(),hit_index+1);
            let Some(body) = bodies.get(&hit.id) else {
                return Err(InputDiagnostic::new(format!("spatial result[{index}] contains an unknown body ID"),format!("{}.id",path()),serde_json::json!(hit.id),serde_json::json!("an ID present in the submitted batch")));
            };
            if !eligible(body, mask, exclude_id) {
                return Err(InputDiagnostic::new(format!("spatial result[{index}] violates its body filter"),format!("{}.id",path()),serde_json::json!(hit.id),serde_json::json!({"mask":mask,"exclude_id":exclude_id})));
            }
            if previous_id.is_some_and(|previous| hit.id <= previous) {
                return Err(InputDiagnostic::new(format!("spatial result[{index}] IDs must be unique and ascending"),format!("{}.id",path()),serde_json::json!(hit.id),serde_json::json!({"greater_than":previous_id})));
            }
            previous_id = Some(hit.id);
            if !hit.distance.is_finite() || hit.distance < 0.0 {
                return Err(InputDiagnostic::new(format!("spatial result[{index}] distance must be finite and nonnegative"),format!("{}.distance",path()),finite_fact(hit.distance),serde_json::json!({"finite":true,"min":0})));
            }
            if !hit.fraction.is_finite() || !(0.0..=1.0).contains(&hit.fraction) || (!is_sweep && hit.fraction != 0.0) {
                return Err(InputDiagnostic::new(format!("spatial result[{index}] contains an invalid fraction"),format!("{}.fraction",path()),finite_fact(hit.fraction),serde_json::json!({"finite":true,"min":0,"max":if is_sweep{1}else{0}})));
            }
            if hit.point.iter().any(|value| !value.is_finite() || value.abs() > MAX_COORDINATE * 2.0)
                || hit.normal.iter().any(|value| !value.is_finite()) || (dot(hit.normal, hit.normal) - 1.0).abs() > 0.002 {
                return Err(InputDiagnostic::new(format!("spatial result[{index}] contains invalid contact geometry"),path(),
                    serde_json::json!({"point":hit.point.map(finite_fact),"normal":hit.normal.map(finite_fact)}),serde_json::json!({"finite":true,"point_abs_max":MAX_COORDINATE*2.0,"unit_normal_tolerance":0.002})));
            }
        }
    }
    Ok(())
}
