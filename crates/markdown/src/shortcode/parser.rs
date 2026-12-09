use std::ops::Range;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Error;
use anyhow::anyhow;
use anyhow::bail;
use pest::Parser as PestParser;
use pest::Span;
use pest::iterators::Pair;
use pest_derive::Parser as PestParser;
use slugify::slugify;
use url::Url as ModuleSpecifier;

use crate::front_matter::FrontMatter;

#[derive(PestParser)]
#[grammar = "content.pest"]
struct ContentParser;

#[derive(PartialEq, Debug, Eq)]
pub(crate) struct Shortcode {
    pub(crate) name: String,
    pub(crate) args: tera::Value,
    pub(crate) span: Range<usize>,
    pub(crate) body: Option<String>,
    pub(crate) document_link: Option<String>,
}

fn parse_kwarg_value(pair: Pair<Rule>) -> tera::Value {
    let value = pair.into_inner().next().expect("literal value");
    match value.as_rule() {
        Rule::boolean => tera::Value::Bool(value.as_str() == "true"),
        Rule::string => tera::Value::String(replace_string_markers(value.as_str())),
        Rule::float => tera::to_value(value.as_str().parse::<f64>().unwrap()).unwrap(),
        Rule::int => tera::to_value(value.as_str().parse::<i64>().unwrap()).unwrap(),
        Rule::array => tera::Value::Array(value.into_inner().map(parse_kwarg_value).collect()),
        _ => unreachable!("Unknown literal: {value:?}"),
    }
}

fn parse_shortcode_call(pair: Pair<Rule>) -> (String, tera::Value) {
    let mut parts = pair.into_inner();
    let name = parts.next().expect("shortcode name").as_str().to_owned();
    let args = parts.map(|part| parse_shortcode_arg(part, &name)).collect();
    (name, tera::Value::Object(args))
}

fn parse_shortcode_arg(pair: Pair<Rule>, command: &str) -> (String, tera::Value) {
    let mut inner = pair.into_inner();
    let key = inner.next().expect("argument key or positional value");
    match key.as_rule() {
        Rule::ident => (
            key.as_str().into(),
            parse_kwarg_value(inner.next().expect("named argument value")),
        ),
        Rule::string => (
            command.into(),
            tera::Value::String(replace_string_markers(key.as_str())),
        ),
        _ => unreachable!("Unexpected shortcode argument: {key:?}"),
    }
}

pub(super) fn parse(specifier: &ModuleSpecifier, content: &str) -> Result<Vec<Shortcode>, Error> {
    let mut pairs = ContentParser::parse(Rule::page, content)
        .map_err(|error| anyhow!("shortcode parsing failed in {specifier}: {error}"))?;
    pairs
        .next()
        .expect("parsed page")
        .into_inner()
        .filter(|pair| {
            matches!(
                pair.as_rule(),
                Rule::inline_shortcode | Rule::ignored_inline_shortcode
            )
        })
        .map(|pair| parse_shortcode(pair, specifier))
        .collect()
}

fn parse_shortcode(pair: Pair<Rule>, specifier: &ModuleSpecifier) -> Result<Shortcode, Error> {
    let span = pair.as_span();
    let (name, args) = parse_shortcode_call(pair);
    match name.as_str() {
        "figure" => handle_figure(name, args, &span),
        "relref" => handle_relref(name, args, &span, specifier),
        _ => bail!("unsupported shortcode '{name}' in {specifier}"),
    }
}

fn handle_figure(name: String, value: tera::Value, span: &Span) -> Result<Shortcode, Error> {
    let src = get_string("src", &value).context("figure shortcode requires a 'src' argument")?;
    let src = escape_attribute(src);
    let alt = get_string("alt", &value)
        .map(|alt| format!(" alt=\"{}\"", escape_attribute(alt)))
        .unwrap_or_default();
    let template = if let Some(caption) = get_string("caption", &value) {
        format!(
            r#"<figure><img style="max-width:100%;" src="{src}"{alt}><figcaption>{caption}</figcaption></figure>"#,
        )
    } else {
        format!(r#"<img style="width:456px;margin-top:5px;margin-bottom:5px;" src="{src}"{alt}>"#)
    };

    Ok(Shortcode {
        name,
        args: value,
        span: span.start()..span.end(),
        body: Some(template),
        document_link: None,
    })
}

fn escape_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn handle_relref(
    name: String,
    value: tera::Value,
    span: &Span,
    specifier: &ModuleSpecifier,
) -> Result<Shortcode, Error> {
    let path = specifier
        .to_file_path()
        .map_err(|_| anyhow!("relref source is not a file URL: {specifier}"))?;
    let file_name =
        get_string("relref", &value).context("relref shortcode requires a target path")?;
    let (file_name, fragment) = file_name
        .split_once('#')
        .map_or((file_name, ""), |(file, fragment)| (file, fragment));
    let target = join(path, file_name).context("relref source has no parent directory")?;
    let metadata = read_front_matter_from_file(&target)
        .with_context(|| format!("unable to resolve relref target {}", target.display()))?;
    let title = metadata.title.context("relref target has no title")?;
    let fragment = if fragment.is_empty() {
        String::new()
    } else {
        format!("#{fragment}")
    };
    let template = format!("/notes/{}.html{fragment}", slugify!(&title));
    let document_link = metadata.id.map(|id| format!("id:{id}{fragment}"));
    Ok(Shortcode {
        name,
        args: value,
        span: span.start()..span.end(),
        body: Some(template),
        document_link,
    })
}

fn replace_string_markers(input: &str) -> String {
    let marker = input.chars().next().unwrap();
    let value = &input[marker.len_utf8()..input.len() - marker.len_utf8()];
    match marker {
        '"' => value.replace("\\\"", "\"").replace("\\\\", "\\"),
        '\'' => value.replace("\\'", "'").replace("\\\\", "\\"),
        '`' => value.to_owned(),
        _ => unreachable!("How did you even get there"),
    }
}

fn get_string<'a>(name: &str, value: &'a tera::Value) -> Option<&'a str> {
    value.get(name).and_then(|v| v.as_str())
}

fn join<P: AsRef<Path>>(path: PathBuf, file_name: P) -> Option<PathBuf> {
    path.parent().map(|p| p.join(file_name))
}

fn read_front_matter_from_file(path: &Path) -> Option<FrontMatter> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| extract_yaml(&s).ok())
        .and_then(|s| serde_saphyr::from_str::<FrontMatter>(&s).ok())
}

fn extract_yaml(markdown: &str) -> Result<String, Box<dyn std::error::Error>> {
    let mut front_matter = String::default();
    let mut sentinel = false;
    let lines = markdown.lines();

    for line in lines {
        if line.trim() == "---" {
            if sentinel {
                break;
            }

            sentinel = true;
            continue;
        }

        if sentinel {
            front_matter.push_str(line);
            front_matter.push('\n');
        }
    }

    Ok(front_matter)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcode_arguments_keep_literal_types_and_array_order() {
        let uri = ModuleSpecifier::parse("file:///article.md").unwrap();
        let shortcodes = parse(
            &uri,
            r#"{{< figure src="image.png" sizes=[2, 1.5, true, "wide"] >}}"#,
        )
        .unwrap();
        assert_eq!(
            shortcodes[0].args["sizes"],
            serde_json::json!([2, 1.5, true, "wide"])
        );
    }
}
