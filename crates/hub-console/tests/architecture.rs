#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Architecture tests for `edger/tsui`.
//!
//! Enforces two rules mechanically:
//! - Zero `kudo` dependency anywhere in `edger/tsui` (crate manifests, source
//!   files, and the workspace lockfile).
//! - `jig::rust::prefer-file-modules`: no `src/**/mod.rs`.
//!
//! task: 864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4@864cdeebb1e3523efb4b0016c5ada14b8a6f95ab29cb3b70ffb61c25e63b66f4

use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if matches!(name, "target" | ".git") {
                continue;
            }
            walk(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn crate_manifests() -> Vec<PathBuf> {
    let crates_dir = repo_root().join("crates");
    let mut manifests = Vec::new();
    let Ok(entries) = fs::read_dir(&crates_dir) else {
        return manifests;
    };
    for entry in entries.flatten() {
        let manifest = entry.path().join("Cargo.toml");
        if manifest.is_file() {
            manifests.push(manifest);
        }
    }
    manifests.sort();
    manifests
}

#[test]
fn no_crate_depends_on_kudo() {
    let mut offenders = Vec::new();
    for manifest in crate_manifests() {
        let text = fs::read_to_string(&manifest).expect("read manifest");
        // Ignore comment lines; a `kudo` dependency would appear as a package
        // key (`kudo`, `kudo-*`, `kudo-node`, …) in a `[...dependencies]` table.
        let offending: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with('#'))
            .filter(|line| {
                let key = line
                    .split(['=', ' '])
                    .next()
                    .unwrap_or_default()
                    .trim_matches('"');
                key == "kudo" || key.starts_with("kudo-") || key.starts_with("kudo_")
            })
            .map(str::to_string)
            .collect();
        if !offending.is_empty() {
            offenders.push((manifest, offending));
        }
    }
    assert!(
        offenders.is_empty(),
        "crates must not depend on kudo: {offenders:?}"
    );
}

#[test]
fn no_source_file_mentions_kudo_as_a_dependency() {
    let mut files = Vec::new();
    for crate_dir in std::fs::read_dir(repo_root().join("crates"))
        .expect("crates dir")
        .flatten()
    {
        walk(&crate_dir.path().join("src"), &mut files);
    }
    let mut offenders = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).unwrap_or_default();
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*') {
                continue;
            }
            if trimmed.contains("kudo::") || trimmed.contains("use kudo") {
                offenders.push(file.clone());
                break;
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "source files must not reference kudo: {offenders:?}"
    );
}

#[test]
fn lockfile_has_no_kudo_package() {
    let lock = fs::read_to_string(repo_root().join("Cargo.lock")).expect("read Cargo.lock");
    for block in lock.split("[[package]]") {
        let name_line = block
            .lines()
            .find(|line| line.trim_start().starts_with("name = "));
        if let Some(line) = name_line {
            let name = line.split('"').nth(1).unwrap_or_default().to_string();
            assert!(
                !(name == "kudo" || name.starts_with("kudo-") || name.starts_with("kudo_")),
                "Cargo.lock contains a kudo package: {name}"
            );
        }
    }
}

#[test]
fn no_mod_rs_in_src() {
    // implements: ed2cb00f8eb9d695a32f254c55ae4722e8b2f30a9b782d3b6911e00d61f046a9@ed2cb00f8eb9d695a32f254c55ae4722e8b2f30a9b782d3b6911e00d61f046a9
    let mut files = Vec::new();
    for crate_dir in std::fs::read_dir(repo_root().join("crates"))
        .expect("crates dir")
        .flatten()
    {
        walk(&crate_dir.path().join("src"), &mut files);
    }
    let offenders: Vec<PathBuf> = files
        .into_iter()
        .filter(|p| p.file_name().and_then(|n| n.to_str()) == Some("mod.rs"))
        .collect();
    assert!(
        offenders.is_empty(),
        "modules must be foo.rs, never foo/mod.rs: {offenders:?}"
    );
}

#[test]
fn tsui_core_and_tsui_web_do_not_depend_on_hub() {
    for crate_name in ["tsui-core", "tsui-web"] {
        let manifest = repo_root()
            .join("crates")
            .join(crate_name)
            .join("Cargo.toml");
        let text = fs::read_to_string(&manifest).expect("read manifest");
        let offending: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with('#'))
            .filter(|line| {
                let key = line
                    .split(['=', ' '])
                    .next()
                    .unwrap_or_default()
                    .trim_matches('"');
                key == "hub" || key == "hub-protocol" || key == "hub_protocol" || key == "node"
            })
            .map(str::to_string)
            .collect();
        assert!(
            offending.is_empty(),
            "{crate_name} must not depend on hub/hub-protocol/node: {offending:?}"
        );
    }
}

#[test]
fn packaging_modules_exist_and_have_no_kudo_dependency() {
    let packaging = repo_root()
        .join("crates")
        .join("hub-console")
        .join("packaging");
    for name in ["nixos-module.nix", "home-module.nix"] {
        let path = packaging.join(name);
        let text =
            fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        assert!(
            text.contains("services.hub-console"),
            "{name} must declare the services.hub-console module"
        );
        assert!(!text.contains("kudo"), "{name} must not reference kudo");
    }
}

#[test]
fn flake_exports_hub_console_modules_and_extra_src() {
    let flake = fs::read_to_string(repo_root().join("flake.nix")).expect("read flake.nix");
    assert!(
        flake.contains("nixosModules.hub-console"),
        "flake.nix must export nixosModules.hub-console"
    );
    assert!(
        flake.contains("homeModules.hub-console"),
        "flake.nix must export homeModules.hub-console"
    );
    assert!(
        flake.contains("crates/hub-console/packaging"),
        "flake.nix must include crates/hub-console/packaging in rust.extraSrc"
    );
}
