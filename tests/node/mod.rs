//! Whether the tests that run the dashboard's JavaScript can run here.

use std::process::Command;

/// The oldest Node the scripts work with: it has WebCrypto Ed25519.
pub const OLDEST: u32 = 20;

/// True when Node is new enough. Without it a test may skip on a developer's
/// machine, but never in CI, where a test that did not run would count as
/// passed.
pub fn usable(installed: Option<u32>, ci: bool) -> bool {
    let usable = installed.is_some_and(|major| major >= OLDEST);
    let found = installed.map_or("none".to_string(), |major| major.to_string());
    let needed = format!("these tests need `node` {OLDEST} or newer on PATH, found {found}");
    assert!(usable || !ci, "{needed}");
    if !usable {
        eprintln!("SKIPPED: {needed}");
    }
    usable
}

/// [`usable`] for this machine.
pub fn available() -> bool {
    let ci = std::env::var("CI").is_ok_and(|value| !matches!(value.as_str(), "" | "0" | "false"));
    usable(major(), ci)
}

/// The major version of the installed Node.
fn major() -> Option<u32> {
    let out = Command::new("node").arg("--version").output().ok()?;
    let version = String::from_utf8(out.stdout).ok()?;
    let major = version.trim().trim_start_matches('v').split('.').next()?;
    major.parse().ok()
}
