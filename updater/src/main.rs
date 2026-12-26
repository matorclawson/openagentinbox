//! `openagentinbox-update verify DIR --key release-public.pem`
mod manifest;

use std::{path::Path, process::ExitCode};

fn run(args: &[String]) -> manifest::Result<String> {
    let [command, dir, flag, key] = args else {
        return Err("usage: openagentinbox-update verify DIR --key PUBLIC.pem".into());
    };
    if command != "verify" || flag != "--key" {
        return Err("usage: openagentinbox-update verify DIR --key PUBLIC.pem".into());
    }
    let pem = std::fs::read_to_string(key).map_err(|e| format!("{key}: {e}"))?;
    let release = manifest::verify(Path::new(dir), &manifest::public_key(&pem)?)?;
    Ok(format!(
        "verified {} at {}, released {}, for {}",
        release.version,
        release.commit,
        release.released_at,
        release.platforms.join(" ")
    ))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(reason) => {
            eprintln!("openagentinbox-update: {reason}");
            ExitCode::FAILURE
        }
    }
}
