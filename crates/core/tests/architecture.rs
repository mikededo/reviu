use std::process::Command;

use serde_json::Value;

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "asks Cargo for the workspace graph"
)]
fn workspace_dependencies_point_inward() {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--locked", "--no-deps", "--format-version", "1"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
    let packages = metadata["packages"].as_array().unwrap();
    for package in packages {
        let owner = package["name"].as_str().unwrap();
        if owner == "reviu-desktop" {
            continue;
        }
        for dependency in package["dependencies"].as_array().unwrap() {
            let name = dependency["name"].as_str().unwrap();
            let internal = packages.iter().any(|other| other["name"] == name);
            assert!(
                !internal || matches!(name, "reviu-core" | "reviu-process"),
                "{owner} cannot depend on {name}"
            );
            assert!(
                name != "zgx" && !name.starts_with("zgx-"),
                "only desktop can depend on {name}, not {owner}"
            );
            if owner == "reviu-core" && dependency["kind"] != "dev" {
                assert!(
                    matches!(name, "serde" | "serde_json" | "thiserror" | "unicode-ident"),
                    "review {name} for IO and runtime dependencies before admitting it to core"
                );
            }
        }
    }
}
