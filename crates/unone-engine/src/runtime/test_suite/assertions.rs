//! What a test case asks of the world it ends in, and the first thing that differs.
use std::fmt::Write as _;

use crate::{WorldSnapshot, project::TestAssertion, ui::UiTree};

/// Where `actual` first departs from `expected`, as `path = actual, expected
/// value`. Numbers compare by value: Luau has one number type, so an observed
/// 2.0 and an expected 2 (or 4294967297.0 and 4294967297) agree. With `subset`
/// an object needs only the keys `expected` gives (at every depth; arrays still
/// match item by item and in length).
pub(super) fn json_difference(actual: &serde_json::Value, expected: &serde_json::Value, subset: bool, path: &mut String) -> Option<String> {
    use serde_json::Value;
    match (actual, expected) {
        (Value::Number(a), Value::Number(b)) => {
            let same = match (integral(a), integral(b)) {
                (Some(a), Some(b)) => a == b,
                _ => a.as_f64() == b.as_f64(),
            };
            (!same).then(|| format!("{path} = {a}, expected {b}"))
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() {
                return Some(format!("{path} has {} items, expected {}", a.len(), b.len()));
            }
            for (index, (a, b)) in a.iter().zip(b).enumerate() {
                let length = path.len();
                let _ = write!(path, "[{index}]");
                if let Some(difference) = json_difference(a, b, subset, path) {
                    return Some(difference);
                }
                path.truncate(length);
            }
            None
        }
        (Value::Object(a), Value::Object(b)) => {
            for (key, want) in b {
                let length = path.len();
                let _ = write!(path, ".{key}");
                match a.get(key) {
                    None => return Some(format!("{path} is missing, expected {want}")),
                    Some(got) => {
                        if let Some(difference) = json_difference(got, want, subset, path) {
                            return Some(difference);
                        }
                    }
                }
                path.truncate(length);
            }
            if !subset && let Some((key, got)) = a.iter().find(|(key, _)| !b.contains_key(*key)) {
                return Some(format!("{path}.{key} = {got}, not expected"));
            }
            None
        }
        _ => (actual != expected).then(|| format!("{path} = {actual}, expected {expected}")),
    }
}

fn json_equal(actual: &serde_json::Value, expected: &serde_json::Value) -> bool {
    json_difference(actual, expected, false, &mut String::new()).is_none()
}

/// An integral JSON number exactly, whether written as an integer or a float.
fn integral(number: &serde_json::Number) -> Option<i128> {
    if let Some(value) = number.as_i64() {
        return Some(i128::from(value));
    }
    if let Some(value) = number.as_u64() {
        return Some(i128::from(value));
    }
    let value = number.as_f64()?;
    (value.fract() == 0.0 && value.abs() < 1e38).then_some(value as i128)
}

fn evaluate_observation(world: &WorldSnapshot, observation: &crate::project::ObservationAssertion) -> Result<(), String> {
    let key = &observation.key;
    let actual = world.observations.get(key).ok_or_else(|| format!("Observation '{key}' does not exist."))?;
    let mut path = key.clone();
    if let Some(expected) = &observation.equals
        && let Some(difference) = json_difference(actual, expected, false, &mut path)
    {
        return Err(format!("Observation '{key}' = {actual}, does not equal expected {expected}. First difference: {difference}."));
    }
    if let Some(expected) = &observation.includes
        && let Some(difference) = json_difference(actual, expected, true, &mut path)
    {
        return Err(format!("Observation '{key}' = {actual}, does not include expected {expected}. First difference: {difference}."));
    }
    match range_difference(actual, observation.greater_than, observation.less_than) {
        Some(difference) => Err(format!("Observation '{key}' = {actual}, {difference}.")),
        None => Ok(()),
    }
}

/// Why `actual` is not a number between the bounds given, if it is not.
fn range_difference(actual: &serde_json::Value, above: Option<f64>, below: Option<f64>) -> Option<String> {
    if above.is_none() && below.is_none() {
        return None;
    }
    let Some(number) = actual.as_f64() else {
        return Some("is not a number to compare".to_string());
    };
    if let Some(bound) = above
        && number <= bound
    {
        return Some(format!("is not greater than {bound}"));
    }
    if let Some(bound) = below
        && number >= bound
    {
        return Some(format!("is not less than {bound}"));
    }
    None
}

pub(super) fn evaluate_assertion(world: &WorldSnapshot, assertion: &TestAssertion) -> Result<(), String> {
    if let Some(ui) = &assertion.ui {
        let actual = world.ui.as_deref().ok_or_else(|| "UI tree does not exist.".to_string())?;
        let expected = UiTree::from_json_for_viewport_with_resources(ui.equals.clone(), actual.viewport_aspect, &world.ui_image_batches)
            .map_err(|error| format!("UI assertion is not a valid UI tree: {error}"))?;
        if actual != &expected {
            return Err(format!(
                "UI tree does not equal the expected value; actual={} expected={}",
                serde_json::to_string(actual).unwrap_or_else(|_| "<unserializable>".to_string()),
                serde_json::to_string(&expected).unwrap_or_else(|_| "<unserializable>".to_string())
            ));
        }
        return Ok(());
    }
    if let Some(animation) = &assertion.animation {
        let entity = world.entities.get(&animation.entity).ok_or_else(|| format!("Entity '{}' does not exist.", animation.entity))?;
        let actual = serde_json::to_value(&entity.animation).map_err(|error| format!("Unable to serialize animation state: {error}"))?;
        if !json_equal(&actual, &animation.equals) {
            return Err(format!("Entity '{}' animation = {actual}, does not equal expected {}.", animation.entity, animation.equals));
        }
        return Ok(());
    }
    if let Some(effects) = &assertion.effects {
        let actual = serde_json::to_value(&world.effects).map_err(|error| format!("Unable to serialize effects: {error}"))?;
        if !json_equal(&actual, &effects.equals) {
            return Err(format!("effects = {actual}, does not equal expected {}.", effects.equals));
        }
        return Ok(());
    }
    if let Some(audio) = &assertion.audio {
        if let Some(expected) = &audio.events {
            let actual = serde_json::to_value(&world.audio_events).map_err(|error| format!("Unable to serialize audio events: {error}"))?;
            if !json_equal(&actual, expected) {
                return Err(format!("audio events = {actual}, does not equal expected {expected}."));
            }
        }
        if let Some(expected) = &audio.loops {
            let actual = serde_json::to_value(&world.audio_loops).map_err(|error| format!("Unable to serialize audio loops: {error}"))?;
            if !json_equal(&actual, expected) {
                return Err(format!("audio loops = {actual}, does not equal expected {expected}."));
            }
        }
        return Ok(());
    }
    if let Some(observation) = &assertion.observation {
        return evaluate_observation(world, observation);
    }
    evaluate_entity(world, assertion)
}

fn evaluate_entity(world: &WorldSnapshot, assertion: &TestAssertion) -> Result<(), String> {
    let entity_id = assertion.entity.as_deref().ok_or_else(|| "Assertion must provide entity/field or observation.".to_string())?;
    let field = assertion.field.as_deref().ok_or_else(|| "Entity assertion must provide field.".to_string())?;
    let entity = world.entities.get(entity_id).ok_or_else(|| format!("Entity '{}' does not exist.", entity_id))?;
    let actual = match field {
        "transform.x" => entity.transform.x,
        "transform.y" => entity.transform.y,
        field => {
            return Err(format!("Unsupported assertion field '{field}'; currently supported fields are transform.x and transform.y."));
        }
    };
    if let Some(expected) = assertion.equals
        && (actual - expected).abs() > 0.000_001
    {
        return Err(format!("{} {} does not equal expected {}.", entity_id, field, expected));
    }
    if let Some(expected) = assertion.greater_than
        && actual <= expected
    {
        return Err(format!("{} {} = {} is not greater than {}.", entity_id, field, actual, expected));
    }
    if let Some(expected) = assertion.less_than
        && actual >= expected
    {
        return Err(format!("{} {} = {} is not less than {}.", entity_id, field, actual, expected));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    fn difference(actual: serde_json::Value, expected: serde_json::Value, subset: bool) -> Option<String> {
        super::json_difference(&actual, &expected, subset, &mut "v".to_string())
    }

    #[test]
    fn the_first_difference_names_its_path() {
        let actual = json!({"name": "guard", "stops": {"51A2A0": 31, "4EA02B": 4}, "list": [1, {"x": 2}]});
        assert_eq!(difference(actual.clone(), actual.clone(), false), None);
        assert_eq!(
            difference(actual.clone(), json!({"name": "guard", "stops": {"51A2A0": 30, "4EA02B": 4}, "list": [1, {"x": 2}]}), false)
                .as_deref(),
            Some("v.stops.51A2A0 = 31, expected 30")
        );
        assert_eq!(difference(actual.clone(), json!({"list": [1, {"x": 2.5}]}), true).as_deref(), Some("v.list[1].x = 2, expected 2.5"));
        assert_eq!(difference(actual.clone(), json!({"list": [1]}), true).as_deref(), Some("v.list has 2 items, expected 1"));
        assert_eq!(difference(actual.clone(), json!({"first": "none"}), true).as_deref(), Some("v.first is missing, expected \"none\""));
        assert_eq!(difference(json!({"a": 1, "b": 2}), json!({"a": 1}), false).as_deref(), Some("v.b = 2, not expected"));
    }

    #[test]
    fn a_range_says_which_side_the_number_is_on() {
        let outside = |actual: serde_json::Value, above, below| super::range_difference(&actual, above, below);
        assert_eq!(outside(json!(7), Some(0.0), None), None);
        assert_eq!(outside(json!(7), Some(6.0), Some(8.0)), None);
        assert_eq!(outside(json!("seven"), None, None), None);
        assert_eq!(outside(json!(0), Some(0.0), None).as_deref(), Some("is not greater than 0"));
        assert_eq!(outside(json!(8.5), Some(6.0), Some(8.0)).as_deref(), Some("is not less than 8"));
        assert_eq!(outside(json!("seven"), Some(0.0), None).as_deref(), Some("is not a number to compare"));
    }

    #[test]
    fn a_subset_compares_only_the_keys_it_gives_at_every_depth() {
        let actual = json!({"name": "guard", "same": 247, "stops": {"51A2A0": 31, "4EA02B": 4}});
        assert_eq!(difference(actual.clone(), json!({"name": "guard"}), true), None);
        assert_eq!(difference(actual.clone(), json!({"stops": {"4EA02B": 4.0}}), true), None);
        assert!(difference(actual.clone(), json!({"stops": {"4EA02B": 4.0}}), false).is_some());
        assert_eq!(difference(json!(4294967297.0), json!(4294967297u64), true), None);
    }
}
