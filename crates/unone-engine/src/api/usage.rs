//! Which engine APIs a game's scripts name, so a host with an older or smaller engine knows before starting it.
use std::collections::{BTreeMap, BTreeSet};

use super::descriptors::descriptors;

/// Names from the API index that `sources` call through `api.…`, or through a local such as `local ui = api.ui`.
/// Text the scan cannot follow is left out: a host still has to report what fails when the game runs.
pub fn used_by<'a>(sources: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let known: BTreeSet<String> = descriptors().into_iter().map(|descriptor| descriptor.name).collect();
    let mut used = BTreeSet::new();
    for source in sources {
        let chains = chains(source);
        let mut aliases: BTreeMap<&str, String> = BTreeMap::new();
        for pair in chains.windows(3) {
            if let [local, name, value] = pair
                && local == &["local"]
                && name.len() == 1
                && let Some(path) = api_path(value, &aliases)
                && !known.contains(&path)
            {
                aliases.insert(name[0], path);
            }
        }
        for chain in &chains {
            let Some(path) = api_path(chain, &aliases) else { continue };
            let mut name = path.as_str();
            loop {
                if known.contains(name) {
                    used.insert(name.to_owned());
                    break;
                }
                let Some((shorter, _)) = name.rsplit_once('.') else { break };
                name = shorter;
            }
        }
    }
    used.into_iter().collect()
}

/// What follows `api.` in a chain, or in the local its first name stands for.
fn api_path(chain: &[&str], aliases: &BTreeMap<&str, String>) -> Option<String> {
    if let Some(at) = chain.iter().position(|name| *name == "api") {
        return (at + 1 < chain.len()).then(|| chain[at + 1..].join("."));
    }
    let head = aliases.get(chain[0])?;
    Some(std::iter::once(head.as_str()).chain(chain[1..].iter().copied()).collect::<Vec<_>>().join("."))
}

/// Runs of names joined by dots, in order: `api.ui.setRoot` is one run of three.
fn chains(source: &str) -> Vec<Vec<&str>> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out: Vec<Vec<&str>> = Vec::new();
    let mut joined = false;
    let mut rest = source;
    while let Some(first) = rest.chars().next() {
        if word(first) {
            let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
            let (name, after) = rest.split_at(end);
            if joined && let Some(last) = out.last_mut() {
                last.push(name);
            } else {
                out.push(vec![name]);
            }
            joined = after.starts_with('.') && !after.starts_with("..");
            rest = if joined { &after[1..] } else { after };
        } else {
            joined = false;
            rest = &rest[first.len_utf8()..];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_name_list_that_players_carry_matches_the_index() {
        let names = super::descriptors().into_iter().map(|d| d.name).collect::<std::collections::BTreeSet<_>>();
        let names = names.into_iter().collect::<Vec<_>>().join("\n") + "\n";
        if std::env::var_os("UNONE_UPDATE_API_NAMES").is_some() {
            std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/src/api/names.txt"), &names).unwrap();
            return;
        }
        assert_eq!(crate::API_NAMES.replace("\r\n", "\n"), names, "run this test once with UNONE_UPDATE_API_NAMES=1");
    }

    #[test]
    fn names_the_apis_a_script_calls_directly_or_through_a_local() {
        let main = "local ui = api.ui\nlocal paint = api.shader.setUniform\nui.setRoot(tree) -- api.ui.nothing\n\
            self.api.camera.setZoom(2) mine.texture.set() local t = api.texture t.set('a', b) x = 'a'..api.random.nextInt(1,2)";
        assert_eq!(super::used_by([main]), ["camera.setZoom", "random.nextInt", "shader.setUniform", "texture.set", "ui.setRoot"]);
        assert!(super::used_by(["return {update=function(api) end}", ""]).is_empty());
    }
}
