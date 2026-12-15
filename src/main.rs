#![forbid(unsafe_code)]
use std::process::ExitCode;
use stdbuf::run;

fn main() -> ExitCode {
    ExitCode::from(run() as u8)
}
