//! Only selected image blobs can become images. Keep them inside an img data
//! URL, never as inline markup or a browsable, active same-origin document.
use base64::{Engine, engine::general_purpose::STANDARD};
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};

use super::*;

pub(super) fn image(file: &File) -> Option<String> {
    let (kind, bytes) = match &file.content {
        Content::Binary(b) if b.starts_with(b"\x89PNG\r\n\x1a\n") => ("png", b.as_slice()),
        Content::Binary(b) if b.starts_with(b"\xff\xd8\xff") => ("jpeg", b.as_slice()),
        Content::Binary(b) if b.starts_with(b"GIF8") => ("gif", b.as_slice()),
        Content::Binary(b) if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") => {
            ("webp", b.as_slice())
        }
        Content::Text(svg) if static_svg(svg) => ("svg+xml", svg.as_bytes()),
        _ => return None,
    };
    Some(format!(
        "data:image/{kind};base64,{}",
        STANDARD.encode(bytes)
    ))
}

// Accept a deliberately small geometry vocabulary. Unsupported graphics remain
// readable as source. Reject active elements, external references and styles.
fn static_svg(svg: &str) -> bool {
    let mut reader = Reader::from_str(svg);
    let mut root = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(node) | Event::Empty(node)) => {
                if !geometry(&node) {
                    return false;
                }
                root |= node.name().as_ref() == b"svg";
            }
            Ok(Event::End(_) | Event::Text(_) | Event::Comment(_) | Event::Decl(_)) => {}
            Ok(Event::Eof) => return root,
            _ => return false,
        }
    }
}

fn geometry(node: &BytesStart<'_>) -> bool {
    let name = std::str::from_utf8(node.name().into_inner()).unwrap_or_default();
    const ELEMENTS: &[&str] = &[
        "svg", "title", "desc", "g", "path", "line", "circle", "ellipse", "rect", "polyline",
        "polygon",
    ];
    ELEMENTS.contains(&name)
        && node.attributes().all(|item| {
            item.is_ok_and(|attr| {
                let key = std::str::from_utf8(attr.key.into_inner()).unwrap_or_default();
                let value = std::str::from_utf8(&attr.value).unwrap_or_default();
                attribute(key, value)
            })
        })
}

fn attribute(key: &str, value: &str) -> bool {
    const ATTRIBUTES: &[&str] = &[
        "id",
        "viewBox",
        "width",
        "height",
        "role",
        "aria-labelledby",
        "stroke-width",
        "stroke-linecap",
        "stroke-linejoin",
        "transform",
        "points",
        "d",
        "x",
        "y",
        "cx",
        "cy",
        "rx",
        "ry",
        "r",
        "x1",
        "x2",
        "y1",
        "y2",
        "opacity",
        "fill-rule",
    ];
    match key {
        "xmlns" => value == "http://www.w3.org/2000/svg",
        "fill" | "stroke" => {
            value == "none"
                || value
                    .strip_prefix('#')
                    .is_some_and(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
        }
        _ => ATTRIBUTES.contains(&key),
    }
}
