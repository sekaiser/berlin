//! Resolve citations in eligible semantic documents before catalog indexing.
//! This boundary has no Git handle. Authors can only cite captured objects.

use std::{collections::BTreeMap, sync::Arc};

use berlin_content::DocumentCollection;
use berlin_document::{
    Block, CodeBlock, CodeReferences, ComponentId, GitDestination, GitReference, Inline, plain_text,
};
use berlin_git::{Content, File, Snapshot};

use crate::git::{Citation, file_route};
use crate::{Code, Diagnostic, PublicationLimits, Result, Stage};

type Sources = BTreeMap<String, Arc<Snapshot>>;

pub(crate) fn resolve(
    batches: &mut [Arc<DocumentCollection>],
    repositories: &Sources,
    limits: &PublicationLimits,
) -> Result<Vec<Citation>> {
    let mut resolver = Resolver {
        repositories,
        citations: Vec::new(),
        scanned: 0,
        limits,
        evidence_bytes: 0,
    };
    for batch in batches {
        if !batch.non_drafts().any(|doc| contains_git(&doc.blocks)) {
            continue;
        }
        let mut documents = Arc::unwrap_or_clone(std::mem::take(batch)).into_vec();
        for document in documents.iter_mut().filter(|doc| !doc.metadata.draft) {
            let start = resolver.citations.len();
            resolver.blocks(&mut document.blocks, &document.id.0, start)?;
        }
        *batch = Arc::new(documents.into());
    }
    Ok(resolver.citations)
}

// Most batches can share their original allocation even in a mixed catalog.
fn contains_git(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| {
        block.inline_passages().any(git_inlines) || block.child_blocks().any(contains_git)
    })
}

fn git_inlines(items: &[Inline]) -> bool {
    items.iter().any(|item| match item {
        Inline::Git(_) => true,
        Inline::Image { description, .. } => git_inlines(description),
        _ => item.child_inlines().is_some_and(git_inlines),
    })
}

struct Resolver<'a> {
    repositories: &'a Sources,
    citations: Vec<Citation>,
    scanned: usize,
    limits: &'a PublicationLimits,
    evidence_bytes: usize,
}

impl Resolver<'_> {
    fn blocks(&mut self, blocks: &mut [Block], document: &str, start: usize) -> Result<()> {
        for block in blocks {
            if let Some(link) = standalone_embed(block) {
                let listing = self.resolve_link(link, document, start, true)?;
                *block = Block::Code(listing.expect("standalone embed yields a listing"));
                continue;
            }
            for passage in block.inline_passages_mut() {
                self.inlines(passage, document, start)?;
            }
            for children in block.child_blocks_mut() {
                self.blocks(children, document, start)?;
            }
        }
        Ok(())
    }

    fn inlines(&mut self, items: &mut [Inline], document: &str, start: usize) -> Result<()> {
        for item in items {
            match item {
                Inline::Git(link) => {
                    self.resolve_link(link, document, start, false)?;
                }
                Inline::Strong { content }
                | Inline::Emphasis { content }
                | Inline::Strikethrough { content } => self.inlines(content, document, start)?,
                Inline::Image { description, .. } if git_inlines(description) => {
                    return Err(
                        invalid("Git citations cannot be placed in image descriptions")
                            .source(document, None),
                    );
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn resolve_link(
        &mut self,
        link: &mut GitReference,
        document: &str,
        start: usize,
        standalone: bool,
    ) -> Result<Option<CodeBlock>> {
        self.bind(link, document, start, standalone)
            .map_err(|error| {
                let line = format!("line {}", link.source_line);
                error
                    .at("catalog", &format!("{document} ({line})"))
                    .source(document, Some(&line))
            })
    }

    // Bound repeated scans and per-mention identity copies before allocating.
    // The catalog additionally measures the final serialized evidence.
    fn charge(&mut self, document: &str, link: &GitReference, text: &str) -> Result<()> {
        self.scanned = self.scanned.saturating_add(text.len());
        self.evidence_bytes = self
            .evidence_bytes
            .saturating_add(document.len())
            .saturating_add(link.target.len());
        if self.scanned > self.limits.fragment_bytes
            || self.evidence_bytes > self.limits.property_bytes
            || self.citations.len() >= self.limits.occurrences
        {
            return Err(Diagnostic::new(
                Code::ResourceLimit,
                Stage::Resolution,
                "Git citation count, evidence or total scanned bytes exceeds publication limits",
            ));
        }
        Ok(())
    }

    fn bind(
        &mut self,
        link: &mut GitReference,
        document: &str,
        start: usize,
        standalone: bool,
    ) -> Result<Option<CodeBlock>> {
        if link.embed && !standalone {
            return Err(invalid("place a git-embed link in a paragraph of its own"));
        }
        if plain_text(&link.content).trim().is_empty() {
            return Err(invalid("supply a descriptive Git citation label"));
        }
        let target = Target::parse(&link.target)?;
        let repo = self
            .repositories
            .get(target.repository)
            .ok_or_else(|| invalid("declare the cited repository as a Git source"))?;
        let file = target.file(repo)?;
        let Content::Text(text) = &file.content else {
            return Err(invalid("Git line references require a published text file"));
        };
        self.charge(document, link, text)?;
        let excerpt = target.select(text)?;
        let anchor = format!("bln-git-{}", self.citations.len() + 1 - start);
        link.resolved = Some(GitDestination {
            anchor: ComponentId(anchor.clone()),
            path: format!(
                "/{}#{}",
                file_route(repo, target.commit, &target.path),
                target.fragment()
            ),
        });
        let listing = link.embed.then(|| target.listing(link, &anchor, excerpt));
        self.citations.push(Citation {
            repository: target.repository.to_owned(),
            commit: target.commit.to_owned(),
            path: target.path,
            blob: file.oid.clone(),
            first: target.first,
            last: target.last,
            document: document.to_owned(),
            anchor,
        });
        Ok(listing)
    }
}

fn standalone_embed(block: &mut Block) -> Option<&mut GitReference> {
    let Block::Paragraph { content } = block else {
        return None;
    };
    match content.as_mut_slice() {
        [Inline::Git(link)] if link.embed => Some(link),
        _ => None,
    }
}

fn invalid(message: &str) -> Diagnostic {
    Diagnostic::new(Code::UnresolvedReference, Stage::Resolution, message)
}

struct Target<'a> {
    repository: &'a str,
    commit: &'a str,
    path: String,
    first: usize,
    last: usize,
}

impl<'a> Target<'a> {
    fn parse(value: &'a str) -> Result<Self> {
        let syntax = || invalid("use git:repository@FULL_COMMIT:path#L1-L5");
        let (repository, rest) = value.split_once('@').ok_or_else(syntax)?;
        let (commit, rest) = rest.split_once(':').ok_or_else(syntax)?;
        if !matches!(commit.len(), 40 | 64) || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid(
                "use the full commit ID, not a branch, tag or abbreviated ID",
            ));
        }
        let (path, range) = rest.split_once('#').ok_or_else(syntax)?;
        let (first, last) = line_range(range)?;
        Ok(Self {
            repository,
            commit,
            path: decode_path(path)?,
            first,
            last,
        })
    }

    fn file<'s>(&self, snapshot: &'s Snapshot) -> Result<&'s File> {
        let file = if snapshot.commit == self.commit {
            snapshot.files.get(&self.path)
        } else {
            snapshot
                .pinned
                .get(&(self.commit.to_owned(), self.path.clone()))
        };
        file.ok_or_else(|| invalid("Git target unavailable in the selected tree or pins. Verify commit, path and publication policy"))
    }

    fn select<'s>(&self, text: &'s str) -> Result<&'s str> {
        let mut lines = text.split_inclusive('\n');
        let mut skip = 0;
        for _ in 1..self.first {
            skip += lines.next().ok_or_else(out_of_range)?.len();
        }
        let mut end = skip;
        for _ in self.first..=self.last {
            end += lines.next().ok_or_else(out_of_range)?.len();
        }
        Ok(&text[skip..end])
    }

    fn fragment(&self) -> String {
        if self.first == self.last {
            format!("L{}", self.first)
        } else {
            format!("L{}-L{}", self.first, self.last)
        }
    }

    fn listing(&self, link: &GitReference, anchor: &str, excerpt: &str) -> CodeBlock {
        let attribution = format!(
            "{}@{}:{}#{}",
            self.repository,
            &self.commit[..12],
            self.path,
            self.fragment()
        );
        CodeBlock {
            language: language(&self.path),
            value: excerpt.into(),
            references: CodeReferences {
                id: Some(format!("{anchor}-source")),
                line_anchor_prefix: Some(format!("{anchor}-line")),
                first_line: self.first,
            },
            caption: Some(vec![
                Inline::Git(Box::new(link.clone())),
                Inline::Text {
                    value: " · ".into(),
                },
                Inline::Code { value: attribution },
            ]),
            highlights: vec![],
        }
    }
}

fn out_of_range() -> Diagnostic {
    invalid("verify the inclusive line range against the cited file revision")
}

fn line_range(range: &str) -> Result<(usize, usize)> {
    let (first, last) = range.split_once('-').unwrap_or((range, range));
    let first = line_number(first)?;
    let last = line_number(last)?;
    if last < first {
        return Err(invalid(
            "Git line range must end at or after its first line",
        ));
    }
    Ok((first, last))
}

fn line_number(value: &str) -> Result<usize> {
    value
        .strip_prefix('L')
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .filter(|n| *n > 0)
        .ok_or_else(|| invalid("use positive one-based line numbers such as #L2 or #L2-L5"))
}

fn decode_path(value: &str) -> Result<String> {
    if value.len() > 4096
        || value.split('%').skip(1).any(|s| {
            !s.as_bytes()
                .get(..2)
                .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit))
        })
    {
        return Err(invalid(
            "use a percent-encoded Git path of at most 4096 bytes",
        ));
    }
    let path = percent_encoding::percent_decode_str(value)
        .decode_utf8()
        .map_err(|_| invalid("expected a UTF-8 Git path"))?;
    if path.split('/').any(|p| matches!(p, "" | "." | "..")) || path.chars().any(char::is_control) {
        return Err(invalid("use the exact repository-relative path"));
    }
    Ok(path.into_owned())
}

fn language(path: &str) -> Option<String> {
    let ext = path.rsplit_once('.')?.1;
    if !(1..=20).contains(&ext.len()) || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    Some(
        match ext {
            "rs" => "rust",
            "py" => "python",
            "js" => "javascript",
            "ts" => "typescript",
            other => other,
        }
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use berlin_document::{ContentId, Document, Metadata, Provenance, SourceFormat};
    use berlin_git::Config;

    const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
    const PAST: &str = "abcdef0123456789abcdef0123456789abcdef01";

    fn file(content: Content) -> File {
        File {
            oid: "c".repeat(40),
            mode: "100644".into(),
            size: 12,
            content,
        }
    }

    fn sources() -> Sources {
        let repo = Snapshot {
            config: Config {
                id: "lib".into(),
                prefix: "projects/lib".into(),
                ..Config::default()
            },
            commit: HEAD.into(),
            tree: "b".repeat(40),
            files: BTreeMap::from([
                ("a.rs".into(), file(Content::Text("one\ntwo\nthree".into()))),
                ("image".into(), file(Content::Binary(vec![0]))),
            ]),
            pinned: BTreeMap::from([(
                (PAST.into(), "old #1.rs".into()),
                file(Content::Text("old\r\nquote\r\n".into())),
            )]),
            history: vec![],
            tags: vec![],
            archive: None,
            truncated: false,
        };
        BTreeMap::from([("lib".into(), Arc::new(repo))])
    }

    fn link(target: &str, embed: bool) -> Inline {
        Inline::Git(Box::new(GitReference {
            target: target.into(),
            embed,
            source_line: 24,
            content: vec![Inline::Text {
                value: "Inspect this range".into(),
            }],
            title: None,
            resolved: None,
        }))
    }

    fn paragraph(item: Inline) -> Block {
        Block::Paragraph {
            content: vec![item],
        }
    }

    fn input(blocks: Vec<Block>) -> Arc<DocumentCollection> {
        Arc::new(
            vec![Document {
                id: ContentId("note".into()),
                kind: Default::default(),
                blocks,
                relations: vec![],
                metadata: Metadata::default(),
                provenance: Provenance {
                    source: "file:///note.md".into(),
                    source_hash: "f".repeat(64),
                    source_format: SourceFormat::Markdown,
                },
            }]
            .into(),
        )
    }

    #[test]
    fn resolve_uses_only_admitted_snapshots_and_unique_passage_anchors() {
        let nested = Inline::Strong {
            content: vec![link(&format!("lib@{HEAD}:a.rs#L1"), false)],
        };
        let quote = paragraph(link(&format!("lib@{PAST}:old%20%231.rs#L2-L2"), true));
        let original = input(vec![
            Block::BlockQuote {
                blocks: vec![paragraph(nested)],
            },
            quote.clone(),
            quote,
        ]);
        let mut batches = [original.clone()];
        let citations = resolve(&mut batches, &sources(), &PublicationLimits::default()).unwrap();
        assert_eq!(citations.len(), 3);
        assert_eq!(citations[1].commit, PAST);
        assert_eq!(citations[1].path, "old #1.rs");
        assert_ne!(citations[1].anchor, citations[2].anchor);
        assert!(matches!(
            original.as_slice()[0].blocks[1],
            Block::Paragraph { .. }
        ));
        let doc = &batches[0].as_slice()[0];
        doc.validate().unwrap();
        let Block::Code(code) = &doc.blocks[1] else {
            panic!()
        };
        assert_eq!(code.language.as_deref(), Some("rust"));
        assert_eq!(code.references.first_line, 2);
        assert_eq!(code.value, "quote\r\n");
        let caption = code.caption.as_ref().unwrap();
        assert!(plain_text(caption).contains(&PAST[..12]));
        let Inline::Git(link) = &caption[0] else {
            panic!()
        };
        let destination = link.resolved.as_ref().unwrap();
        assert_eq!(
            destination.path,
            format!("/projects/lib/src/{PAST}/old_20_231.rs.html#L2")
        );
        assert_eq!(destination.anchor.0, citations[1].anchor);
    }

    #[test]
    fn preserve_exact_bytes_and_numbering_at_both_ends() {
        let target = format!("lib@{HEAD}:a.rs#L2-L3");
        let mut batches = [input(vec![paragraph(link(&target, true))])];
        resolve(&mut batches, &sources(), &PublicationLimits::default()).unwrap();
        let Block::Code(code) = &batches[0].as_slice()[0].blocks[0] else {
            panic!()
        };
        assert_eq!(code.value, "two\nthree");
        assert_eq!(code.references.first_line, 2);
        assert_eq!(Target::parse(&target).unwrap().fragment(), "L2-L3");
    }

    #[test]
    fn invalid_or_out_of_scope_targets_fail_without_disclosing_other_objects() {
        for target in [
            "missing".into(),
            "lib@HEAD:a.rs#L2".into(),
            "lib@0123456:a.rs#L2".into(),
            format!("alt@{HEAD}:a.rs#L2"),
            format!("lib@{HEAD}:absent#L1"),
            format!("lib@{PAST}:a.rs#L1"),
            format!("lib@{HEAD}:image#L1"),
            format!("lib@{HEAD}:a.rs#L1-L4"),
            format!("lib@{HEAD}:a.rs#L99"),
            format!("lib@{HEAD}:a.rs#L0"),
            format!("lib@{HEAD}:a.rs#L2-L1"),
            format!("lib@{HEAD}:a.rs#L3-6"),
            format!("lib@{HEAD}:a.rs#L3-L"),
            format!("lib@{HEAD}:a.rs#L9999999999999999999999"),
            format!("lib@{HEAD}:a.rs"),
            format!("lib@{HEAD}:../a.rs#L1"),
            format!("lib@{HEAD}:%zz#L1"),
            format!("lib@{HEAD}:%FF#L1"),
        ] {
            let mut batches = [input(vec![paragraph(link(&target, false))])];
            let failure =
                resolve(&mut batches, &sources(), &PublicationLimits::default()).unwrap_err();
            assert_eq!(failure.code, Code::UnresolvedReference);
            assert_eq!(failure.source_id.as_deref(), Some("note"));
            assert!(failure.to_string().contains("line 24"));
            assert!(!failure.to_string().contains("old #1"));
        }
    }

    #[test]
    fn skip_drafts_and_non_referencing_batches_without_copying() {
        let mut drafts = input(vec![paragraph(link("not published", true))])
            .as_slice()
            .to_vec();
        drafts[0].metadata.draft = true;
        let draft: Arc<DocumentCollection> = Arc::new(drafts.into());
        let published = input(vec![paragraph(Inline::Code {
            value: "git:literal".into(),
        })]);
        let mut batches = [draft.clone(), published.clone()];
        assert!(
            resolve(&mut batches, &Sources::new(), &PublicationLimits::default())
                .unwrap()
                .is_empty()
        );
        assert!(Arc::ptr_eq(&draft, &batches[0]));
        assert!(Arc::ptr_eq(&published, &batches[1]));
    }

    #[test]
    fn reject_inline_embed_missing_label_and_image_description() {
        let target = format!("lib@{HEAD}:a.rs#L1");
        let Inline::Git(mut empty) = link(&target, false) else {
            panic!()
        };
        empty.content.clear();
        for item in [
            Inline::Git(empty),
            Inline::Image {
                source: "pic.png".into(),
                title: None,
                description: vec![link(&target, false)],
            },
            Inline::Emphasis {
                content: vec![link(&target, true)],
            },
        ] {
            let mut batches = [input(vec![paragraph(item)])];
            assert!(resolve(&mut batches, &sources(), &PublicationLimits::default()).is_err());
        }
    }

    #[test]
    fn budget_is_aggregate_and_inclusive() {
        let target = format!("lib@{HEAD}:a.rs#L1");
        let block = paragraph(link(&target, false));
        let input = input(vec![block.clone(), block]);
        let mut limits = PublicationLimits {
            occurrences: 2,
            fragment_bytes: 26,
            ..PublicationLimits::default()
        };
        assert_eq!(
            resolve(&mut [input.clone()], &sources(), &limits)
                .unwrap()
                .len(),
            2
        );
        limits.occurrences = 1;
        assert_eq!(
            resolve(&mut [input.clone()], &sources(), &limits)
                .unwrap_err()
                .code,
            Code::ResourceLimit
        );
        limits.occurrences = 2;
        limits.fragment_bytes = 25;
        assert_eq!(
            resolve(&mut [input], &sources(), &limits).unwrap_err().code,
            Code::ResourceLimit
        );
    }

    #[test]
    fn language_tokens_are_bounded_and_do_not_contain_markup() {
        assert_eq!(language("a.py").unwrap(), "python");
        assert_eq!(language("a.js").unwrap(), "javascript");
        assert_eq!(language("a.ts").unwrap(), "typescript");
        assert_eq!(language("a.go").unwrap(), "go");
        for path in [
            "no_ext",
            "a.",
            "js.<script>",
            "a.extensionthatismuchtoolong",
        ] {
            assert_eq!(language(path), None);
        }
    }
}
