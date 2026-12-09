use berlin_document::{Block, CodeBlock, CodeReferences, Inline};
use berlin_document_linkedin::fragment::{Context, write_blocks};

#[test]
fn portable_text_keeps_literal_characters_and_exact_code_whitespace() {
    let code = "  let x = 1;\n\tprintln!(\"<>&\");\n\n";
    let blocks = vec![
        Block::Paragraph {
            content: vec![Inline::Text {
                value: "Literal <script> & >".into(),
            }],
        },
        Block::Code(CodeBlock {
            language: Some("rust".into()),
            value: code.into(),
            references: CodeReferences::default(),
            caption: None,
            highlights: vec![],
        }),
    ];
    let mut output = Vec::new();
    write_blocks(&blocks, &Context::default(), &mut output).unwrap();
    assert_eq!(
        String::from_utf8(output).unwrap(),
        format!("Literal <script> & >\n\n{code}")
    );
    assert!(
        write_blocks(
            &[Block::Html {
                value: "<b>opaque</b>".into()
            }],
            &Context::default(),
            &mut Vec::new()
        )
        .is_err()
    );
}

#[test]
fn portable_bibliography_keeps_prose_and_rejects_properties_or_empty_entries() {
    use berlin_document::{ComponentId, PropertyValue};
    use std::collections::BTreeMap;
    let entry = |properties, blocks| Block::Component {
        id: ComponentId("ref-example".into()),
        name: "bibliography-entry".into(),
        properties,
        blocks,
    };
    let prose = vec![Block::Paragraph {
        content: vec![Inline::Text {
            value: "[1] Example <source> & author.".into(),
        }],
    }];
    let mut output = Vec::new();
    write_blocks(
        &[entry(BTreeMap::new(), prose.clone())],
        &Context::default(),
        &mut output,
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(output).unwrap(),
        "[1] Example <source> & author."
    );
    for invalid in [
        entry(BTreeMap::new(), vec![]),
        entry(
            BTreeMap::from([("unsafe".into(), PropertyValue::Text("ignored?".into()))]),
            prose,
        ),
    ] {
        assert!(write_blocks(&[invalid], &Context::default(), &mut Vec::new()).is_err());
    }
}

#[test]
fn nested_fragments_keep_markers_line_boundaries_and_resolved_links() {
    use berlin_document::{
        ComponentId, ContentId, DocumentLink, Figure, List, ListItem, PropertyValue, Table,
        TableAlignment, TableRow,
    };
    use std::collections::{BTreeMap, HashMap};

    let text = |value: &str| Inline::Text {
        value: value.into(),
    };
    let blocks = [
        Block::Component {
            id: ComponentId("note".into()),
            name: "berlin.callout@1".into(),
            properties: BTreeMap::from([
                ("kind".into(), PropertyValue::Text("note".into())),
                ("title".into(), PropertyValue::Text("Read next".into())),
            ]),
            blocks: vec![Block::List(List {
                ordered: true,
                start: Some(3),
                tight: true,
                items: vec![
                    ListItem {
                        checked: Some(false),
                        blocks: vec![Block::Paragraph {
                            content: vec![Inline::DocumentLink(DocumentLink {
                                target: ContentId("reference".into()),
                                fragment: Some("example".into()),
                                anchor: ComponentId("here".into()),
                                title: None,
                                content: vec![text("Reference")],
                            })],
                        }],
                    },
                    ListItem {
                        checked: None,
                        blocks: vec![],
                    },
                ],
            })],
        },
        Block::Figure(Figure {
            source: "/figure.svg".into(),
            caption: Some("Figure".into()),
            alt: None,
        }),
        Block::Table(Table {
            alignments: vec![TableAlignment::None; 2],
            rows: vec![
                TableRow {
                    header: true,
                    cells: vec![vec![text("a")], vec![text("b")]],
                },
                TableRow {
                    header: false,
                    cells: vec![vec![text("c")], vec![text("d")]],
                },
            ],
        }),
    ];
    let context = Context {
        destinations: HashMap::from([(
            "/figure.svg".into(),
            "https://example.invalid/figure.svg".into(),
        )]),
        document_urls: HashMap::from([(
            "reference".into(),
            "https://example.invalid/reference".into(),
        )]),
    };
    let mut output = Vec::new();
    write_blocks(&blocks, &context, &mut output).unwrap();
    assert_eq!(
        String::from_utf8(output).unwrap(),
        "[note] Read next\n3. [ ] Reference (https://example.invalid/reference#example)\n4. \n\nFigure\nhttps://example.invalid/figure.svg\n\na | b\nc | d",
    );
}

#[test]
fn portable_fragments_keep_mathematics_and_reject_inline_html() {
    let blocks = [
        Block::Paragraph {
            content: vec![
                Inline::Math { tex: "ax+b".into() },
                Inline::LineBreak,
                Inline::FootnoteReference {
                    name: "method".into(),
                },
            ],
        },
        Block::ThematicBreak,
        Block::Math {
            tex: "ax+b=0".into(),
        },
        Block::Equation(berlin_document::Equation {
            id: berlin_document::ComponentId("root".into()),
            number: "3".into(),
            tex: "x=-b/a".into(),
        }),
    ];
    let context = Context::default();
    let mut output = Vec::new();
    write_blocks(&blocks, &context, &mut output).unwrap();
    assert_eq!(
        String::from_utf8(output).unwrap(),
        "\\(ax+b\\)\n[method]\n\n---\n\n\\[ax+b=0\\]\n\n\\[x=-b/a\\] (3)"
    );
    let raw = Block::Paragraph {
        content: vec![Inline::Html {
            value: "<u>HTML</u>".into(),
        }],
    };
    let error = write_blocks(&[raw], &context, &mut Vec::new()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("raw inline HTML is not portable text")
    );
}
