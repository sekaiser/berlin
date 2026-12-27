use berlin_document::{Block, ComponentId, GitDestination, Inline};
use berlin_document_html::{FragmentContext, Renderer};
use markdown::{Parser, Source};

#[test]
fn references_use_destination_mount_and_occurrence_namespace() {
    let source = Source::in_memory("[Source **lines**](git:tools@commit:path#L2-L4)");
    let mut document = Parser::new().parse(&source).unwrap();
    let renderer = Renderer::default().with_git_mount("https://example.test/berlin/");
    let plain = renderer.render(&document).unwrap();
    assert!(plain.as_str().contains("Source <strong>lines</strong>"));
    assert!(!plain.as_str().contains("git:"));
    let Block::Paragraph { content } = &mut document.blocks[0] else {
        panic!()
    };
    let Inline::Git(link) = &mut content[0] else {
        panic!()
    };
    link.resolved = Some(GitDestination {
        anchor: ComponentId("bln-git-1".into()),
        path: "/projects/tools/src/rev/path.html#L2-L4".into(),
    });
    document.validate().unwrap();
    let context = FragmentContext {
        namespace: "first".into(),
        ..FragmentContext::default()
    };
    let html = renderer
        .render_fragment(&document.blocks, &context, None, 1024)
        .unwrap();
    assert!(html.as_str().contains("id=\"first--bln-git-1\""));
    assert!(
        html.as_str().contains(
            "href=\"https://example.test/berlin/projects/tools/src/rev/path.html#L2-L4\""
        )
    );
    document.blocks.push(document.blocks[0].clone());
    assert!(
        document
            .validate()
            .unwrap_err()
            .to_string()
            .contains("duplicate anchor")
    );
}
