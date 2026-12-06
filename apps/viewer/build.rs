//! What the about window tells of the build: the commit, when, for which platform, with which
//! compiler

use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    let mut commit = output("git", &["rev-parse", "--short", "HEAD"]).unwrap_or_default();
    // Changes not committed yet: the build is not exactly that commit
    let changed = output("git", &["status", "--porcelain", "--untracked-files=no"])
        .is_some_and(|status| !status.is_empty());
    if !commit.is_empty() && changed {
        commit.push_str("-dirty");
    }
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let compiler = output(&rustc, &["--version"]).unwrap_or_default();
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=VIEWER_COMMIT={commit}");
    println!("cargo:rustc-env=VIEWER_COMPILER={compiler}");
    println!("cargo:rustc-env=VIEWER_TARGET={target}");
    println!("cargo:rustc-env=VIEWER_BUILT={}", now());
    // Again when the commit or the code changes: when the viewer is built again anyway
    for path in [
        "build.rs",
        "src",
        "../../crates",
        "../../Cargo.toml",
        "../../Cargo.lock",
        "../../.git/HEAD",
        "../../.git/index",
        "../../.git/refs/heads",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
}

/// What a command prints, trimmed, when it runs
#[expect(
    clippy::disallowed_methods,
    reason = "the build asks git and rustc, the viewer itself starts no process"
)]
fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// The time in UTC, as `2026-12-06 14:05 UTC`
fn now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // From days since 1970-01-01 to a civil date (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year}-{month:02}-{day:02} {:02}:{:02} UTC",
        rest / 3600,
        rest % 3600 / 60
    )
}
