use std::{fs, path::Path, process::Command};

use serde_json::Value;

const SOURCE: &[u8] = include_bytes!("../../support/fixtures/publishing/data/article.org");
const PIPELINE: &str = r#"
pipeline org {
    output export_org(load_org("data/*.org"), "ox-hugo", ".berlin/generated/org", "notes");
}
"#;

#[test]
#[ignore = "requires Emacs with ox-hugo from Berlin’s Nix quality shell"]
fn org_export_binds_source_bytes_and_records_project_adapter_inputs() {
    for local_exporter in [false, true] {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        prepare_sources(root);
        if local_exporter {
            install_local_exporter(root);
        }
        let output = Command::new(env!("CARGO_BIN_EXE_bln"))
            .current_dir(root)
            .env("BERLIN_DIR", root)
            .env_remove("BERLIN_EMACS")
            .args(["build", "--pipeline", "org"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "Org fixture failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let relative = ".berlin/generated/org/content/notes/article.md";
        let markdown = fs::read(root.join(relative)).unwrap();
        assert!(
            String::from_utf8_lossy(&markdown).contains("Berlin publishes structured content.")
        );
        assert_snapshot_binding(root, &markdown);
        assert_adapter_receipt(root, local_exporter);
    }
}

fn prepare_sources(root: &Path) {
    fs::create_dir(root.join("data")).unwrap();
    fs::write(root.join("berlin.pipeline.rhai"), PIPELINE).unwrap();
    for (name, bytes) in [
        ("article.org", SOURCE),
        (
            "diagram.svg",
            include_bytes!("../../support/fixtures/publishing/data/diagram.svg").as_slice(),
        ),
        (
            "example.csv",
            include_bytes!("../../support/fixtures/publishing/data/example.csv").as_slice(),
        ),
    ] {
        fs::write(root.join("data").join(name), bytes).unwrap();
    }
}

fn install_local_exporter(root: &Path) {
    let directory = root.join("support/ox-hugo");
    fs::create_dir_all(&directory).unwrap();
    for (name, bytes) in [
        ("export.el", include_str!("../../support/ox-hugo/export.el")),
        (
            "references.el",
            include_str!("../../support/ox-hugo/references.el"),
        ),
        (
            "code-results.el",
            include_str!("../../support/ox-hugo/code-results.el"),
        ),
    ] {
        fs::write(directory.join(name), bytes).unwrap();
    }
}

fn assert_snapshot_binding(root: &Path, markdown: &[u8]) {
    let index = fs::read_dir(root.join(".berlin/org-origins")).unwrap();
    let sidecar = index
        .map(|entry| read_json(&entry.unwrap().path()))
        .find(|entry| entry["document"] == "example-article")
        .expect("Org origin stores the authored identity");
    assert_eq!(sidecar["source"], "data/article.org");
    assert_eq!(
        sidecar["source_hash"],
        berlin_publication::input_digest(SOURCE)
    );
    assert_eq!(
        sidecar["markdown_hash"],
        berlin_publication::input_digest(markdown)
    );
}

fn assert_adapter_receipt(root: &Path, expected: bool) {
    let receipt = read_json(&root.join(".berlin/receipts/org.json"));
    let inputs = receipt["inputs"].as_array().unwrap();
    let override_sources = inputs.iter().filter(|input| {
        input["path"]
            .as_str()
            .is_some_and(|path| path.starts_with("support/ox-hugo/"))
    });
    let count = override_sources.count();
    assert_eq!(count, if expected { 3 } else { 0 });
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
