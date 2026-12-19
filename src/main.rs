use std::error::Error;
use std::process::ExitCode;

use clap::Parser;
use hippocampus::cli::{self, Cli, CliError};
use hippocampus::services::EvalError;

fn main() -> ExitCode {
    match cli::run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            let mut source = err.source();
            while let Some(cause) = source {
                eprintln!("  caused by: {cause}");
                source = cause.source();
            }
            match err {
                CliError::Regressed(_) | CliError::Eval(EvalError::Parity(_)) => ExitCode::from(3),
                _ => ExitCode::FAILURE,
            }
        }
    }
}
