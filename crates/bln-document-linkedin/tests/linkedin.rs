use berlin_document::ComponentId;
use berlin_document::ContentId;
use berlin_document::DocumentKind;
use berlin_document::Metadata;
use berlin_document::Provenance;
use berlin_document::SourceFormat;

use berlin_content::DocumentCollection;
use berlin_document::{Block, Document, Inline, List, ListItem};
use berlin_document_linkedin::{LINKEDIN_POST_CHARACTER_LIMIT, LinkedInDraftDiagnostic, Renderer};

#[test]
fn math_remains_explicit_tex_in_text_only_drafts() {
    let mut document = document("math", false);
    document.blocks = vec![
        Block::Paragraph {
            content: vec![Inline::Math { tex: "x_i".into() }],
        },
        Block::Math {
            tex: r"\frac{1}{2}".into(),
        },
    ];
    let draft = Renderer::default().render(&document);
    assert!(draft.text.contains(r"\(x_i\)"));
    assert!(draft.text.contains("\\[\n\\frac{1}{2}\n\\]"));
}

#[test]
fn numbered_equations_and_reference_labels_survive_text_projection() {
    let mut document = document("equations", false);
    document.blocks = vec![
        Block::Equation(berlin_document::Equation {
            id: ComponentId("eq:work".into()),
            number: "2.1".into(),
            tex: "W=kc".into(),
        }),
        Block::Paragraph {
            content: vec![Inline::CrossReference {
                target: ComponentId("eq:work".into()),
                content: vec![Inline::Text {
                    value: "Equation (2.1)".into(),
                }],
            }],
        },
    ];
    document.validate().unwrap();
    let draft = Renderer::default().render(&document);
    assert!(draft.text.contains("\\[\nW=kc\n\\] (2.1)"));
    assert!(draft.text.contains("Equation (2.1)"));
    assert!(!draft.text.contains("#eq:work"));
}

fn document(id: &str, draft: bool) -> Document {
    Document {
        id: ContentId(id.into()),
        kind: DocumentKind::Article,
        metadata: Metadata {
            title: Some("A semantic article".into()),
            draft,
            ..Metadata::default()
        },
        blocks: vec![
            Block::Section {
                id: ComponentId("opening".into()),
                level: 2,
                role: Some("lead".into()),
                title: vec![Inline::Text {
                    value: "Why this matters".into(),
                }],
                blocks: vec![Block::Paragraph {
                    content: vec![
                        Inline::Text {
                            value: "Read ".into(),
                        },
                        Inline::Link {
                            destination: "https://example.com".into(),
                            title: None,
                            content: vec![Inline::Strong {
                                content: vec![Inline::Text {
                                    value: "the source".into(),
                                }],
                            }],
                        },
                    ],
                }],
            },
            Block::List(List {
                ordered: false,
                start: None,
                tight: true,
                items: vec![ListItem {
                    checked: Some(true),
                    blocks: vec![Block::Paragraph {
                        content: vec![Inline::Text {
                            value: "Ship a draft".into(),
                        }],
                    }],
                }],
            }),
        ],
        relations: Vec::new(),
        provenance: Provenance {
            source: format!("file:///{id}.md"),
            source_format: SourceFormat::Markdown,
            source_hash: "0".repeat(64),
        },
    }
}

#[test]
fn projects_semantics_to_reviewable_linkedin_text() {
    let draft = Renderer::default().render(&document("article", false));

    assert_eq!(draft.source.0.0, "article");
    assert_eq!(draft.artifact_name, "article");
    assert_eq!(
        draft.text,
        "A semantic article\n\nWhy this matters\n\nRead the source (https://example.com)\n\n• \
         [x] Ship a draft"
    );
    assert_eq!(draft.character_count, draft.text.chars().count());
    assert!(draft.diagnostics.is_empty());
}

#[test]
fn legacy_draft_keeps_listing_captions_and_flattens_html() {
    let mut document = document("listing", false);
    document.metadata.title = None;
    document.blocks = vec![
        Block::Code(berlin_document::CodeBlock {
            language: None,
            value: "let x = 1;\n".into(),
            references: Default::default(),
            caption: Some(vec![Inline::Text {
                value: "Example".into(),
            }]),
            highlights: vec![],
        }),
        Block::Html {
            value: "<b>Text</b> &amp; tags".into(),
        },
    ];
    let draft = Renderer::default().render(&document);
    assert_eq!(draft.text, "Example\n\n    let x = 1;\n\nText &amp; tags");
}

#[test]
fn legacy_draft_preserves_note_boundaries_and_flattens_layout() {
    let mut document = document("notes", false);
    document.metadata.title = None;
    let text = |value: &str| Inline::Text {
        value: value.into(),
    };
    let paragraph = |value: &str| Block::Paragraph {
        content: vec![text(value)],
    };
    document.blocks = vec![
        Block::BlockQuote {
            blocks: vec![paragraph("Source statement")],
        },
        Block::Component {
            id: ComponentId("context".into()),
            name: "aside".into(),
            properties: Default::default(),
            blocks: vec![Block::Paragraph {
                content: vec![
                    text("Use"),
                    Inline::SoftBreak,
                    Inline::Code {
                        value: "count".into(),
                    },
                    Inline::LineBreak,
                    Inline::Html {
                        value: "<b>Note</b>".into(),
                    },
                    Inline::FootnoteReference {
                        name: "method".into(),
                    },
                ],
            }],
        },
        Block::FootnoteDefinition {
            name: "method".into(),
            blocks: vec![paragraph("Sample only")],
        },
        Block::ThematicBreak,
    ];
    let draft = Renderer::default().render(&document);
    assert_eq!(
        draft.text,
        "> Source statement\n\nUse count\nNote[method]\n\n[method] Sample only\n\n—"
    );
}

#[test]
fn collection_projection_excludes_unpublished_drafts() {
    let documents =
        DocumentCollection::new(vec![document("public", false), document("draft", true)]);

    let drafts = Renderer::default().render_collection(&documents);

    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts.as_slice()[0].source.0.0, "public");
}

#[test]
fn reports_content_that_cannot_be_published_as_a_feed_post() {
    let mut document = document("too-long", false);
    document.blocks = vec![Block::Paragraph {
        content: vec![Inline::Text {
            value: "x".repeat(LINKEDIN_POST_CHARACTER_LIMIT + 1),
        }],
    }];
    document.metadata.title = None;

    let draft = Renderer::default().render(&document);

    assert_eq!(
        draft.diagnostics,
        [LinkedInDraftDiagnostic::CharacterLimitExceeded {
            limit: LINKEDIN_POST_CHARACTER_LIMIT,
            actual: LINKEDIN_POST_CHARACTER_LIMIT + 1,
        }]
    );
}

#[test]
fn derives_portable_artifact_names_from_source_provenance() {
    let renderer = Renderer::default();
    let artifact_name = |source: &str| {
        let mut document = document("article", false);
        document.provenance.source = source.into();
        renderer.render(&document).artifact_name
    };
    assert_eq!(
        artifact_name("file:///Users/person/site/content/notes/my-post.md"),
        "my-post"
    );
    assert_eq!(
        artifact_name("https://example.com/a%20post.md?v=1"),
        "a-20post"
    );
    assert_eq!(artifact_name("file:///"), "document");
}

#[test]
fn announcement_projection_needs_no_fabricated_document_or_summary() {
    use berlin_document_linkedin::{Announcement, AnnouncementKind};
    let source = berlin_content::DocumentRef(ContentId("stable-id".into()));
    let url = "https://example.com/notebook/notes/json.html"
        .parse()
        .unwrap();
    for (kind, prefix) in [
        (AnnouncementKind::New, "New"),
        (AnnouncementKind::Updated, "Updated"),
    ] {
        let draft = Renderer::default().render_announcement(&Announcement {
            source: &source,
            title: "Processing\nJSON\twith Rust",
            url: &url,
            kind,
        });
        assert_eq!(draft.source, source);
        assert_eq!(draft.artifact_name, "json");
        assert_eq!(
            draft.text,
            format!("{prefix}: Processing JSON with Rust\n\n{url}")
        );
        assert_eq!(draft.character_count, draft.text.chars().count());
        assert!(draft.diagnostics.is_empty());
    }
}

#[test]
fn announcements_retain_over_limit_text_for_review_and_count_unicode_characters() {
    use berlin_document_linkedin::{Announcement, AnnouncementKind};
    let source = berlin_content::DocumentRef(ContentId("note".into()));
    let url = "https://example.com/notes/note.html".parse().unwrap();
    let title = "日".repeat(LINKEDIN_POST_CHARACTER_LIMIT);
    let draft = Renderer::default().render_announcement(&Announcement {
        source: &source,
        title: &title,
        url: &url,
        kind: AnnouncementKind::New,
    });
    assert!(draft.text.contains(&title));
    assert!(draft.character_count < draft.text.len());
    assert_eq!(
        draft.diagnostics,
        [LinkedInDraftDiagnostic::CharacterLimitExceeded {
            limit: LINKEDIN_POST_CHARACTER_LIMIT,
            actual: draft.character_count,
        }]
    );
}

#[test]
fn source_citations_project_labels_without_internal_targets() {
    let mut note = document("citations", false);
    note.blocks = vec![Block::Paragraph {
        content: vec![Inline::Git(Box::new(berlin_document::GitReference {
            target: "tools@revision:src/lib.rs#L1".into(),
            embed: false,
            source_line: 1,
            content: vec![Inline::Text {
                value: "Source lines".into(),
            }],
            title: None,
            resolved: None,
        }))],
    }];
    let draft = Renderer::default().render(&note);
    assert!(draft.text.contains("Source lines"));
    assert!(!draft.text.contains("tools@"));
    let mut rendered = Vec::new();
    use berlin_document_linkedin::fragment::{Context, write_blocks};
    write_blocks(&note.blocks, &Context::default(), &mut rendered).unwrap();
    assert_eq!(rendered, b"Source lines");
}
