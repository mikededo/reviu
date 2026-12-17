use serde::{Deserialize, Serialize};

use crate::domain::theme::{CustomTheme, ThemeId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DiffLayout {
    #[default]
    Unified,
    Split,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub theme: ThemeChoice,
    pub layout: DiffLayout,
    pub compact_headers: bool,
    pub hide_generated: bool,
    pub hide_lockfiles: bool,
    pub hide_empty: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub themes: Vec<CustomTheme>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark_theme: Option<ThemeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_theme: Option<ThemeId>,
}

const LOCKFILE_PATTERNS: &[&str] = &[
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
    "deno.lock",
    "Cargo.lock",
    "Gemfile.lock",
    "poetry.lock",
    "Pipfile.lock",
    "uv.lock",
    "pdm.lock",
    "composer.lock",
    "go.sum",
    "mix.lock",
    "pubspec.lock",
    "Podfile.lock",
    "Package.resolved",
    "packages.lock.json",
    "flake.lock",
    "gradle.lockfile",
];

const GENERATED_PATTERNS: &[&str] = &[
    "*.generated.*",
    "*.gen.*",
    "*.g.dart",
    "*.freezed.dart",
    "*.pb.go",
    "*.pb.*",
    "*_pb2.py",
    "*_pb2_grpc.py",
    "*.pb.cc",
    "*.pb.h",
    "*.min.js",
    "*.min.css",
    "*.map",
    "*.bundle.js",
    "*.d.ts.map",
    "__generated__/",
    "generated/",
    ".generated/",
    "dist/",
    "build/",
    "out/",
    "*.snap.js",
    "schema.graphql.json",
    "graphql.schema.json",
    "*.tsbuildinfo",
];

impl Settings {
    pub fn hides_file(&self, path: &str) -> bool {
        (self.hide_generated && is_generated_path(path))
            || (self.hide_lockfiles && is_lockfile_path(path))
    }
}

pub fn is_lockfile_path(path: &str) -> bool {
    let name = file_name(path);
    LOCKFILE_PATTERNS.contains(&name)
}

pub fn is_generated_path(path: &str) -> bool {
    let name = file_name(path);
    GENERATED_PATTERNS
        .iter()
        .any(|pattern| match pattern.strip_suffix('/') {
            Some(directory) => path
                .rsplit_once('/')
                .is_some_and(|(parent, _)| parent.split('/').any(|segment| segment == directory)),
            None if pattern.contains('*') => wildcard_match(pattern, name),
            None => name == *pattern,
        })
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern = pattern.as_bytes();
    let text = text.as_bytes();
    let (mut p, mut t) = (0, 0);
    let mut star = None;
    let mut resume = 0;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = Some(p);
            p += 1;
            resume = t;
        } else if let Some(star) = star {
            p = star + 1;
            resume += 1;
            t = resume;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}
