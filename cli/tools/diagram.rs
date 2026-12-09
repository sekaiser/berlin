use crate::{args::diagram::Options, tasks::graphics};
use anyhow::{Context, Error, bail};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub fn run(options: Options) -> Result<(), Error> {
    let output = validate_output(&options)?;
    let parent = output.parent().context("output has no parent")?;
    let svg = render(&options, parent)?;
    install_svg(&svg, &output, parent)?;
    println!("{}", output.display());
    Ok(())
}

fn validate_output(options: &Options) -> Result<PathBuf, Error> {
    if !options.allow_tex {
        bail!(
            "render-diagram requires --allow-tex for trusted source and toolchains; not a sandbox"
        );
    }
    if options.output.extension().is_none_or(|ext| ext != "svg") {
        bail!("diagram output must be an SVG file");
    }
    let output = std::path::absolute(&options.output)?;
    let parent = output.parent().context("output has no parent")?;
    if !parent.is_dir() {
        bail!("create the output directory before rendering");
    }
    reject_source_overwrite(&output, &options.source)?;
    check_input_boundary(options.input_root.as_deref(), parent)?;
    Ok(output)
}

fn reject_source_overwrite(output: &Path, source: &Path) -> Result<(), Error> {
    if output == std::path::absolute(source)?
        || fs::symlink_metadata(output).is_ok_and(|m| m.file_type().is_symlink())
    {
        bail!("output cannot replace source or a symlink");
    }
    Ok(())
}

fn check_input_boundary(input_root: Option<&Path>, output_parent: &Path) -> Result<(), Error> {
    if let Some(root) = input_root {
        let root = root.canonicalize()?;
        if output_parent.canonicalize()?.starts_with(&root) {
            bail!(
                "output must be outside the declared input directory to avoid a cache feedback loop"
            );
        }
    }
    Ok(())
}

fn render(options: &Options, output_parent: &Path) -> Result<Vec<u8>, Error> {
    let source = String::from_utf8(graphics::read_bounded(&options.source, 1024 * 1024)?)?;
    let inputs = graphics::snapshot(options.input_root.as_deref())?;
    let cache_root = options.cache_root.as_deref().unwrap_or(output_parent);
    graphics::render(
        &source,
        &inputs,
        options.engine.parse().map_err(Error::msg)?,
        cache_root,
        options.no_cache,
    )
}

fn install_svg(svg: &[u8], output: &Path, parent: &Path) -> Result<(), Error> {
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(svg)?;
    staged.persist(output).map_err(|e| e.error)?;
    Ok(())
}
