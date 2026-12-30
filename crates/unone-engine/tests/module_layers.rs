//! The core's modules form layers, in every folder: none needs, through those beside it, a module that needs it.
//! What both sides want belongs below both of them. A module and what is inside it are one, so they may name each other.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

type Names = Vec<String>;

/// The paths of a `use` tree, or the one path, at the start of `text`, each with what its end is called there.
fn paths(text: &str) -> Vec<(Names, String)> {
    let mut words = Vec::new();
    for part in text.split_inclusive(|c: char| !(c.is_alphanumeric() || c == '_')) {
        let (word, mark) = match part.char_indices().last() {
            Some((at, c)) if !(c.is_alphanumeric() || c == '_') => (&part[..at], &part[at..]),
            _ => (part, ""),
        };
        words.extend([word, mark.trim()].into_iter().filter(|w| !w.is_empty()));
    }
    let mut found = Vec::new();
    tree(&words, &mut 0, &[], &mut found);
    found
}

fn tree(words: &[&str], at: &mut usize, above: &[String], found: &mut Vec<(Names, String)>) {
    let word = |at: usize| words.get(at).copied().unwrap_or("");
    if word(*at) == "{" {
        while !["}", ""].contains(&word(*at)) {
            *at += 1;
            tree(words, at, above, found);
        }
        *at += 1;
        return;
    }
    let mut name = word(*at);
    if !name.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        return;
    }
    let path = [above, &[name.to_owned()]].concat();
    *at += 1;
    if word(*at) == ":" && word(*at + 1) == ":" {
        *at += 2;
        return tree(words, at, &path, found);
    }
    if word(*at) == "as" {
        name = word(*at + 1);
        *at += 2;
    }
    found.push((path, name.into()));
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

/// One source file: where its module is, what it says, and the paths it names, all from the crate's root.
struct File {
    module: Names,
    code: String,
    needs: Vec<Names>,
}

fn read(path: &Path, module: Names, into: &mut Vec<File>) {
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
            if name != "tests" && !name.ends_with("_tests") {
                read(&path, if name == "lib" { vec![] } else { [&module[..], &[name]].concat() }, into);
            }
        }
    } else if path.extension().is_some_and(|e| e == "rs") {
        let code = code(path);
        into.push(File { needs: needs(&code, &module), module, code });
    }
}

/// Every path in `code` that starts at the crate or above `module`.
fn needs(code: &str, module: &[String]) -> Vec<Names> {
    let from_crate = code.split("crate::").skip(1).flat_map(paths).map(|(path, _)| path);
    let mut found: Vec<Names> = from_crate.collect();
    let mut rest = code;
    while let Some(at) = rest.find("super::") {
        rest = &rest[at..];
        let up = rest.split("super::").take_while(|between| between.is_empty()).count();
        rest = &rest[up * "super::".len()..];
        if let Some(depth) = module.len().checked_sub(up) {
            found.extend(paths(rest).into_iter().map(|(path, _)| [&module[..depth], &path].concat()));
        }
    }
    found
}

/// The modules right inside `folder` that need each other, and whom they need.
fn circles(folder: &[String], files: &[File]) -> BTreeMap<String, BTreeSet<String>> {
    let inside = |path: &[String]| path.strip_prefix(folder).and_then(|rest| rest.first()).cloned();
    let modules: BTreeSet<String> = files.iter().filter_map(|file| inside(&file.module)).collect();
    // What the folder's own file takes from them, they also find under its name.
    let own = files.iter().find(|file| file.module == folder).map_or("", |file| &file.code);
    let taken = own.split("use ").skip(1).flat_map(|rest| paths(rest.split(';').next().unwrap()));
    let homes: BTreeMap<String, String> =
        taken.map(|(mut path, name)| (name, path.swap_remove(0))).filter(|(_, home)| modules.contains(home)).collect();
    let mut needs = BTreeMap::<String, BTreeSet<String>>::new();
    for file in files {
        let Some(module) = inside(&file.module) else { continue };
        let named = file.needs.iter().filter_map(|path| inside(path));
        let homes = named.filter_map(|name| if modules.contains(&name) { Some(name) } else { homes.get(&name).cloned() });
        needs.entry(module.clone()).or_default().extend(homes.filter(|home| *home != module));
    }
    // Take away the modules at the bottom and at the top until none is left there.
    loop {
        let wanted: BTreeSet<String> = needs.values().flatten().cloned().collect();
        let before = needs.values().map(BTreeSet::len).sum::<usize>();
        needs.retain(|module, needed| wanted.contains(module) && !needed.is_empty());
        let held: BTreeSet<String> = needs.keys().cloned().collect();
        needs.values_mut().for_each(|needed| needed.retain(|module| held.contains(module)));
        if needs.values().map(BTreeSet::len).sum::<usize>() == before {
            return needs;
        }
    }
}

#[test]
fn no_module_needs_itself_through_those_beside_it() {
    let mut files = Vec::new();
    read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), vec![], &mut files);
    let folders: BTreeSet<&[String]> = files.iter().filter_map(|file| file.module.split_last()).map(|(_, folder)| folder).collect();
    assert!(folders.len() > 20, "the folders were not understood");
    let found: BTreeMap<String, _> = folders
        .into_iter()
        .map(|folder| (format!("src/{}", folder.join("/")), circles(folder, &files)))
        .filter(|(_, c)| !c.is_empty())
        .collect();
    assert!(found.is_empty(), "modules that need each other: {found:#?}");
}

#[test]
fn a_circle_is_found_at_any_depth_and_under_a_name_the_folder_gives() {
    let file = |module: &str, code: &str| {
        let module: Names = module.split('/').filter(|name| !name.is_empty()).map(str::to_owned).collect();
        File { needs: needs(code, &module), module, code: code.into() }
    };
    let files = [
        file("", "pub use a::Thing;\nmod a;\nmod b;"),
        file("a", "use crate::c::Other;\nmod x;\nmod y;\nuse x::Early;"),
        file("a/x", "use super::y::{self, Late as L};"),
        file("a/y", "fn f(_: super::Early) {}"),
        file("b", "use crate::{Thing, c::d};"),
        file("c", "fn f() { crate::b::g() }"),
    ];
    let names = |folder: &[String]| circles(folder, &files).into_keys().collect::<Vec<_>>();
    assert_eq!(names(&["a".into()]), ["x", "y"]);
    assert_eq!(names(&[]), ["a", "b", "c"], "b needs a by the name the crate gives its Thing");
}
