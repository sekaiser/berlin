//! Presentation and exit behavior for the local authoring report.

use std::io::{self, Write};

use anyhow::{Error, bail};
use berlin_content::{
    AuthoringFinding, AuthoringIssue, AuthoringOrigin, AuthoringReport, Severity,
};
use serde::Serialize;

use crate::{args::CheckFlags, project::Project, tasks::check::Report};

#[derive(Serialize)]
struct CheckOutput<'a> {
    schema_version: u32,
    pipeline: &'a str,
    #[serde(flatten)]
    outcome: Outcome,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Outcome {
    Complete { report: Report },
    Incomplete { message: String },
}

pub fn check(flags: CheckFlags, pipeline_files: Vec<std::path::PathBuf>) -> Result<(), Error> {
    let result = Project::load(pipeline_files)
        .and_then(|project| crate::tasks::check::inspect(&project, &flags.pipeline));
    let outcome = match result {
        Ok(report) => Outcome::Complete { report },
        Err(error) => Outcome::Incomplete {
            message: format!("{error:#}"),
        },
    };
    let output = CheckOutput {
        schema_version: 1,
        pipeline: &flags.pipeline,
        outcome,
    };
    let mut stdout = io::stdout().lock();
    output.write(&mut stdout, flags.json)?;
    stdout.flush()?;
    match &output.outcome {
        Outcome::Complete { report } if !report.has_errors() => Ok(()),
        _ => bail!("Authoring check failed; see the report above"),
    }
}

impl CheckOutput<'_> {
    fn write(&self, output: &mut impl Write, json: bool) -> Result<(), Error> {
        if json {
            serde_json::to_writer_pretty(&mut *output, self)?;
            writeln!(output)?;
        } else {
            write_text(output, self)?;
        }
        Ok(())
    }
}

fn write_text(output: &mut impl Write, check: &CheckOutput<'_>) -> io::Result<()> {
    writeln!(output, "Authoring check: {}", check.pipeline)?;
    let Some(report) = write_context(output, &check.outcome)? else {
        return Ok(());
    };
    write_authoring_summary(output, report)?;
    for (severity, heading) in [
        (Severity::Error, "Publication errors"),
        (Severity::Observation, "Editorial observations (optional)"),
    ] {
        write_findings(output, report, severity, heading)?;
    }
    writeln!(
        output,
        "\nScope: document connections in prepared Markdown/semantic documents after mappings; not a full site validation."
    )
}

fn write_context<'a>(
    output: &mut impl Write,
    outcome: &'a Outcome,
) -> io::Result<Option<&'a AuthoringReport>> {
    match outcome {
        Outcome::Complete {
            report: Report::Authoring(report),
        } => Ok(Some(report)),
        Outcome::Complete {
            report:
                Report::Publication {
                    publication,
                    placements,
                    sources,
                    authoring,
                    ..
                },
        } => {
            writeln!(
                output,
                "Publication: {publication}; placements: {placements}; sources: {sources}"
            )?;
            Ok(authoring.as_ref())
        }
        Outcome::Incomplete { message } => {
            writeln!(output, "Incomplete: {message}")?;
            Ok(None)
        }
    }
}

fn write_authoring_summary(output: &mut impl Write, report: &AuthoringReport) -> io::Result<()> {
    let errors = report
        .findings
        .iter()
        .filter(|finding| finding.severity == Severity::Error)
        .count();
    writeln!(
        output,
        "Published documents: {}; guides: {}; excluded drafts: {}",
        report.published_documents, report.guides, report.excluded_drafts
    )?;
    writeln!(
        output,
        "{errors} errors, {} editorial observations",
        report.findings.len() - errors
    )
}

fn write_findings(
    output: &mut impl Write,
    report: &AuthoringReport,
    severity: Severity,
    heading: &str,
) -> io::Result<()> {
    let findings = report
        .findings
        .iter()
        .filter(|finding| finding.severity == severity);
    let mut findings = findings.peekable();
    if findings.peek().is_none() {
        return Ok(());
    }
    writeln!(output, "\n{heading}")?;
    findings.try_for_each(|finding| write_finding(output, finding))
}

fn write_finding(output: &mut impl Write, finding: &AuthoringFinding) -> io::Result<()> {
    let location = &finding.location;
    writeln!(
        output,
        "  {} — {}",
        location.document.0,
        IssueText(&finding.issue)
    )?;
    if let Some(origin) = &location.origin {
        write_origin(output, origin)?;
    }
    write_source(output, &location.source, location.anchor.as_ref())?;
    if let Some(excerpt) = &location.excerpt {
        writeln!(output, "    {excerpt}")?;
    }
    Ok(())
}

fn write_source(
    output: &mut impl Write,
    source: &str,
    anchor: Option<&berlin_document::ComponentId>,
) -> io::Result<()> {
    write!(output, "    {}", source)?;
    if let Some(anchor) = anchor {
        write!(output, "#{}", anchor.0)?;
    }
    writeln!(output)
}

fn write_origin(output: &mut impl Write, origin: &AuthoringOrigin) -> io::Result<()> {
    let heading = origin
        .heading
        .as_ref()
        .map(|heading| format!(" — {}", heading.outline.join(" / ")))
        .unwrap_or_default();
    let stale = if origin.stale {
        " (source changed since export; file only)"
    } else {
        ""
    };
    writeln!(output, "    Org: {}{heading}{stale}", origin.source)
}

struct IssueText<'a>(&'a AuthoringIssue);

impl std::fmt::Display for IssueText<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            AuthoringIssue::UnresolvedReference { target } => write!(
                formatter,
                "unresolved_reference: target '{}' is not in the published collection",
                target.0
            ),
            AuthoringIssue::DisconnectedNote => {
                formatter.write_str("disconnected_note: no connections to other published notes")
            }
            AuthoringIssue::NotInGuide => {
                formatter.write_str("not_in_guide: not directly linked from a published guide")
            }
        }
    }
}
