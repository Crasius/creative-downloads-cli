//! `cdl completion <shell>`: prints a completion script for bash, zsh, fish, PowerShell or elvish.

use clap::CommandFactory;
use clap_complete::Shell;

use crate::cli::Cli;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// The shell to print the script for.
    #[arg(value_enum)]
    pub shell: Shell,
}

pub fn run(args: &Args) {
    let mut command = Cli::command();
    clap_complete::generate(args.shell, &mut command, "cdl", &mut std::io::stdout());
}
