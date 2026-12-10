//! Asset evidence in Luau source: literals, source paths, template candidates
//! and one-hop calls of the named helpers that hold them.
use super::{
    lexer::{Token, tokens},
    *,
};

pub(super) fn scan_luau(text: &str, path: &str, index: &mut AssetUsageIndex) {
    let tokens = match tokens(text) {
        Ok(tokens) => tokens,
        Err(error) => {
            issue(&mut index.scope, format!("{path}: {error}"));
            return;
        }
    };
    let lines = Lines::new(text);
    let names = AssetNames::new(&index.assets);
    let helpers = named_helpers(&tokens);
    let mut dependencies: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (i, token) in tokens.iter().enumerate() {
        let asset_field = i >= 2 && tokens[i - 1].value == "=" && tokens[i - 2].value == "asset";
        let (ids, kind) = names.classify(token, asset_field, &index.assets);
        if ids.is_empty() && !asset_field && token.value != "<interpolation>" {
            continue;
        }
        if !ids.is_empty()
            && let Some((name, _, _)) = helpers
                .iter()
                .filter(|(_, start, end)| *start < i && i < *end)
                .min_by_key(|(_, start, end)| end - start)
        {
            dependencies
                .entry(name.clone())
                .or_default()
                .extend(ids.iter().cloned());
        }
        add(index, lines.reference(path, token.offset, ids, kind, None));
    }
    for (i, token) in tokens.iter().enumerate().filter(|(i, token)| {
        !token.string && tokens.get(i + 1).is_some_and(|next| next.value == "(")
    }) {
        let Some(name) = called_name(&tokens, i) else {
            continue;
        };
        let Some(ids) = dependencies.get(&name) else {
            continue;
        };
        let ids = ids.iter().cloned().collect();
        add(index, lines.reference(path, token.offset, ids, "template_call", Some(name)));
    }
}

/// The declared assets by source path, and by the shorthand names a template
/// could build them from.
struct AssetNames {
    by_source: BTreeMap<String, Vec<String>>,
    by_shorthand: BTreeMap<String, BTreeSet<String>>,
}

impl AssetNames {
    fn new(assets: &BTreeMap<String, String>) -> Self {
        let mut by_source: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut by_shorthand: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (id, source) in assets {
            by_source.entry(source.clone()).or_default().push(id.clone());
            // Derive complete shorthand names only; arbitrary hyphen prefixes like "shop" produce noisy false families.
            for start in std::iter::once(0).chain(
                id.char_indices()
                    .filter(|(_, ch)| matches!(ch, '/' | '_' | ':'))
                    .map(|(at, ch)| at + ch.len_utf8()),
            ) {
                let suffix = &id[start..];
                if suffix.len() >= 3 {
                    by_shorthand.entry(suffix.into()).or_default().insert(id.clone());
                }
            }
        }
        Self { by_source, by_shorthand }
    }

    /// The assets a token may name, and what kind of evidence it is.
    fn classify(&self, token: &Token, asset_field: bool, assets: &BTreeMap<String, String>) -> (Vec<String>, &'static str) {
        if !token.string {
            return (Vec::new(), "dynamic_asset_expression");
        }
        if assets.contains_key(&token.value) {
            (vec![token.value.clone()], if asset_field { "asset_field" } else { "literal" })
        } else if let Some(ids) = self.by_source.get(token.value.as_str()) {
            (ids.clone(), "source_path")
        } else {
            // ponytail: lexical template candidates, not a fabricated call graph. A precomputed name index avoids an assets × strings scan.
            let ids = self
                .by_shorthand
                .get(token.value.as_str())
                .map(|ids| ids.iter().cloned().collect())
                .unwrap_or_default();
            (ids, if asset_field { "unresolved_asset_literal" } else { "template_prefix" })
        }
    }
}

/// A source's lines, to place a token by line and column.
struct Lines<'a> {
    text: &'a str,
    lines: Vec<&'a str>,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Self {
        let mut starts = vec![0];
        for (at, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(at + 1);
            }
        }
        Self { text, lines: text.lines().collect(), starts }
    }

    /// Evidence at byte `offset`: its 1-based line and column, and the
    /// trimmed line, at most 300 characters.
    fn reference(&self, path: &str, offset: usize, asset_ids: Vec<String>, kind: &str, via: Option<String>) -> AssetUsageReference {
        let line = self.starts.partition_point(|start| *start <= offset);
        AssetUsageReference {
            asset_ids,
            path: path.into(),
            line,
            column: self.text[self.starts[line - 1]..offset].chars().count() + 1,
            kind: kind.into(),
            evidence: self
                .lines
                .get(line - 1)
                .unwrap_or(&"")
                .trim()
                .chars()
                .take(300)
                .collect(),
            via,
            json_pointer: None,
        }
    }
}

/// The dotted name called at token `i` (`a.b:c` before `(`), or None when it
/// is a function declaring itself.
fn called_name(tokens: &[Token], i: usize) -> Option<String> {
    let mut start = i;
    while start >= 2
        && matches!(tokens[start - 1].value.as_str(), "." | ":")
        && !tokens[start - 2].string
    {
        start -= 2;
    }
    if start > 0 && tokens[start - 1].value == "function" {
        return None;
    }
    Some(tokens[start..=i].iter().map(|token| token.value.as_str()).collect())
}

fn named_helpers(tokens: &[Token]) -> Vec<(String, usize, usize)> {
    // ponytail: conservative lexical blocks for one-hop helper candidates; no whole-program binding/data-flow solver.
    let mut stack: Vec<(&str, Option<(String, usize)>)> = Vec::new();
    let mut functions = Vec::new();
    let mut pending_do = 0;
    for (i, token) in tokens.iter().enumerate().filter(|(_, token)| !token.string) {
        match token.value.as_str() {
            "function" => {
                let mut name = String::new();
                let mut at = i + 1;
                while let Some(next) = tokens
                    .get(at)
                    .filter(|next| !next.string && next.value != "(")
                {
                    if next
                        .value
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':'))
                    {
                        name.push_str(&next.value);
                        at += 1;
                    } else {
                        break;
                    }
                }
                stack.push((
                    "function",
                    (!name.is_empty() && tokens.get(at).is_some_and(|token| token.value == "("))
                        .then_some((name, i)),
                ));
            }
            // Expression-if has no matching end; keep it out of statement blocks.
            "if" if i == 0 || !matches!(tokens[i - 1].value.as_str(), "=" | "(" | "," | "return") => {
                stack.push(("if", None));
            }
            "for" | "while" => {
                stack.push(("loop", None));
                pending_do += 1;
            }
            "do" => {
                if pending_do > 0 {
                    pending_do -= 1;
                } else {
                    stack.push(("do", None));
                }
            }
            "repeat" => stack.push(("repeat", None)),
            "until" if stack.last().is_some_and(|(kind, _)| *kind == "repeat") => {
                stack.pop();
            }
            "end" => {
                if let Some((_, Some((name, start)))) = stack.pop() {
                    functions.push((name, start, i));
                }
            }
            _ => {}
        }
    }
    functions
}
