//! Reads prefer the canonical tree, migration refuses to merge independent trees.

use std::process::Command;

#[test]
fn migration_refuses_and_names_both_places() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let home = std::env::temp_dir().join(format!("oai-conflict-{}-{stamp}", std::process::id()));
    let places = [".config/ac.zeo/openagentinbox", ".config/openagentinbox"].map(|p| home.join(p));
    for place in &places {
        std::fs::create_dir_all(place.join("seats")).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_openagentinbox"))
        .arg("doctor")
        .env("HOME", &home)
        .output()
        .unwrap();
    assert!(out.status.success());
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(value["selectedProfiles"], places[0].to_str().unwrap());
    for words in [&["migrate-paths"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_openagentinbox"))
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
