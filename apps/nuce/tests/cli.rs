//! Integration tests for the `nuce` command line (no window is ever opened here).

use std::process::Command;

fn nuce(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_nuce"))
        .args(args)
        // Even if a display exists, these invocations must not open a window.
        .output()
        .expect("run nuce")
}

// spec: platform/command-line-interface
#[test]
fn version_flag() {
    let out = nuce(&["--version"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("nuce {}\n", env!("CARGO_PKG_VERSION"))
    );
    assert!(out.stderr.is_empty());
}

// spec: platform/command-line-interface
#[test]
fn help_flag() {
    let out = nuce(&["--help"]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Usage: nuce"), "{stdout}");
    assert!(stdout.contains("--measure-startup"), "{stdout}");
    assert!(out.stderr.is_empty());
}

// spec: platform/command-line-interface
#[test]
fn unknown_flag_prints_usage_and_exits_2() {
    let out = nuce(&["--bogus"]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--bogus"), "{stderr}");
    assert!(stderr.contains("Usage: nuce"), "{stderr}");
    assert!(out.stdout.is_empty());
}
