//! Build public figure assets without publishing source paths or a UI screenshot.
use super::*;
use berlin_paper::tex::{commands, group};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ops::Range};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Asset {
    pub name: String,
    pub bytes: Vec<u8>,
}
impl Asset {
    fn new(bytes: Vec<u8>, extension: &str) -> Self {
        Self {
            name: format!("{}.{}", digest(&bytes), extension),
            bytes,
        }
    }
    pub fn valid(&self) -> bool {
        self.name.rsplit_once('.').is_some_and(|(hash, ext)| {
            matches!(ext, "png" | "jpg" | "jpeg" | "svg") && hash == digest(&self.bytes)
        })
    }
}

pub(super) struct Prepared {
    pub html_source: String,
    pub assets: Vec<Asset>,
    pub urls: BTreeMap<String, String>,
}

#[derive(Default)]
struct Assets {
    files: BTreeMap<String, Asset>,
    urls: BTreeMap<String, String>,
}

impl Assets {
    fn add(&mut self, source: String, asset: Asset, prefix: &str) {
        self.urls
            .insert(source, format!("{prefix}/assets/{}", asset.name));
        self.files.insert(asset.name.clone(), asset);
    }

    fn finish(self, html_source: String) -> Result<Prepared, Error> {
        let assets = self.files.into_values().collect::<Vec<_>>();
        if assets.iter().map(|asset| asset.bytes.len()).sum::<usize>() > 64 * 1024 * 1024 {
            bail!("generated figures exceed 64 MiB");
        }
        Ok(Prepared {
            html_source,
            assets,
            urls: self.urls,
        })
    }
}

pub(super) fn prepare(source: &Source, work: &Path, url_prefix: &str) -> Result<Prepared, Error> {
    let mut assets = Assets::default();
    for resource in &source.snapshot.resources {
        if let Some(asset) = prepare_image(work, resource)? {
            assets.add(
                resource.relative.to_string_lossy().into_owned(),
                asset,
                url_prefix,
            );
        }
    }
    let mut html_source = source.snapshot.expanded.clone();
    replace_tikz(source, work, url_prefix, &mut html_source, &mut assets)?;
    let html_source = prepare_pandoc_class(source, html_source)?;
    assets.finish(html_source)
}

fn prepare_image(work: &Path, resource: &sources::Resource) -> Result<Option<Asset>, Error> {
    let asset = match resource
        .relative
        .extension()
        .and_then(|value| value.to_str())
    {
        Some("pdf") => convert_pdf(
            work,
            resource.relative.to_str().context("non-UTF-8 image path")?,
            "converted-figure.svg",
        )?,
        Some(extension @ ("png" | "jpg" | "jpeg")) => Asset::new(resource.bytes.clone(), extension),
        _ => return Ok(None),
    };
    Ok(Some(asset))
}

fn tikz_ranges(html_source: &str) -> Result<Vec<Range<usize>>, Error> {
    let mut ranges = Vec::new();
    let mut start = None;
    for token in commands(html_source)
        .into_iter()
        .filter(|token| matches!(token.name, "begin" | "end"))
    {
        let (name, tail) = group(&html_source[token.end..])?;
        if name != "tikzpicture" {
            continue;
        }
        if token.name == "begin" {
            if start.replace(token.start).is_some() {
                bail!("nested TikZ pictures are unsupported");
            }
        } else {
            ranges
                .push(start.take().context("unmatched TikZ end")?..html_source.len() - tail.len());
        }
    }
    if start.is_some() {
        bail!("unclosed TikZ picture");
    }
    if ranges.len() > 32 {
        bail!("paper exceeds 32 TikZ pictures");
    }
    Ok(ranges)
}

fn replace_tikz(
    source: &Source,
    work: &Path,
    url_prefix: &str,
    html_source: &mut String,
    assets: &mut Assets,
) -> Result<(), Error> {
    let mut replacements = Vec::new();
    for (index, range) in tikz_ranges(html_source)?.into_iter().enumerate() {
        let stem = format!("berlin-tikz-{index}");
        let latex = tikz_document(source, &html_source[range.clone()]);
        let asset = Asset::new(
            crate::tasks::graphics::render_in(
                work,
                &stem,
                &latex,
                crate::tasks::graphics::Engine::PdfLatex,
            )?,
            "svg",
        );
        let path = format!("{stem}.svg");
        replacements.push((range, format!("\\includegraphics{{{path}}}")));
        assets.add(path, asset, url_prefix);
    }
    for (range, replacement) in replacements.into_iter().rev() {
        html_source.replace_range(range, &replacement);
    }
    Ok(())
}

fn tikz_document(source: &Source, picture: &str) -> String {
    let libraries = &source.snapshot.details.tikz_libraries;
    let load_libraries = if libraries.is_empty() {
        String::new()
    } else {
        format!("\\usetikzlibrary{{{}}}", libraries.join(","))
    };
    format!(
        "\\documentclass[tikz,border=4pt]{{standalone}}\n\\usepackage{{amsmath,amssymb}}\n{load_libraries}\n{}\n{}\n\\begin{{document}}\n{picture}\n\\end{{document}}\n",
        source.snapshot.class_macros, source.snapshot.details.macros,
    )
}

fn prepare_pandoc_class(source: &Source, mut html_source: String) -> Result<String, Error> {
    // Pandoc does not load local .cls definitions. Supply their validated inline
    // macros explicitly and the base class, keeping the real class in the PDF.
    let token = commands(&html_source)
        .into_iter()
        .find(|c| c.name == "documentclass")
        .context("missing class")?;
    let (_, rest) = berlin_paper::tex::optional(&html_source[token.end..])?;
    let (_, tail) = group(rest)?;
    let end = html_source.len() - tail.len();
    html_source.replace_range(
        token.start..end,
        &format!("\\documentclass{{{}}}", source.snapshot.base_class),
    );
    Ok(html_source.replacen(
        "\\begin{document}",
        &format!("{}\n\\begin{{document}}", source.snapshot.class_macros),
        1,
    ))
}

fn convert_pdf(work: &Path, input: &str, output: &str) -> Result<Asset, Error> {
    Ok(Asset::new(
        crate::tasks::graphics::pdf_to_svg(work, input, output)?,
        "svg",
    ))
}

pub(super) fn rewrite_images(
    ast: &mut serde_json::Value,
    urls: &BTreeMap<String, String>,
) -> Result<(), Error> {
    match ast {
        serde_json::Value::Object(object) => {
            if object.get("t").and_then(|v| v.as_str()) == Some("Image") {
                rewrite_image(object, urls)?;
            }
            for value in object.values_mut() {
                rewrite_images(value, urls)?;
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                rewrite_images(value, urls)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn rewrite_image(
    object: &mut serde_json::Map<String, serde_json::Value>,
    urls: &BTreeMap<String, String>,
) -> Result<(), Error> {
    let source = object
        .get_mut("c")
        .and_then(|value| value.get_mut(2))
        .and_then(|value| value.get_mut(0))
        .context("invalid Pandoc image")?;
    let url = urls
        .get(source.as_str().context("invalid image source")?)
        .context("image was not a declared paper resource")?;
    *source = url.clone().into();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_only_declared_images() {
        let mut ast = serde_json::json!({"blocks":[{"t":"Image","c":[[],[],["source.png",""]]}]});
        assert!(rewrite_images(&mut ast, &BTreeMap::new()).is_err());
        rewrite_images(
            &mut ast,
            &BTreeMap::from([("source.png".into(), "/papers/assets/figure.png".into())]),
        )
        .unwrap();
        assert_eq!(ast["blocks"][0]["c"][2][0], "/papers/assets/figure.png");
    }

    #[test]
    fn reports_unpaired_and_nested_tikz_before_rendering() {
        let picture = r"\begin{tikzpicture}\draw (0,0) -- (1,1);\end{tikzpicture}";
        let source = format!("Before {picture}. After.");
        let ranges = tikz_ranges(&source).unwrap();
        let [range] = ranges.as_slice() else {
            panic!("expected one TikZ picture")
        };
        assert_eq!(&source[range.clone()], picture);
        for invalid in [
            r"\end{tikzpicture}",
            r"\begin{tikzpicture}",
            r"\begin{tikzpicture}\begin{tikzpicture}\end{tikzpicture}\end{tikzpicture}",
        ] {
            assert!(tikz_ranges(invalid).is_err());
        }
    }
}
