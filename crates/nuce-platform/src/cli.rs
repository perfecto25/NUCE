//! Command-line parsing: `nuce [path]`, `--version`, `--help`, `--measure-startup`.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

/// Process exit code for a usage error (unknown flag, too many arguments).
pub const EXIT_USAGE: u8 = 2;

/// Usage text, printed to stdout for `--help` and to stderr after a usage error.
pub const USAGE: &str = "\
Usage: nuce [OPTIONS] [PATH]

Arguments:
  [PATH]             Folder to open

Options:
      --measure-startup  Print startup timings and exit
  -v, --version          Print version and exit
  -h, --help             Print this help and exit
";

/// Arguments for a normal launch.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Args {
    /// Folder (or file) path given on the command line.
    pub path: Option<PathBuf>,
    /// `--measure-startup` was given. Its behavior is implemented by the binary.
    pub measure_startup: bool,
}

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Launch the application.
    Run(Args),
    /// Print `nuce <version>` and exit 0.
    Version,
    /// Print [`USAGE`] to stdout and exit 0.
    Help,
}

/// A command-line usage error (exit code [`EXIT_USAGE`]).
#[derive(Debug)]
pub struct CliError(String);

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CliError {}

impl From<lexopt::Error> for CliError {
    fn from(e: lexopt::Error) -> Self {
        CliError(e.to_string())
    }
}

/// Parse the process arguments (skipping `argv[0]`).
pub fn parse_env() -> Result<Command, CliError> {
    parse_from(std::env::args_os().skip(1))
}

/// Parse the given arguments (without `argv[0]`).
pub fn parse_from<I>(args: I) -> Result<Command, CliError>
where
    I: IntoIterator<Item = OsString>,
{
    use lexopt::prelude::*;

    let mut parser = lexopt::Parser::from_args(args);
    let mut out = Args::default();
    while let Some(arg) = parser.next()? {
        match arg {
            Long("version") | Short('v') => return Ok(Command::Version),
            Long("help") | Short('h') => return Ok(Command::Help),
            Long("measure-startup") => out.measure_startup = true,
            Value(v) if out.path.is_none() => out.path = Some(PathBuf::from(v)),
            _ => return Err(arg.unexpected().into()),
        }
    }
    Ok(Command::Run(out))
}

/// The `--version` output line.
pub fn version_line(version: &str) -> String {
    format!("nuce {version}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command, CliError> {
        parse_from(args.iter().map(OsString::from))
    }

    // spec: platform/command-line-interface
    #[test]
    fn no_args_runs_without_path() {
        assert_eq!(parse(&[]).unwrap(), Command::Run(Args::default()));
    }

    // spec: platform/command-line-interface
    #[test]
    fn path_is_captured() {
        let Command::Run(a) = parse(&["/tmp/demo"]).unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(a.path, Some(PathBuf::from("/tmp/demo")));
        assert!(!a.measure_startup);
    }

    // spec: platform/command-line-interface
    #[test]
    fn version_flag() {
        assert_eq!(parse(&["--version"]).unwrap(), Command::Version);
        assert_eq!(parse(&["-v"]).unwrap(), Command::Version);
        assert_eq!(version_line("1.2.3"), "nuce 1.2.3");
    }

    // spec: platform/command-line-interface
    #[test]
    fn help_flag() {
        assert_eq!(parse(&["--help"]).unwrap(), Command::Help);
        assert_eq!(parse(&["-h"]).unwrap(), Command::Help);
    }

    // spec: platform/command-line-interface
    #[test]
    fn measure_startup_is_accepted_and_carried() {
        let Command::Run(a) = parse(&["--measure-startup", "x"]).unwrap() else {
            panic!("expected Run");
        };
        assert!(a.measure_startup);
        assert_eq!(a.path, Some(PathBuf::from("x")));
    }

    // spec: platform/command-line-interface
    #[test]
    fn unknown_flag_is_an_error() {
        let e = parse(&["--bogus"]).unwrap_err();
        assert!(e.to_string().contains("--bogus"), "{e}");
        assert!(parse(&["-z"]).is_err());
    }

    // spec: platform/command-line-interface
    #[test]
    fn second_positional_is_an_error() {
        assert!(parse(&["a", "b"]).is_err());
    }
}
