//! The herdr plugin manifest carries its own copy of hound's version; a
//! release (scripts/set-version) rewrites both. This keeps them from drifting.

const MANIFEST: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../herdr-plugin.toml"
));

/// The quoted value of the first top-level `version = "…"` line.
fn top_level_version(toml: &str) -> Option<&str> {
    toml.lines()
        .find_map(|line| line.strip_prefix("version = \""))
        .and_then(|rest| rest.split('"').next())
}

#[test]
fn plugin_manifest_version_matches_cargo() {
    assert_eq!(
        top_level_version(MANIFEST),
        Some(env!("CARGO_PKG_VERSION")),
        "herdr-plugin.toml version must match Cargo.toml"
    );
}

#[test]
fn guard_reads_the_top_level_version_line() {
    let toml = "id = \"example\"\nmin_herdr_version = \"9.9.9\"\nversion = \"1.2.3\"\n";
    assert_eq!(top_level_version(toml), Some("1.2.3"));
}

fn manifest() -> toml::Table {
    MANIFEST.parse().expect("herdr-plugin.toml parses")
}

fn argv(item: &toml::Value) -> Vec<&str> {
    item["command"]
        .as_array()
        .expect("command is an array")
        .iter()
        .map(|a| a.as_str().expect("command arguments are strings"))
        .collect()
}

/// `herdr plugin install` builds hound from the checked-out tag; there are no
/// prebuilt binaries.
#[test]
fn install_builds_hound_from_the_checkout() {
    let builds = manifest()["build"].as_array().expect("[[build]]").clone();
    assert_eq!(builds.len(), 1);
    assert_eq!(
        argv(&builds[0]),
        ["cargo", "build", "--release", "--locked", "-p", "hound"]
    );
}

/// Panes run the plugin's own build, not whatever `hound` is on the herdr
/// server's PATH (there may be none).
#[test]
fn panes_run_the_plugins_own_binary() {
    let panes = manifest()["panes"].as_array().expect("[[panes]]").clone();
    assert_eq!(panes.len(), 3);
    for pane in &panes {
        let id = pane["id"].as_str().unwrap();
        assert_eq!(
            argv(pane),
            [
                "sh",
                "-c",
                &format!("exec \"$HERDR_PLUGIN_ROOT/target/release/hound\" ui --scope {id}")
            ],
            "pane {id}"
        );
    }
}
