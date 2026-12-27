//! A material's own GLSL, written for WebGL, in the words of this interface.
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

use naga::ShaderStage;
use unone_engine::{ShaderMaterialDefinition, ShaderSamplerType};

use crate::glsl::{float_reads, int_reads, rows_of};

/// Functions of the source that take samplers, and which of their arguments those are.
type Takers<'a> = BTreeMap<&'a str, BTreeSet<usize>>;

const fn part_of_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The word at the start of `rest`, or the one character there.
fn piece(rest: &str) -> &str {
    let word = rest.find(|c| !part_of_word(c)).unwrap_or(rest.len());
    if word == 0 { &rest[..rest.chars().next().map_or(0, char::len_utf8)] } else { &rest[..word] }
}

/// `source` with a space for every character of a comment, so that lines and columns stay where they were.
fn without_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find("//").into_iter().chain(rest.find("/*")).min() {
        let (code, comment) = rest.split_at(at);
        let end = match comment.starts_with("//") {
            true => comment.find('\n').unwrap_or(comment.len()),
            false => comment[2..].find("*/").map_or(comment.len(), |end| end + 4),
        };
        out.push_str(code);
        out.extend(comment[..end].chars().map(|c| if c == '\n' { c } else { ' ' }));
        rest = &comment[end..];
    }
    out + rest
}

/// The sampler that a parameter declares: `const in highp sampler2D name`, where only the type must be there.
fn declared(parameter: &str) -> Option<(&str, ShaderSamplerType)> {
    let mut words = parameter.split_whitespace().skip_while(|word| matches!(*word, "const" | "in" | "lowp" | "mediump" | "highp"));
    let kind = match words.next()? {
        "sampler2D" => ShaderSamplerType::Float,
        "isampler2D" => ShaderSamplerType::Int,
        _ => return None,
    };
    let name = words.next().unwrap_or("");
    (words.next().is_none() && name.chars().all(part_of_word)).then_some((name, kind))
}

fn takers(source: &str) -> Takers<'_> {
    let mut found = Takers::new();
    let mut open: Vec<(&str, usize, usize)> = vec![]; // the word before the bracket, the argument, where that starts
    let (mut at, mut word) = (0, "");
    while at < source.len() {
        let piece = piece(&source[at..]);
        if matches!(piece, "," | ")")
            && let Some((function, argument, start)) = open.last_mut()
        {
            if declared(&source[*start..at]).is_some() {
                found.entry(function).or_default().insert(*argument);
            }
            (*argument, *start) = (*argument + 1, at + 1);
        }
        match piece {
            "(" => open.push((word, 0, at + 1)),
            ")" => drop(open.pop()),
            _ => {}
        }
        if !piece.trim().is_empty() {
            word = if piece.starts_with(part_of_word) { piece } else { "" };
        }
        at += piece.len();
    }
    found
}

/// What a function takes for a sampler: its picture, how that is read and, but for integers, whether its rows are stored
/// bottom first. GLSL lets a parameter have no name.
fn parameters(name: &str, kind: ShaderSamplerType) -> String {
    let named = |part: &str| if name.is_empty() { String::new() } else { format!(" unone_{part}_{name}") };
    match kind {
        ShaderSamplerType::Float => format!("texture2D{},sampler{},float{}", named("image"), named("reads"), named("rows")),
        ShaderSamplerType::Int => format!("itexture2D{},sampler{}", named("image"), named("reads")),
    }
}

/// How a function reads the samplers it was handed.
fn handed_reads(stage: ShaderStage) -> String {
    let [float, int] = [ShaderSamplerType::Float, ShaderSamplerType::Int].map(|kind| parameters("it", kind) + ",");
    float_reads(stage, "of", &float, "unone_image_it,unone_reads_it", "unone_rows_it")
        + &int_reads("of", &int, "unone_image_it,unone_reads_it")
}

/// Where the text is read, for what a name means there.
struct Reader<'a> {
    material: &'a ShaderMaterialDefinition,
    takers: &'a Takers<'a>,
    /// The samplers that the function being read was handed.
    handed: Vec<(&'a str, ShaderSamplerType)>,
    /// For each open bracket, which arguments are samplers, and the argument.
    open: Vec<(Option<&'a BTreeSet<usize>>, usize)>,
    braces: usize,
    /// The word just before, if nothing but space came after it.
    word: &'a str,
}

impl<'a> Reader<'a> {
    /// What stands for the sampler `name` where a function takes one, in the order of `parameters`.
    fn sampler(&self, name: &str) -> Option<String> {
        let own = self.handed.iter().rfind(|(own, _)| *own == name).map(|(_, kind)| (*kind, format!("unone_rows_{name}")));
        let (kind, rows) = own.or_else(|| {
            let at = self.material.samplers.keys().position(|own| own == name)?;
            Some((self.material.samplers[name].kind, rows_of(at)))
        })?;
        Some(match kind {
            ShaderSamplerType::Float => format!("unone_image_{name},unone_reads_{name},{rows}"),
            ShaderSamplerType::Int => format!("unone_image_{name},unone_reads_{name}"),
        })
    }

    /// `texture(name,` and the like, for a sampler: the call that reads it here, and what follows the comma.
    fn read(&mut self, piece: &str, rest: &'a str) -> Option<(String, &'a str)> {
        let read = match piece {
            "texture" | "texture2D" => "texture",
            "textureLod" | "textureGrad" | "textureSize" | "texelFetch" => piece,
            _ => return None,
        };
        let (name, after) = rest.trim_start().strip_prefix('(')?.split_once(',')?;
        let name = name.trim();
        let sampler = self.sampler(name)?;
        self.open.push((None, 1));
        self.word = "";
        let handed = self.handed.iter().any(|(own, _)| *own == name);
        Some((if handed { format!("unone_{read}_of({sampler},") } else { format!("unone_{read}_{name}(") }, after))
    }

    /// Goes past `piece`; true where an argument starts that is a sampler.
    fn pass(&mut self, piece: &'a str) -> bool {
        match piece {
            "(" => self.open.push((self.takers.get(self.word), 0)),
            ")" => drop(self.open.pop()),
            "," => self.open.last_mut().into_iter().for_each(|(_, argument)| *argument += 1),
            "{" => self.braces += 1,
            "}" => self.braces = self.braces.saturating_sub(1),
            _ => {}
        }
        if self.braces == 0 && matches!(piece, "}" | ";") {
            self.handed.clear();
        }
        if !piece.trim().is_empty() {
            self.word = if piece.starts_with(part_of_word) { piece } else { "" };
        }
        matches!(piece, "(" | ",") && self.open.last().is_some_and(|(samplers, at)| samplers.is_some_and(|all| all.contains(at)))
    }

    /// The sampler at the start of `rest`, declared or handed on, and what follows it.
    fn argument(&mut self, rest: &'a str) -> Option<(String, &'a str)> {
        let (text, after) = rest.split_at(rest.find([',', ')'])?);
        let Some((name, kind)) = declared(text) else { return Some((self.sampler(text.trim())?, after)) };
        self.handed.push((name, kind));
        Some((parameters(name, kind), after))
    }
}

/// `source` with whole-word names of WebGL replaced by this interface's. GLSL ES hands a sampler to a function as one
/// thing; here it is a picture, a way to read it and which way up its rows are stored, so a function takes those.
pub(crate) fn adapted(material: &ShaderMaterialDefinition, stage: ShaderStage, source: &str) -> String {
    let source = if source.contains("sampler2D") { Cow::Owned(without_comments(source)) } else { Cow::Borrowed(source) };
    let takers = takers(&source);
    let mut out = if takers.is_empty() { String::with_capacity(source.len()) } else { handed_reads(stage) };
    let mut reader = Reader { material, takers: &takers, handed: vec![], open: vec![], braces: 0, word: "" };
    let mut rest = &*source;
    while !rest.is_empty() {
        let piece = piece(rest);
        rest = &rest[piece.len()..];
        if let Some((call, after)) = reader.read(piece, rest) {
            out.push_str(&call);
            rest = after;
            continue;
        }
        out.push_str(match piece {
            "gl_FragCoord" => "unone_at",
            "texture2D" => "unone_read",
            _ => piece,
        });
        if reader.pass(piece)
            && let Some((sampler, after)) = reader.argument(rest)
        {
            out.push_str(&sampler);
            rest = after;
        }
    }
    out
}
