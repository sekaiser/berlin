mod args;
mod colors;
mod pipeline;
mod project;

mod tasks;
mod tools;
mod util;
mod version;

use std::env;

use anyhow::Error;

use crate::args::{BerlinSubcommand, Flags, ReleaseCommand, WorkspaceCommand, flags_from_vec};
use std::path::PathBuf;

fn run_local<F: std::future::Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(16)
        .build()
        .expect("Tokio runtime initialization failed");
    tokio::task::LocalSet::new().block_on(&runtime, future)
}

fn run_subcommand(flags: Flags) -> Result<(), Error> {
    let files = flags.pipeline_files;
    match flags.subcommand {
        BerlinSubcommand::Review(action) => tools::review::run(action, files),
        BerlinSubcommand::State(action) => tools::state::run(action, files),
        BerlinSubcommand::RenderDiagram(options) => tools::diagram::run(options),
        BerlinSubcommand::Announcement(action) => tools::announcement::run(action, files),
        BerlinSubcommand::Release(command) => run_release(command, files),
        BerlinSubcommand::Workspace(command) => run_workspace(command, files),
    }
}

fn run_release(command: ReleaseCommand, files: Vec<PathBuf>) -> Result<(), Error> {
    match command {
        ReleaseCommand::Prepare(release_flags) => tools::release::prepare(release_flags, files),
        ReleaseCommand::Plan(id) => tools::release::plan(&id, files),
        ReleaseCommand::Diff(diff_flags) => tools::release::diff(diff_flags, files),
        ReleaseCommand::Drafts(draft_flags) => tools::drafts::prepare(draft_flags, files),
        ReleaseCommand::Publish(publish_flags) => tools::release::publish(publish_flags, files),
        ReleaseCommand::Inspect(publication_flags) => {
            tools::release::inspect(publication_flags, files)
        }
    }
}

fn run_workspace(command: WorkspaceCommand, files: Vec<PathBuf>) -> Result<(), Error> {
    match command {
        WorkspaceCommand::Plan(plan_flags) => pipeline::print_current_plan(plan_flags, files),
        WorkspaceCommand::Check(check_flags) => tools::check::check(check_flags, files),
        WorkspaceCommand::Build(build_flags) => tools::build::build(build_flags, files),
        WorkspaceCommand::Serve(serve_flags) => run_local(tools::serve::serve(serve_flags, files)),
    }
}

fn setup_panic_hook() {
    // This function does two things inside of the panic hook:
    // - Tokio does not exit the process when a task panics, so we define a custom
    //   panic hook to implement this behaviour.
    // - We print a message to stderr to indicate that this is a bug in Berlin, and
    //   should be reported to us.
    let orig_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        eprintln!("\n============================================================");
        eprintln!("Berlin has panicked. This is a bug in Berlin. Please report this");
        eprintln!("at https://github.com/sekaiser/berlin/issues/new.");
        eprintln!("If you can reliably reproduce this panic, include the");
        eprintln!("reproduction steps and re-run with the RUST_BACKTRACE=1 env");
        eprintln!("var set and include the backtrace in your report.");
        eprintln!();
        eprintln!("Platform: {} {}", env::consts::OS, env::consts::ARCH);
        eprintln!("Version: {}", version::berlin());
        eprintln!("Args: {:?}", env::args().collect::<Vec<_>>());
        eprintln!();
        orig_hook(panic_info);
        std::process::exit(1);
    }));
}

fn unwrap_or_exit<T>(result: Result<T, Error>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => {
            let error_string = format!("{error:?}");
            let error_code = 1;

            eprintln!(
                "{}: {}",
                colors::red_bold("error"),
                error_string.trim_start_matches("error: ")
            );
            std::process::exit(error_code);
        }
    }
}

pub fn main() {
    setup_panic_hook();
    let args: Vec<String> = env::args().collect();

    let flags = match flags_from_vec(args) {
        Ok(flags) => flags,
        Err(err @ clap::Error { .. })
            if err.kind() == clap::error::ErrorKind::DisplayHelp
                || err.kind() == clap::error::ErrorKind::DisplayVersion =>
        {
            err.print().unwrap();
            std::process::exit(0);
        }
        Err(err) => unwrap_or_exit(Err(Error::from(err))),
    };
    util::logger::init(flags.log_level);

    unwrap_or_exit(run_subcommand(flags));
}
