//! The calls the golden makes: the argument matrix and its Luau spelling.
use super::*;

/// One request to the driver: a tick that does nothing, an `api` call built
/// from value labels, or a hand-written case.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Request {
    Noop,
    Call { path: String, colon: bool, args: Vec<&'static str> },
    Case(String),
}

impl Request {
    pub(super) fn call(path: &str, args: &[&'static str]) -> Self {
        Request::Call { path: path.to_string(), colon: false, args: args.to_vec() }
    }

    pub(super) fn colon(path: &str, args: &[&'static str]) -> Self {
        Request::Call { path: path.to_string(), colon: true, args: args.to_vec() }
    }

    pub(super) fn with_extra(&self) -> Self {
        match self {
            Request::Call { path, colon, args } => {
                let mut args = args.clone();
                args.push("extra");
                Request::Call { path: path.clone(), colon: *colon, args }
            }
            other => other.clone(),
        }
    }

    /// `audio.set(id, proxy)`, or `audio:set(id)` for method syntax.
    pub(super) fn describe(&self) -> String {
        match self {
            Request::Noop => "noop".to_string(),
            Request::Case(name) => name.clone(),
            Request::Call { path, colon, args } => {
                let shown = match (colon, path.rsplit_once('.')) {
                    (true, Some((parent, name))) => format!("{parent}:{name}"),
                    _ => path.clone(),
                };
                format!("{shown}({})", args.join(", "))
            }
        }
    }

    /// The request as a Luau table for the plan module.
    pub(super) fn lua(&self) -> String {
        match self {
            Request::Noop => "{ kind = \"noop\" }".to_string(),
            Request::Case(name) => format!("{{ kind = \"case\", name = {} }}", lua_string(name)),
            Request::Call { path, colon, args } => {
                let labels: Vec<String> = colon.then_some("self").into_iter().chain(args.iter().copied()).map(lua_string).collect();
                format!("{{ kind = \"call\", path = {}, args = {{ {} }} }}", lua_string(path), labels.join(", "))
            }
        }
    }
}

/// Plan names are API paths, labels and case names: plain ASCII.
pub(super) fn lua_string(text: &str) -> String {
    assert!(text.chars().all(|c| c.is_ascii_graphic() && c != '"' && c != '\\'), "unexpected plan text {text:?}");
    format!("\"{text}\"")
}

/// The calls made for each function in the update and view contexts.
pub(super) fn call_matrix(path: &str) -> Vec<Request> {
    let mut requests = vec![Request::call(path, &[])];
    for arity in 1..=3 {
        for value in VALUES {
            requests.push(Request::call(path, &vec![value; arity]));
        }
    }
    requests.push(Request::call(path, &["buf"]));
    for value in ["int", "float", "numstr", "true", "empty", "proxy", "fn", "buf"] {
        requests.push(Request::call(path, &["id", value]));
    }
    for args in [
        &["id3"][..],
        &["id3", "proxy"],
        &["id", "numstr", "proxy"],
        &["id", "id", "proxy"],
        &["id", "int", "int"],
        &["id", "proxy", "fn"],
        &["proxy", "fn"],
        &["empty", "fn"],
        &["nil", "id"],
        &["numstr", "buf"],
        &["boom"],
        &["id", "boom"],
        &["boom", "boom"],
    ] {
        requests.push(Request::call(path, args));
    }
    requests.push(Request::colon(path, &[]));
    requests.push(Request::colon(path, &["id"]));
    requests
}

/// A disabled stub ignores its arguments; a few shapes show that it does.
pub(super) fn off_matrix(path: &str) -> Vec<Request> {
    vec![
        Request::call(path, &[]),
        Request::call(path, &["id"]),
        Request::call(path, &["proxy"]),
        Request::call(path, &["id", "proxy"]),
        Request::call(path, &["boom"]),
        Request::call(path, &["int", "int", "int"]),
        Request::colon(path, &[]),
    ]
}
