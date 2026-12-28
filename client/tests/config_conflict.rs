//! Two configuration directories that both hold files: a command that would have to pick one refuses.

use std::process::Command;

#[test]
fn commands_and_serve_refuse_and_name_both_places() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let home = std::env::temp_dir().join(format!("oai-conflict-{}-{stamp}", std::process::id()));
    let places = [".config/ac.zeo/openagentinbox", ".config/openagentinbox"].map(|p| home.join(p));
    for place in &places {
        std::fs::create_dir_all(place.join("seats")).unwrap();
    }
    for words in [
        &["whoami"][..],
        &["--seat", "a", "whoami"],
        &["notify", "serve"],
        &["notify", "serve", "status"],
        &["migrate-paths"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_openagentinbox-client"))
            .args(words)
            .env_remove("OPENAGENTINBOX_PROFILE")
            .env("HOME", &home)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{words:?}: {said}");
        for place in &places {
            assert!(said.contains(place.to_str().unwrap()), "{words:?}: {said}");
        }
    }
    std::fs::remove_dir_all(home).unwrap();
}
