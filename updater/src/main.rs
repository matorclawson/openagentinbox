//! `openagentinbox-update`: verify a release, check for one, install it, or switch back.
mod manifest;
mod serve;
mod upgrade;

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};
use upgrade::Options;

const USAGE: &str = "usage: openagentinbox-update verify DIR --key PUBLIC.pem
       openagentinbox-update check [--to VERSION]
       openagentinbox-update update [--to VERSION]
       openagentinbox-update rollback
       openagentinbox-update serve --origin URL [--listen ADDRESS] [--spool DIR]
       openagentinbox-update apply [--spool DIR]
options: --key PEM --releases URL --base DIR --db PATH --health URL --service UNIT --wait SECONDS";

fn run(args: &[String]) -> manifest::Result<String> {
    let mut words = Vec::new();
    let mut options = Options::default();
    let mut args = args.iter();
    let mut listen = SocketAddr::from(([127, 0, 0, 1], 4311));
    let mut origin = String::new();
    let mut spool = PathBuf::from("/var/lib/openagentinbox-update");
    while let Some(arg) = args.next() {
        if !arg.starts_with("--") {
            words.push(arg.as_str());
            continue;
        }
        let value = args.next().ok_or(USAGE)?.clone();
        match arg.as_str() {
            // Empty would mean "not given" below, and pick a key nobody asked for.
            "--key" if value.is_empty() => return Err("--key needs a path".into()),
            "--key" => options.key = value,
            "--releases" => options.releases = value,
            "--base" => options.base = value.into(),
            "--db" => options.db = value.into(),
            "--health" => options.health = value,
            "--service" => options.service = value,
            "--to" => options.to = Some(value),
            "--listen" => listen = value.parse().map_err(|_| USAGE)?,
            "--origin" => origin = value,
            "--spool" => spool = value.into(),
            "--wait" => options.wait = Duration::from_secs(value.parse().map_err(|_| USAGE)?),
            _ => return Err(USAGE.into()),
        }
    }
    match words[..] {
        ["verify", dir] => {
            let pem = manifest::read_text(Path::new(&options.key_path()))?;
            let release = manifest::verify(Path::new(dir), &manifest::public_key(&pem)?)?;
            Ok(format!(
                "verified {} at {}, released {}, for {}",
                release.version,
                release.commit,
                release.released_at,
                release.platforms.join(" ")
            ))
        }
        ["check"] => upgrade::check(&options),
        ["update"] => upgrade::update(&options),
        ["rollback"] => upgrade::rollback(&options),
        ["apply"] => serve::apply(options, &spool),
        ["serve"] => serve::serve(serve::Service {
            options,
            listen,
            origin,
            spool,
        })
        .map(|()| String::new()),
        _ => Err(USAGE.into()),
    }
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
