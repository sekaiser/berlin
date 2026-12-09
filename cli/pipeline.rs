use crate::project::Project;
use std::fs;

use anyhow::Context;
use anyhow::Error;
use berlin_core::Operation;
use berlin_core::PipelineLoader as _;

use crate::args::PlanFlags;

pub fn load_pipeline_program(
    project: &Project,
) -> Result<berlin_pipeline_dsl::RhaiPipelineLoader, Error> {
    Ok(load_pipeline_program_snapshot(project)?.0)
}

pub(crate) fn load_pipeline_program_snapshot(
    project: &Project,
) -> Result<
    (
        berlin_pipeline_dsl::RhaiPipelineLoader,
        Vec<crate::tasks::receipt::ConsumedInput>,
    ),
    Error,
> {
    let mut source = String::new();
    let mut snapshots = Vec::new();
    let mut locations = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut line = 1;
    for (index, path) in project.pipeline_files().iter().enumerate() {
        let text = fs::read_to_string(path)
            .with_context(|| format!("Failed reading Rhai pipeline '{}'", path.display()))?;
        if !seen.insert(path.canonicalize()?) {
            anyhow::bail!("Pipeline file selected more than once: {}", path.display());
        }
        locations.push(format!("{} starts at line {line}", path.display()));
        line += text.bytes().filter(|byte| *byte == b'\n').count() + 1;
        source.push_str(&text);
        source.push('\n');
        snapshots.push(crate::tasks::receipt::ConsumedInput::new(
            path.clone(),
            format!("pipelines/{index}.rhai"),
            text.as_bytes(),
        ));
    }
    let program = berlin_pipeline_dsl::RhaiPipelineLoader::new(&source)
        .map_err(|error| anyhow::anyhow!("{}\nProgram sources: {}", error, locations.join("; ")))?;
    Ok((program, snapshots))
}

pub fn print_current_plan(
    flags: PlanFlags,
    pipeline_files: Vec<std::path::PathBuf>,
) -> Result<(), Error> {
    let project = Project::load(pipeline_files)?;
    let plan = load_pipeline_program(&project)?
        .load(&flags.pipeline)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    plan.validate()?;

    if flags.json {
        println!("{}", serde_json::to_string_pretty(&plan)?);
        return Ok(());
    }

    for node in plan.topological_order()? {
        let dependencies = if node.dependencies.is_empty() {
            "source".to_string()
        } else {
            node.dependencies
                .iter()
                .map(|id| id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let output = node
            .output_path
            .as_ref()
            .map(|path| format!(" -> {}", path.display()))
            .unwrap_or_default();

        let description = node.operation.describe();
        println!(
            "{:<18} {:<24} <- {:<30} [{:?}]{}",
            node.id,
            operation_name(&node.operation, description.label),
            dependencies,
            description.signature.output,
            output,
        );
        if let Some(destination) = &node.deployment {
            println!(
                "  deployment (explicit release/publish only): {}",
                serde_json::to_string(destination)?
            );
        }
    }

    Ok(())
}

fn operation_name(operation: &Operation, label: &str) -> String {
    match operation {
        Operation::LoadLatex { pattern }
        | Operation::LoadOrg { pattern }
        | Operation::LoadMarkdown { pattern }
        | Operation::LoadData { pattern }
        | Operation::LoadCss { pattern }
        | Operation::LoadAssets { pattern } => format!("{label} {pattern}"),
        Operation::Compose { composer } => format!("{label} {}", composer.name()),
        Operation::CompileDiagrams { engine } => format!("{label} ({})", engine.program()),
        Operation::ExportOrg { backend, section } => format!("{label} ({backend}, {section})"),
        Operation::ParseResources { namespace } => format!("{label} ({namespace})"),
        Operation::MapDocuments { mapper } => format!("{label} ({})", mapper.as_str()),
        _ => label.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_labels_include_selected_operation_arguments() {
        let cases = [
            (
                Operation::LoadLatex {
                    pattern: "papers/*.tex".into(),
                },
                "load latex papers/*.tex",
            ),
            (
                Operation::Compose {
                    composer: berlin_core::FunctionRef::new("notebook").into(),
                },
                "compose notebook",
            ),
            (
                Operation::CompileDiagrams {
                    engine: berlin_core::TexEngine::LuaLatex,
                },
                "compile diagrams (lualatex)",
            ),
            (
                Operation::ExportOrg {
                    backend: "hugo".into(),
                    section: "notes".into(),
                },
                "export org (hugo, notes)",
            ),
            (
                Operation::ParseResources {
                    namespace: "reading".into(),
                },
                "parse resources (reading)",
            ),
            (
                Operation::MapDocuments {
                    mapper: berlin_core::FunctionRef::new("edit"),
                },
                "map documents (edit)",
            ),
            (Operation::CompileCss, "compile css"),
        ];
        for (operation, label) in cases {
            assert_eq!(
                operation_name(&operation, operation.describe().label),
                label
            );
        }
    }

    fn scripted_plan(name: &str) -> berlin_core::PipelinePlan {
        berlin_pipeline_dsl::RhaiPipelineLoader::new(include_str!(
            "../support/fixtures/publishing/berlin.pipeline.rhai"
        ))
        .unwrap()
        .load(name)
        .unwrap()
    }

    #[test]
    fn scripted_plans_are_valid() {
        for name in ["org", "site", "linkedin"] {
            assert_eq!(scripted_plan(name).validate(), Ok(()));
        }

        assert_eq!(
            scripted_plan("site")
                .nodes()
                .iter()
                .find(|node| node.id.as_str() == "html")
                .map(|node| node.operation.output_kind()),
            Some(berlin_core::ArtifactKind::Website)
        );
        assert_eq!(
            scripted_plan("linkedin")
                .nodes()
                .last()
                .map(|node| node.operation.output_kind()),
            Some(berlin_core::ArtifactKind::PublicationText)
        );
    }
}
