//! Checks that Hermit's crates use one another only as README.md says they
//! may ("Crates depend downwards only"), so that a feature cannot come to
//! lean on another without this failing.
//!
//! A new crate in `crates/` is added to [`LAYERS`].

use std::collections::BTreeMap;
use std::env;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layer {
    /// Puts the features together, and is used by none of them.
    App,
    /// Uses no other feature, except [`SEARCH`].
    Feature,
    /// Used by the features.
    Service,
    /// Used by anything, and uses nothing above it.
    Foundation,
}

/// Every crate in `crates/`, and the layer it is in.
const LAYERS: &[(&str, Layer)] = &[
    ("hermit", Layer::App),
    ("hermit-apps", Layer::Feature),
    ("hermit-calculator", Layer::Feature),
    ("hermit-formatter", Layer::Feature),
    ("hermit-hotkey", Layer::Feature),
    ("hermit-search", Layer::Feature),
    ("hermit-writing", Layer::Feature),
    ("hermit-ai", Layer::Service),
    ("hermit-desktop", Layer::Service),
    ("hermit-selection", Layer::Service),
    ("hermit-base", Layer::Foundation),
    ("hermit-icons", Layer::Foundation),
    ("hermit-telemetry", Layer::Foundation),
    ("hermit-ui", Layer::Foundation),
];

/// The one feature another may use: a feature with items for the launcher
/// says what they are with its types. It uses no feature itself.
const SEARCH: &str = "hermit-search";

fn layer(name: &str) -> Option<Layer> {
    LAYERS
        .iter()
        .find(|(listed, _)| *listed == name)
        .map(|(_, layer)| *layer)
}

/// Whether the crate `user` may depend on the crate `used`, each given with
/// its layer.
fn may_use(user: (&str, Layer), used: (&str, Layer)) -> bool {
    match (user.1, used.1) {
        (_, Layer::App) => false,
        (Layer::App, _) => true,
        (Layer::Feature, Layer::Feature) => used.0 == SEARCH && user.0 != SEARCH,
        (Layer::Feature, Layer::Service | Layer::Foundation) => true,
        (Layer::Service, Layer::Feature) => false,
        (Layer::Service, Layer::Service | Layer::Foundation) => true,
        (Layer::Foundation, Layer::Feature | Layer::Service) => false,
        (Layer::Foundation, Layer::Foundation) => true,
    }
}

/// A crate of the workspace, as `cargo metadata` describes it.
struct Member {
    /// Whether it is somewhere in `crates/`, rather than a tool.
    is_in_crates: bool,
    /// The other crates of the workspace it depends on, for any build: tests
    /// too.
    uses: Vec<String>,
}

/// Every crate of the workspace, by name.
fn workspace() -> BTreeMap<String, Member> {
    // As Cargo names them to the test when it runs, which may be elsewhere
    // than where it was built.
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let manifest_dir =
        env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into());
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(manifest_dir)
        .output()
        .expect("run cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).expect("cargo metadata is JSON");
    let crates_dir = Path::new(
        metadata["workspace_root"]
            .as_str()
            .expect("a workspace root"),
    )
    .join("crates");
    let packages = metadata["packages"].as_array().expect("packages");
    let name = |value: &Value| value["name"].as_str().expect("a name").to_owned();
    let names: Vec<String> = packages.iter().map(name).collect();

    packages
        .iter()
        .map(|package| {
            let manifest = Path::new(package["manifest_path"].as_str().expect("a manifest path"));
            let this = name(package);
            let mut uses: Vec<String> = package["dependencies"]
                .as_array()
                .expect("dependencies")
                .iter()
                .map(name)
                // A crate may depend on itself, to test with its own
                // `test-support` feature on.
                .filter(|used| names.contains(used) && *used != this)
                .collect();
            uses.sort();
            uses.dedup();
            let member = Member {
                is_in_crates: manifest.starts_with(&crates_dir),
                uses,
            };
            (this, member)
        })
        .collect()
}

#[test]
fn every_crate_is_in_a_layer() {
    let workspace = workspace();
    let crates: Vec<&str> = workspace
        .iter()
        .filter(|(_, member)| member.is_in_crates)
        .map(|(name, _)| name.as_str())
        .collect();
    let mut listed: Vec<&str> = LAYERS.iter().map(|(name, _)| *name).collect();
    listed.sort_unstable();
    assert_eq!(
        crates, listed,
        "`LAYERS` lists another set of crates than `crates/` holds: say which layer a new crate \
         is in, and take out one that is gone"
    );

    // Telemetry sends the spans and events of crates named `hermit…`, and
    // drops everyone else's.
    for name in crates {
        assert!(
            name == "hermit" || name.starts_with("hermit-"),
            "{name} is not named `hermit-<part>`, so telemetry would drop what it records"
        );
    }
}

#[test]
fn crates_depend_downwards_only() {
    let workspace = workspace();
    let mut refused = Vec::new();
    for (name, member) in workspace.iter().filter(|(_, member)| member.is_in_crates) {
        let Some(user) = layer(name) else {
            // `every_crate_is_in_a_layer` says so.
            continue;
        };
        for used in &member.uses {
            match layer(used) {
                Some(layer) if may_use((name, user), (used, layer)) => {}
                Some(layer) => {
                    refused.push(format!("{name} ({user:?}) depends on {used} ({layer:?})"))
                }
                None => refused.push(format!(
                    "{name} depends on {used}, which is not one of `crates/`"
                )),
            }
        }
    }
    assert!(
        refused.is_empty(),
        "crates may depend downwards only (see README.md, \"Project structure\"). When a crate \
         needs something from above it or beside it, the app hands it over.\n  {}",
        refused.join("\n  ")
    );
}

#[test]
fn the_rules_refuse_what_the_readme_forbids() {
    let app = ("hermit", Layer::App);
    let search = (SEARCH, Layer::Feature);
    let apps = ("hermit-apps", Layer::Feature);
    let calculator = ("hermit-calculator", Layer::Feature);
    let desktop = ("hermit-desktop", Layer::Service);
    let ui = ("hermit-ui", Layer::Foundation);
    let base = ("hermit-base", Layer::Foundation);

    // The app uses everything, and nothing uses the app.
    for used in [search, apps, desktop, ui] {
        assert!(may_use(app, used));
        assert!(!may_use(used, app));
    }
    // A feature uses no other, but `search`, which uses none.
    assert!(!may_use(apps, calculator));
    assert!(may_use(apps, search));
    assert!(!may_use(search, apps));
    // Features use what is below them, which uses no feature.
    assert!(may_use(apps, desktop));
    assert!(may_use(apps, ui));
    assert!(!may_use(desktop, apps));
    assert!(!may_use(ui, search));
    // Foundations use nothing above them.
    assert!(may_use(desktop, base));
    assert!(!may_use(base, desktop));
    assert!(may_use(ui, base));
}
