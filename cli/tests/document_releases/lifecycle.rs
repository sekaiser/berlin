use super::*;

fn state(root: &Path, args: &[&str]) -> Value {
    let mut command = vec!["state"];
    command.extend(args);
    serde_json::from_str(&success(run(root, &command))).unwrap()
}

#[test]
fn release_attempts_link_captured_inputs_to_sealed_bytes_without_installing_preview_output() {
    let root = fixture();
    state(root.path(), &["migrate"]);
    fs::create_dir(root.path().join("_site")).unwrap();
    fs::write(root.path().join("_site/keep.txt"), "preview remains intact").unwrap();
    let source = fs::read(root.path().join("content/note.md")).unwrap();
    let first = release(root.path());
    assert_eq!(release(root.path()), first);
    let attempt = state(root.path(), &["release-attempt", "1"]);
    let receipt = &attempt["attempt"]["receipt"];
    assert_eq!(attempt["attempt"]["release"], first);
    assert_eq!(attempt["attempt"]["phase"], "sealing");
    assert_eq!(receipt["status"], "succeeded");
    assert_eq!(receipt["stage"], "execution");
    let inputs = receipt["inputs"].as_array().unwrap();
    assert_eq!(
        inputs
            .iter()
            .find(|i| i["path"] == "content/note.md")
            .unwrap()["sha256"],
        digest(&source)
    );
    assert!(!receipt["catalogs"].as_array().unwrap().is_empty());
    let sealed = manifest(root.path(), &first);
    let expected=sealed["files"].as_array().unwrap().iter().map(|f|serde_json::json!({
        "path":format!(".berlin/releases/{first}/site/{}",f["path"].as_str().unwrap()),"sha256":f["sha256"]
    })).collect::<Vec<_>>();
    assert_eq!(receipt["outputs"], serde_json::json!(expected));
    assert_eq!(
        fs::read_to_string(root.path().join("_site/keep.txt")).unwrap(),
        "preview remains intact"
    );
    assert_eq!(fs::read_dir(root.path().join("_site")).unwrap().count(), 1);
    note(root.path(), "note", "Note", "", "Edited after release.");
    let second = release(root.path());
    assert_ne!(first, second);
    assert_eq!(state(root.path(), &["release-attempt", "1"]), attempt);
    let list = state(
        root.path(),
        &["release-attempts", "--pipeline", "site", "--limit", "1"],
    );
    assert_eq!(list["total"], 3);
    assert_eq!(list["attempts"].as_array().unwrap().len(), 1);
    assert_eq!(
        state(root.path(), &["release-attempts", "--pipeline", "other"])["total"],
        0
    );
    let inspected = state(root.path(), &["document", "note"]);
    let first_observation = inspected["observations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["release"] == first)
        .unwrap();
    assert_eq!(
        first_observation["build_lineage"]["status"],
        "captured_build"
    );
    assert_eq!(first_observation["build_lineage"]["total"], 2);
    assert_eq!(state(root.path(), &["status"])["counts"]["build_runs"], 0);
    assert!(!root.path().join(".berlin/receipts").exists());
    fs::remove_dir_all(root.path().join(".berlin/releases")).unwrap();
    assert_eq!(state(root.path(), &["release-attempt", "1"]), attempt);
    let backup = root.path().join("attempts.sqlite");
    state(root.path(), &["backup", backup.to_str().unwrap()]);
    let restored = tempfile::tempdir().unwrap();
    state(restored.path(), &["restore", backup.to_str().unwrap()]);
    assert_eq!(state(restored.path(), &["release-attempt", "1"]), attempt);
    assert_eq!(state(restored.path(), &["document", "note"]), inspected);
}

#[test]
fn release_failures_record_the_phase_and_never_claim_installed_outputs() {
    for (pipeline, phase) in [
        ("invalid configuration".to_owned(), "setup"),
        (
            PIPELINE.replace(
                "fn edit(document) { document }",
                "fn edit(document) { throw \"synthetic execution refusal\"; }",
            ),
            "execution",
        ),
        (
            PIPELINE.replace(".deploy_to(github_pages(\"owner/site\"))", ""),
            "sealing",
        ),
    ] {
        let root = fixture();
        state(root.path(), &["migrate"]);
        fs::write(root.path().join("berlin.pipeline.rhai"), pipeline).unwrap();
        assert!(!run(root.path(), &["release"]).status.success());
        let attempt = state(root.path(), &["release-attempt", "1"]);
        assert_eq!(attempt["attempt"]["phase"], phase);
        assert_eq!(attempt["attempt"]["receipt"]["status"], "failed");
        assert_eq!(
            attempt["attempt"]["receipt"]["outputs"],
            serde_json::json!([])
        );
        assert!(attempt["attempt"]["release"].is_null());
        assert!(attempt["attempt"]["receipt"]["error"].is_string());
        assert!(!root.path().join("_site").exists());
    }
}

#[test]
fn release_attempt_recording_failure_does_not_turn_a_sealed_release_into_a_failed_build() {
    let root = fixture();
    state(root.path(), &["migrate"]);
    let db = rusqlite::Connection::open(root.path().join(".berlin/state.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER refuse_attempt BEFORE INSERT ON release_attempts BEGIN SELECT RAISE(ABORT,'synthetic attempt refusal'); END;").unwrap();
    let result = run(root.path(), &["release"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("synthetic attempt refusal"));
    let first = String::from_utf8(result.stdout).unwrap().trim().to_owned();
    assert_eq!(
        state(root.path(), &["status"])["counts"]["sealed_releases"],
        1
    );
    assert_eq!(state(root.path(), &["release-attempts"])["total"], 0);
    state(root.path(), &["index-releases"]);
    assert_eq!(state(root.path(), &["release-attempts"])["total"], 0);
    db.execute_batch("DROP TRIGGER refuse_attempt").unwrap();
    assert_eq!(release(root.path()), first);
    assert_eq!(state(root.path(), &["release-attempts"])["total"], 1);
    db.execute("UPDATE release_attempts SET pipeline='forged'", [])
        .unwrap();
    assert!(
        !run(root.path(), &["state", "release-attempt", "1"])
            .status
            .success()
    );
    assert!(!run(root.path(), &["state", "status"]).status.success());
}

#[test]
fn metrics_queries_are_offline_read_only_and_do_not_manufacture_engagement_data() {
    let root = fixture();
    state(root.path(), &["migrate"]);
    let before = state(root.path(), &["status"]);
    let empty = state(root.path(), &["metrics", "--document", "note"]);
    assert_eq!(empty["total"], 0);
    assert_eq!(empty["observations"], serde_json::json!([]));
    assert_eq!(empty["collectors_enabled"], false);
    assert_eq!(empty["remote_verified"], false);
    assert_eq!(
        state(root.path(), &["metric-definitions"])["definitions"],
        serde_json::json!([])
    );
    fs::write(
        root.path().join("berlin.pipeline.rhai"),
        "invalid configuration",
    )
    .unwrap();
    assert_eq!(
        state(root.path(), &["metrics", "--document", "note"]),
        empty
    );
    assert_eq!(state(root.path(), &["status"]), before);
}

#[test]
fn indexes_existing_and_new_releases_without_changing_bundles_or_fabricating_publications() {
    let root = fixture();
    let first = release(root.path());
    let before = fs::read(
        root.path()
            .join(".berlin/releases")
            .join(&first)
            .join("manifest.json"),
    )
    .unwrap();
    let publications = root.path().join(".berlin/publications");
    fs::create_dir(&publications).unwrap();
    fs::write(
        publications.join(format!("{first}.json")),
        serde_json::to_vec(&serde_json::json!({
            "schema_version":1,"release":first,"commit":{"sha":"a".repeat(40),"parent":null},
            "status":"uploaded","updated_at_unix_seconds":1,"live_observed_at_unix_seconds":null
        }))
        .unwrap(),
    )
    .unwrap();
    state(root.path(), &["migrate"]);
    assert_eq!(
        state(root.path(), &["status"])["counts"]["sealed_releases"],
        1
    );
    assert_eq!(release(root.path()), first);
    assert_eq!(
        fs::read(
            root.path()
                .join(".berlin/releases")
                .join(&first)
                .join("manifest.json")
        )
        .unwrap(),
        before
    );
    note(root.path(), "note", "Note", "", "Edited prose.");
    let second = release(root.path());
    note(root.path(), "note", "New title", "", "Edited prose.");
    let third = release(root.path());
    assert_ne!(first, second);
    assert_ne!(second, third);
    let list = state(root.path(), &["documents"]);
    assert_eq!(list["documents"][0]["id"], "note");
    assert_eq!(
        list["documents"][0]["titles"],
        serde_json::json!(["New title", "Note"])
    );
    assert_eq!(list["documents"][0]["observed_releases"], 3);
    assert_eq!(list["documents"][0]["content_revisions"], 2);
    assert_eq!(list["documents"][0]["metadata_revisions"], 2);
    let detail = state(root.path(), &["document", "note"]);
    assert_eq!(detail["metrics"]["status"], "no_observations");
    assert_eq!(detail["metrics"]["observation_count"], 0);
    assert!(detail["metrics"]["last_observed_at_unix_seconds"].is_null());
    assert_eq!(detail["remote_verified"], false);
    assert_eq!(detail["bundles_reverified"], false);
    let observations = detail["observations"].as_array().unwrap();
    assert_eq!(observations.len(), 3);
    for observation in observations {
        if observation["release"] == first {
            assert_eq!(observation["website_publication"]["status"], "uploaded");
        } else {
            assert!(observation["website_publication"].is_null());
        }
        assert_eq!(observation["reported_announcements"], serde_json::json!([]));
        assert_eq!(observation["website_url"], "https://example.com/");
    }
    let limited = state(root.path(), &["document", "note", "--limit", "1"]);
    assert_eq!(limited["total"], 3);
    assert_eq!(limited["observations"].as_array().unwrap().len(), 1);
    // Queries need neither pipeline evaluation nor authoring files or bundle bytes.
    fs::write(
        root.path().join("berlin.pipeline.rhai"),
        "invalid configuration",
    )
    .unwrap();
    fs::remove_dir_all(root.path().join(".berlin/releases")).unwrap();
    assert_eq!(state(root.path(), &["document", "note"]), detail);
    assert_eq!(state(root.path(), &["documents"]), list);
    let backup = root.path().join("history.sqlite");
    state(root.path(), &["backup", backup.to_str().unwrap()]);
    let restored = tempfile::tempdir().unwrap();
    state(restored.path(), &["restore", backup.to_str().unwrap()]);
    assert_eq!(state(restored.path(), &["document", "note"]), detail);
}

#[test]
fn indexing_failure_preserves_the_sealed_bundle_and_explicit_indexing_recovers() {
    let root = fixture();
    state(root.path(), &["migrate"]);
    let db = rusqlite::Connection::open(root.path().join(".berlin/state.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER refuse_release BEFORE INSERT ON sealed_releases BEGIN SELECT RAISE(ABORT,'test refusal'); END;").unwrap();
    let result = run(root.path(), &["release"]);
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("bundle is sealed but could not be indexed")
    );
    assert_eq!(
        state(root.path(), &["status"])["counts"]["sealed_releases"],
        0
    );
    let releases = fs::read_dir(root.path().join(".berlin/releases"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    assert_eq!(releases.len(), 1);
    let original = fs::read(releases[0].join("manifest.json")).unwrap();
    db.execute_batch("DROP TRIGGER refuse_release").unwrap();
    assert_eq!(
        state(root.path(), &["index-releases"])["counts"]["sealed_releases"],
        1
    );
    assert_eq!(
        state(root.path(), &["index-releases"])["counts"]["sealed_releases"],
        1
    );
    assert_eq!(
        fs::read(releases[0].join("manifest.json")).unwrap(),
        original
    );
    // A forged projection cannot silently change what document history reports.
    db.execute("UPDATE release_documents SET title='forged'", [])
        .unwrap();
    assert!(
        !run(root.path(), &["state", "document", "note"])
            .status
            .success()
    );
    assert!(!run(root.path(), &["state", "status"]).status.success());
}

#[test]
fn imported_bytes_have_no_invented_document_inventory_and_bad_bundles_prevent_partial_indexing() {
    let root = fixture();
    success(run(root.path(), &["build"]));
    let imported = success(run(root.path(), &["release", "--from-directory", "_site"]))
        .trim()
        .to_owned();
    state(root.path(), &["migrate"]);
    assert!(manifest(root.path(), &imported).get("documents").is_none());
    assert_eq!(
        state(root.path(), &["documents"])["documents"],
        serde_json::json!([])
    );
    let first = release(root.path());
    let old = state(root.path(), &["status"]);
    let bad = root
        .path()
        .join(".berlin/releases")
        .join(&first)
        .join("site/index.html");
    fs::write(&bad, "changed after sealing").unwrap();
    assert!(
        !run(root.path(), &["state", "index-releases"])
            .status
            .success()
    );
    assert_eq!(state(root.path(), &["status"]), old);
}

#[cfg(unix)]
#[test]
fn refresh_observes_the_exact_published_commit_using_read_only_adapter_commands() {
    use std::os::unix::fs::PermissionsExt;

    let root = fixture();
    let root = root.path();
    let id = release(root);
    let commit = "120ab".repeat(8);
    let records = root.join(".berlin/publications");
    fs::create_dir(&records).unwrap();
    fs::write(
        records.join(format!("{id}.json")),
        serde_json::to_vec(&serde_json::json!({
            "schema_version": 1,
            "release": id,
            "commit": { "sha": commit, "parent": null },
            "status": "uploaded",
            "updated_at_unix_seconds": 1,
            "live_observed_at_unix_seconds": null
        }))
        .unwrap(),
    )
    .unwrap();
    let bin = root.join("no-external-tools");
    fs::create_dir(&bin).unwrap();
    let install = |tool, script| {
        let path = bin.join(tool);
        fs::write(&path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    };
    install(
        "git",
        format!(
            r#"#!/bin/sh
case "$*" in
  *' ls-remote --refs https://github.com/owner/site.git refs/heads/gh-pages') printf '{commit}\trefs/heads/gh-pages\n' ;;
  *) exit 1 ;;
esac
"#
        ),
    );
    install(
        "gh",
        format!(
            r#"#!/bin/sh
[ "$1" = api ] && [ "$5" = GET ] || exit 1
for resource; do :; done
case "$resource" in
  repos/owner/site) printf '%s' '{{"default_branch":"main"}}' ;;
  repos/owner/site/pages) printf '%s' '{{"source":{{"branch":"gh-pages","path":"/"}},"html_url":"https://example.com","build_type":"legacy"}}' ;;
  repos/owner/site/pages/builds/latest) printf '%s' '{{"status":"built","commit":"{commit}"}}' ;;
  *) exit 1 ;;
esac
"#
        ),
    );
    let observed: Value =
        serde_json::from_str(&success(run(root, &["publication", &id, "--refresh"]))).unwrap();
    assert_eq!(observed["status"], "live");
    assert_eq!(observed["commit"]["sha"], commit);
    assert!(observed["live_observed_at_unix_seconds"].as_u64().unwrap() > 0);
}
