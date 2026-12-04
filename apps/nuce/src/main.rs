//! The `nuce` binary: wiring, CLI and startup sequencing.

use std::io::Write;
use std::process::ExitCode;

use nuce_platform::cli::{self, Command, EXIT_USAGE, USAGE};

mod app;
mod keys;
mod measure;
mod route;

fn main() -> ExitCode {
    // First statement: the basis of --measure-startup's first_frame_ms (see `measure`).
    let main_entry = std::time::Instant::now();
    // --version / --help / usage errors return before any window or event-loop work.
    match cli::parse_env() {
        Ok(Command::Version) => {
            let _ = writeln!(
                std::io::stdout(),
                "{}",
                cli::version_line(env!("CARGO_PKG_VERSION"))
            );
            ExitCode::SUCCESS
        }
        Ok(Command::Help) => {
            let _ = write!(std::io::stdout(), "{USAGE}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            let _ = write!(std::io::stderr(), "nuce: {e}\n\n{USAGE}");
            ExitCode::from(EXIT_USAGE)
        }
        Ok(Command::Run(args)) => {
            let start = args
                .measure_startup
                .then(|| measure::ProcessStart::from_main_entry(main_entry));
            nuce_platform::run(&args, app::NuceApp::new(start, args.path.as_deref()))
        }
    }
}
