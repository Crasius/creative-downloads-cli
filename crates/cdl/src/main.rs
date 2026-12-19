//! `cdl`, the command line tool of Creative Downloads.
//!
//! The process runs one command and ends. It starts a small tokio runtime (at most four workers;
//! hashing runs on the blocking pool), so memory stays low even during a large upload.

mod cli;
mod commands;
mod context;
mod notes;
mod output;

use std::process::ExitCode;

use clap::Parser;

use crate::cli::{Cli, Command};
use crate::context::Context;

const MAX_WORKER_THREADS: usize = 4;

#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let workers =
        std::thread::available_parallelism().map_or(1, usize::from).min(MAX_WORKER_THREADS);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
        .expect("the tokio runtime must start");
    match runtime.block_on(run(cli)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            output::print_error(&error.to_string());
            ExitCode::from(error.exit_code())
        }
    }
}

async fn run(cli: Cli) -> cdl_core::Result<()> {
    if let Command::Completion(args) = &cli.command {
        commands::completion::run(args);
        return Ok(());
    }
    let context = Context::new(&cli.global)?;
    match cli.command {
        Command::Auth(command) => commands::auth::run(command, &context).await,
        Command::Token(command) => commands::token::run(command, &context).await,
        Command::Config(command) => commands::config::run(command, &context),
        Command::Publisher(command) => commands::publisher::run(command, &context).await,
        Command::Creation(command) => commands::creation::run(command, &context).await,
        Command::Variant(command) => commands::variant::run(command, &context).await,
        Command::Access(command) => commands::access::run(command, &context).await,
        Command::Package(command) => commands::package::run(command, &context).await,
        Command::Publish(args) => commands::publish::run(args, &context).await,
        Command::Community(command) => commands::community::run(command, &context).await,
        Command::Post(command) => commands::post::run(command, &context).await,
        Command::Media(command) => commands::media::run(command, &context).await,
        Command::Completion(_) => Ok(()),
    }
}
