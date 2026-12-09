//! `api.hostTime`: samples of the host's clock, recorded so a replay reads
//! the same values.
use super::Value;
use super::namespace::{Arg, Namespace, Ungated};

pub(super) fn host_time(ns: &Namespace<'_, Ungated>) -> mlua::Result<()> {
    // Has never refused inside a UI view.
    ns.change_allowed_in_view("sample", |sim, Tag(tag): Tag| {
        match tag {
            Some(tag) => sim.host_time_mut().sample(tag),
            None => sim.host_time_mut().invalid_tag(),
        }
        .map_err(mlua::Error::RuntimeError)
    })
}

/// The sample's tag: a UTF-8 string, or nothing for any other value, which
/// `sample` records as an invalid tag rather than an argument error.
struct Tag(Option<String>);

impl Arg for Tag {
    type Raw = Value;
    fn decode(tag: Value) -> mlua::Result<Self> {
        Ok(Tag(match tag {
            Value::String(value) => value.to_str().ok().map(|s| s.to_owned()),
            _ => None,
        }))
    }
}
