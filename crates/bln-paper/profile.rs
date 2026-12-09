//! Explicit paper constructs checked before compilation, after resource expansion.
use crate::{Error, aux::group, unsupported};

pub fn validate_source(source: &str, bibliography_stem: Option<&str>) -> Result<(), Error> {
    let details = inspect_source(source)?;
    if details.bibliography.as_deref() != bibliography_stem {
        return Err(unsupported(
            "the supplied bibliography must match the source's bibliography argument exactly",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct SourceDetails {
    pub bibliography: Option<String>,
    pub bibliography_style: String,
    pub date: Option<String>,
    pub document_class: String,
    pub macros: String,
    pub tikz_libraries: Vec<String>,
}

pub fn inspect_source(source: &str) -> Result<SourceDetails, Error> {
    if source.len() > 1024 * 1024 {
        return Err(unsupported("LaTeX source exceeds 1 MiB"));
    }
    let source = without_comments(source);
    let (preamble, _) = source
        .split_once(r"\begin{document}")
        .ok_or_else(|| unsupported("expected one expanded LaTeX document"))?;
    let preamble = Preamble::parse(preamble)?;
    let document_class = preamble
        .document_class
        .filter(|_| preamble.hyperref)
        .ok_or_else(|| unsupported("the expanded paper requires a document class and hyperref"))?;
    let (bibliography, bibliography_style) = bibliography_in(&source)?;
    Ok(SourceDetails {
        bibliography,
        bibliography_style,
        date: preamble.date,
        document_class,
        macros: preamble.macros,
        tikz_libraries: preamble.tikz_libraries,
    })
}

#[derive(Default)]
struct Preamble {
    document_class: Option<String>,
    hyperref: bool,
    date: Option<String>,
    macros: String,
    tikz_libraries: Vec<String>,
}

impl Preamble {
    fn parse(source: &str) -> Result<Self, Error> {
        let mut preamble = Self::default();
        let mut rest = source.trim();
        while !rest.is_empty() {
            let (command, tail) = command(rest)?;
            if ["newcommand", "providecommand", "renewcommand"].contains(&command) {
                let definition = crate::tex::macro_definition(rest)?;
                preamble.macros.push_str(definition);
                preamble.macros.push('\n');
                rest = rest[definition.len()..].trim();
                continue;
            }
            let (options, tail) = options(tail)?;
            let (value, tail) = group(tail)?;
            preamble.apply(command, options, value)?;
            rest = tail.trim();
        }
        Ok(preamble)
    }

    fn apply(&mut self, command: &str, options: &str, value: &str) -> Result<(), Error> {
        match command {
            "documentclass" if self.document_class.is_none() && crate::tex::simple_name(value) => {
                validate_class_options(options)?;
                self.document_class = Some(value.into());
            }
            "usepackage" => {
                for package in value.split(',').map(str::trim) {
                    self.hyperref |= validate_package(package, options)?;
                }
            }
            _ => self.apply_without_options(command, options, value)?,
        }
        Ok(())
    }

    fn apply_without_options(
        &mut self,
        command: &str,
        options: &str,
        value: &str,
    ) -> Result<(), Error> {
        if !options.is_empty() {
            return Err(unsupported_preamble(command));
        }
        match command {
            "date" => {
                if self.date.replace(value.to_owned()).is_some() {
                    return Err(unsupported("duplicate date command"));
                }
            }
            "title" | "author" => {}
            "usetikzlibrary" => self.tikz_libraries.extend(parse_libraries(value)?),
            _ => return Err(unsupported_preamble(command)),
        }
        Ok(())
    }
}

fn unsupported_preamble(command: &str) -> Error {
    unsupported(format!("unsupported preamble command '\\{command}'"))
}

fn validate_class_options(options: &str) -> Result<(), Error> {
    const ALLOWED: &[&str] = &[
        "",
        "10pt",
        "11pt",
        "12pt",
        "a4paper",
        "letterpaper",
        "oneside",
        "twoside",
        "openany",
        "openright",
    ];
    if options
        .split(',')
        .all(|option| ALLOWED.contains(&option.trim()))
    {
        Ok(())
    } else {
        Err(unsupported("unsupported article class options"))
    }
}

fn validate_package(package: &str, options: &str) -> Result<bool, Error> {
    const PLAIN: &[&str] = &["amsmath", "amssymb", "amsfonts", "graphicx", "tikz"];
    if PLAIN.contains(&package) && options.is_empty() {
        return Ok(false);
    }
    const HYPERREF: &[&str] = &["", "hidelinks", "pdfusetitle"];
    if package == "hyperref"
        && options
            .split(',')
            .all(|option| HYPERREF.contains(&option.trim()))
    {
        return Ok(true);
    }
    Err(unsupported(format!(
        "unsupported package or options: '{package}'"
    )))
}

fn parse_libraries(value: &str) -> Result<Vec<String>, Error> {
    value.split(',').map(str::trim).map(parse_library).collect()
}

fn parse_library(library: &str) -> Result<String, Error> {
    if !library.is_empty()
        && library
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
    {
        Ok(library.into())
    } else {
        Err(unsupported("TikZ library must be a literal name"))
    }
}

fn bibliography_in(source: &str) -> Result<(Option<String>, String), Error> {
    let mut settings = BibliographySettings::default();
    let mut rest = source;
    while let Some(index) = rest.find('\\') {
        let (name, tail) = command(&rest[index..])?;
        rest = settings.apply(name, tail)?;
    }
    Ok((settings.name.map(str::to_owned), settings.style))
}

struct BibliographySettings<'a> {
    name: Option<&'a str>,
    style: String,
}

impl Default for BibliographySettings<'_> {
    fn default() -> Self {
        Self {
            name: None,
            style: "plain".into(),
        }
    }
}

const OUTSIDE_PROFILE: &[&str] = &[
    "input",
    "include",
    "def",
    "gdef",
    "newenvironment",
    "newtheorem",
    "setcounter",
    "addtocounter",
    "numberwithin",
];

impl<'a> BibliographySettings<'a> {
    fn apply(&mut self, name: &str, rest: &'a str) -> Result<&'a str, Error> {
        if OUTSIDE_PROFILE.contains(&name) {
            return Err(unsupported(format!(
                "'\\{name}' must be expanded by the source loader or is outside the paper profile"
            )));
        }
        match name {
            "begin" => {
                let (environment, tail) = group(rest)?;
                validate_environment(environment, tail)?;
                Ok(tail)
            }
            "bibliographystyle" => {
                let (style, tail) = group(rest)?;
                self.style = parse_style(style)?;
                Ok(tail)
            }
            "bibliography" => self.declare(rest),
            _ => Ok(rest),
        }
    }

    fn declare(&mut self, rest: &'a str) -> Result<&'a str, Error> {
        let (name, tail) = group(rest)?;
        if self.name.replace(name).is_some() {
            return Err(unsupported("only one bibliography is supported"));
        }
        Ok(tail)
    }
}

fn validate_environment(environment: &str, tail: &str) -> Result<(), Error> {
    const SUPPORTED: &[&str] = &[
        "document",
        "abstract",
        "equation",
        "equation*",
        "align*",
        "aligned",
        "bmatrix",
        "pmatrix",
        "matrix",
        "cases",
        "table",
        "tabular",
        "itemize",
        "enumerate",
        "quote",
        "figure",
        "tikzpicture",
        "scope",
    ];
    if !SUPPORTED.contains(&environment) {
        return Err(unsupported(format!(
            "unsupported environment '{environment}'"
        )));
    }
    if environment == "equation" {
        validate_numbered_equation(tail)?;
    }
    Ok(())
}

fn validate_numbered_equation(tail: &str) -> Result<(), Error> {
    let (body, _) = tail
        .split_once(r"\end{equation}")
        .ok_or_else(|| unsupported("unclosed equation"))?;
    if !body.contains(r"\label{") {
        return Err(unsupported("every numbered equation requires a label"));
    }
    Ok(())
}

fn parse_style(style: &str) -> Result<String, Error> {
    if ["plain", "unsrt", "abbrv", "alpha"].contains(&style) {
        Ok(style.into())
    } else {
        Err(unsupported(
            "supported BibTeX styles are plain, unsrt, abbrv and alpha",
        ))
    }
}

fn command(input: &str) -> Result<(&str, &str), Error> {
    let tail = input
        .strip_prefix('\\')
        .ok_or_else(|| unsupported("unexpected preamble text"))?;
    let end = tail
        .find(|ch: char| !ch.is_ascii_alphabetic())
        .unwrap_or(tail.len());
    let end = if end == 0 {
        tail.chars().next().map(char::len_utf8).unwrap_or(0)
    } else {
        end
    };
    Ok((&tail[..end], &tail[end..]))
}

fn options(input: &str) -> Result<(&str, &str), Error> {
    let input = input.trim_start();
    match input.strip_prefix('[') {
        None => Ok(("", input)),
        Some(tail) => tail
            .split_once(']')
            .ok_or_else(|| unsupported("unclosed options")),
    }
}

fn without_comments(source: &str) -> String {
    let mut result = String::new();
    for line in source.lines() {
        let mut escaped = false;
        for ch in line.chars() {
            if ch == '%' && !escaped {
                break;
            }
            result.push(ch);
            escaped = ch == '\\' && !escaped;
        }
        result.push('\n');
    }
    result
}
