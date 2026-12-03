mod app;
use clap::Parser;
use std::io::{self, Write};
use std::process::ExitCode;
use tkstat::cli::Cli;

fn main() -> ExitCode {
    let stdout = io::stdout();
    let stderr = io::stderr();
    let mut stdout = stdout.lock();
    let mut stderr = stderr.lock();
    let command = match Cli::parse().into_command() {
        Ok(command) => command,
        Err(message) => {
            let _ = writeln!(
                stderr,
                "error: {message}\n\nFor more information, try '--help'."
            );
            return ExitCode::from(2);
        }
    };

    match app::run(command, &mut stdout, &mut stderr) {
        Ok(code) => code,
        Err(error) if app::is_broken_pipe(&error) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(stderr, "Error: {error:#}");
            ExitCode::FAILURE
        }
    }
}
