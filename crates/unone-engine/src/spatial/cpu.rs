//! The deterministic reference executor: every query scans every body.
use super::*;

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(super) fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}

fn normal_or_z(delta: [f32; 3]) -> [f32; 3] {
    // Squaring tiny, otherwise valid coordinates can underflow (or retain an
    // inaccurate subnormal length). Normalize a vector with a largest component
    // of one instead, including when every original component is subnormal.
    let scale = delta[0].abs().max(delta[1].abs()).max(delta[2].abs());
    if scale > 0.0 {
        let scaled = [delta[0] / scale, delta[1] / scale, delta[2] / scale];
        let length = dot(scaled, scaled).sqrt();
        [scaled[0] / length, scaled[1] / length, scaled[2] / length]
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn surface_point(center: [f32; 3], normal: [f32; 3], radius: f32) -> [f32; 3] {
    [
        center[0] + normal[0] * radius,
        center[1] + normal[1] * radius,
        center[2] + normal[2] * radius,
    ]
}

pub(super) fn eligible(body: &SpatialBody, mask: u32, exclude_id: Option<u32>) -> bool {
    body.category & mask != 0 && Some(body.id) != exclude_id
}

fn static_hit(body: &SpatialBody, point: [f32; 3], distance: f32) -> SpatialHit {
    let normal = normal_or_z(sub(point, body.position));
    SpatialHit {
        id: body.id,
        distance,
        fraction: 0.0,
        point: surface_point(body.position, normal, body.radius),
        normal,
    }
}

fn sweep_hit(
    body: &SpatialBody,
    from: [f32; 3],
    to: [f32; 3],
    radius: f32,
) -> Option<SpatialHit> {
    let start = body.previous_position.unwrap_or(body.position);
    let body_travel = sub(body.position, start);
    let query_travel = sub(to, from);
    let relative_start = sub(from, start);
    let relative_travel = sub(query_travel, body_travel);
    let expanded_radius = radius + body.radius;
    let c = dot(relative_start, relative_start) - expanded_radius * expanded_radius;
    let initial_overlap = c <= 0.0;
    let fraction = if initial_overlap {
        0.0
    } else {
        let a = dot(relative_travel, relative_travel);
        if a == 0.0 {
            return None;
        }
        // Solve around the closest point on the infinite relative-motion line.
        // The expanded quadratic discriminant b*b-a*c catastrophically cancels
        // small radii at otherwise valid million-unit coordinates.
        let closest_fraction = -dot(relative_start, relative_travel) / a;
        let closest = [
            relative_start[0] + relative_travel[0] * closest_fraction,
            relative_start[1] + relative_travel[1] * closest_fraction,
            relative_start[2] + relative_travel[2] * closest_fraction,
        ];
        let remaining_radius_squared =
            expanded_radius * expanded_radius - dot(closest, closest);
        if remaining_radius_squared < 0.0 {
            return None;
        }
        let fraction = closest_fraction - (remaining_radius_squared / a).sqrt();
        if !(0.0..=1.0).contains(&fraction) {
            return None;
        }
        fraction
    };
    let normal = if initial_overlap {
        [0.0, 0.0, 1.0]
    } else {
        normal_or_z([
            relative_start[0] + relative_travel[0] * fraction,
            relative_start[1] + relative_travel[1] * fraction,
            relative_start[2] + relative_travel[2] * fraction,
        ])
    };
    let center = [
        start[0] + body_travel[0] * fraction,
        start[1] + body_travel[1] * fraction,
        start[2] + body_travel[2] * fraction,
    ];
    Some(SpatialHit {
        id: body.id,
        distance: dot(query_travel, query_travel).sqrt() * fraction,
        fraction,
        point: surface_point(center, normal, body.radius),
        normal,
    })
}

/// Execute synchronously against a frozen batch. Invalid input or any overlap
/// overflow returns an error; no partial batch results are returned.
pub fn execute_cpu(batch: &SpatialBatch) -> Result<SpatialBatchResult, String> {
    validate_batch(batch)?;
    let mut results = Vec::with_capacity(batch.queries.len());
    for (query_index, query) in batch.queries.iter().enumerate() {
        let candidates = |mask: u32, exclude_id: Option<u32>| {
            batch.bodies.iter().filter(move |body| eligible(body, mask, exclude_id))
        };
        let hits = match query {
            SpatialQuery::Nearest {
                point,
                max_distance,
                mask,
                exclude_id,
            } => nearest(candidates(*mask, *exclude_id), *point, *max_distance),
            SpatialQuery::OverlapSphere {
                center,
                radius,
                mask,
                exclude_id,
            } => overlaps(candidates(*mask, *exclude_id), *center, *radius)
                .ok_or_else(|| format!("queries[{}] overlap exceeds {MAX_HITS} hits", query_index + 1))?,
            SpatialQuery::SweepSphere {
                from,
                to,
                radius,
                mask,
                exclude_id,
            } => first_sweep_hit(candidates(*mask, *exclude_id), *from, *to, *radius),
        };
        results.push(SpatialQueryResult { hits });
    }
    Ok(SpatialBatchResult {
        version: batch.version,
        results,
    })
}

/// The body whose centre is closest to `point` within `max_distance`, the
/// smaller id on a tie.
fn nearest<'a>(
    bodies: impl Iterator<Item = &'a SpatialBody>,
    point: [f32; 3],
    max_distance: f32,
) -> Vec<SpatialHit> {
    let mut best: Option<(f32, &SpatialBody)> = None;
    for body in bodies {
        let delta = sub(point, body.position);
        let distance_squared = dot(delta, delta);
        // Compare distance itself so a very large finite max_distance
        // need not be squared, which could overflow to infinity.
        if distance_squared.sqrt() > max_distance {
            continue;
        }
        if best.is_none_or(|(best_distance, best_body)| {
            distance_squared < best_distance
                || (distance_squared == best_distance && body.id < best_body.id)
        }) {
            best = Some((distance_squared, body));
        }
    }
    best.map(|(distance_squared, body)| vec![static_hit(body, point, distance_squared.sqrt())])
        .unwrap_or_default()
}

/// Every body touching the sphere, sorted by id; None when more than
/// MAX_HITS do.
fn overlaps<'a>(
    bodies: impl Iterator<Item = &'a SpatialBody>,
    center: [f32; 3],
    radius: f32,
) -> Option<Vec<SpatialHit>> {
    let mut hits = Vec::new();
    for body in bodies {
        let delta = sub(center, body.position);
        let distance_squared = dot(delta, delta);
        let expanded_radius = radius + body.radius;
        if distance_squared <= expanded_radius * expanded_radius {
            if hits.len() == MAX_HITS {
                return None;
            }
            hits.push(static_hit(body, center, distance_squared.sqrt()));
        }
    }
    hits.sort_unstable_by_key(|hit| hit.id);
    Some(hits)
}

/// The earliest contact of the sweep, the smaller id on a tie.
fn first_sweep_hit<'a>(
    bodies: impl Iterator<Item = &'a SpatialBody>,
    from: [f32; 3],
    to: [f32; 3],
    radius: f32,
) -> Vec<SpatialHit> {
    let mut best: Option<SpatialHit> = None;
    for hit in bodies.filter_map(|body| sweep_hit(body, from, to, radius)) {
        if best.as_ref().is_none_or(|current| {
            hit.fraction < current.fraction
                || (hit.fraction == current.fraction && hit.id < current.id)
        }) {
            best = Some(hit);
        }
    }
    best.into_iter().collect()
}
