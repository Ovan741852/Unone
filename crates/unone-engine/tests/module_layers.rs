//! The core's top-level modules form layers: none needs, through others, a
//! module that needs it. A type both sides want belongs below both of them.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

/// The names a `use` tree or a path starting at `text` brings in: each one's
/// first segment, and what it is called afterwards.
fn names(text: &str) -> Vec<(String, String)> {
    let mut words = Vec::new();
    for part in text.split_inclusive(|c: char| !(c.is_alphanumeric() || c == '_')) {
        let (word, mark) = match part.char_indices().last() {
            Some((at, c)) if !(c.is_alphanumeric() || c == '_') => (&part[..at], &part[at..]),
            _ => (part, ""),
        };
        words.extend([word, mark.trim()].into_iter().filter(|w| !w.is_empty()));
    }
    let mut found = Vec::new();
    tree(&words, &mut 0, None, &mut found);
    found
}

fn tree(words: &[&str], at: &mut usize, first: Option<&str>, found: &mut Vec<(String, String)>) {
    let word = |at: usize| words.get(at).copied().unwrap_or("");
    if word(*at) == "{" {
        while !["}", ""].contains(&word(*at)) {
            *at += 1;
            tree(words, at, first, found);
        }
        *at += 1;
        return;
    }
    let mut name = word(*at);
    if !name.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        return;
    }
    let first = first.unwrap_or(name);
    *at += 1;
    if word(*at) == ":" && word(*at + 1) == ":" {
        *at += 2;
        return tree(words, at, Some(first), found);
    }
    if word(*at) == "as" {
        name = word(*at + 1);
        *at += 2;
    }
    found.push((first.into(), name.into()));
}

/// The code of one file without its comments and its inline tests.
fn code(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let tests = lines
        .windows(2)
        .position(|l| l[0].starts_with("#[cfg(") && l[0].contains("test") && l[1].starts_with("mod ") && l[1].ends_with('{'));
    lines[..tests.unwrap_or(lines.len())].iter().map(|line| line.split("//").next().unwrap()).collect::<Vec<_>>().join("\n")
}

fn read(path: &Path, into: &mut String) {
    let name = path.file_stem().unwrap().to_str().unwrap();
    if name == "tests" || name.ends_with("_tests") {
        return;
    }
    if path.is_dir() {
        fs::read_dir(path).unwrap().for_each(|entry| read(&entry.unwrap().path(), into));
    } else if path.extension().is_some_and(|e| e == "rs") {
        into.push_str(&code(path));
    }
}

#[test]
fn no_top_level_module_needs_itself_through_another() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut modules = BTreeMap::<String, String>::new();
    for entry in fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        read(&path, modules.entry(path.file_stem().unwrap().to_str().unwrap().into()).or_default());
    }
    let root = modules.remove("lib").unwrap();
    let homes: BTreeMap<String, String> = root
        .split("pub use ")
        .skip(1)
        .flat_map(|rest| names(rest.split(';').next().unwrap()))
        .map(|(module, name)| (name, module))
        .collect();
    assert!(homes.get("SceneFile").is_some_and(|home| home == "scene"), "the crate's own names were not understood");

    let mut needs = BTreeMap::<&str, BTreeSet<&str>>::new();
    for (module, code) in &modules {
        for (name, _) in code.split("crate::").skip(1).flat_map(names) {
            let home = modules.get_key_value(&name).map(|(home, _)| home).or(homes.get(&name));
            if let Some(home) = home.filter(|home| *home != module) {
                needs.entry(module).or_default().insert(home);
            }
        }
    }
    // Take away the modules at the bottom and at the top until none is left there.
    loop {
        let wanted: BTreeSet<&str> = needs.values().flatten().copied().collect();
        let held: BTreeSet<&str> = needs.iter().filter(|(m, n)| wanted.contains(*m) && !n.is_empty()).map(|(m, _)| *m).collect();
        let before = needs.values().map(BTreeSet::len).sum::<usize>();
        needs.retain(|module, _| held.contains(module));
        needs.values_mut().for_each(|needed| needed.retain(|module| held.contains(module)));
        if needs.values().map(BTreeSet::len).sum::<usize>() == before {
            break;
        }
    }
    assert!(needs.is_empty(), "modules that need each other: {needs:#?}");
}
