use std::fs;
use std::path::{Path, PathBuf};

use reviu_core::domain::config::Config;
use reviu_core::ports::ConfigStore;
use reviu_store::FileConfigStore;
use tempfile::tempdir;

#[test]
fn no_file_is_default_and_only_a_write_creates_the_directory() {
    let dir = tempdir().unwrap();
    let config_dir = dir.path().join(".reviu");
    let file = config_dir.join("config.toml");
    let store = FileConfigStore::new(file.clone());
    assert_eq!(store.load().unwrap(), Config::default());
    store.remove_project(Path::new("/absent")).unwrap();
    assert!(!config_dir.exists());

    store.add_project(Path::new("/first")).unwrap();
    assert!(file.is_file());
    assert_eq!(store.load().unwrap().projects, [PathBuf::from("/first")]);
    store.remove_project(Path::new("/first")).unwrap();
    let config = store.load().unwrap();
    assert!(config.has_projects_key);
    assert!(config.projects.is_empty());
}

#[test]
fn append_and_remove_keep_comments_order_and_unrelated_config_bytes() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("config.toml");
    let store = FileConfigStore::new(file.clone());
    let before = "# My projects\r\nprojects  = [\r\n\t'/work/a/', # first\r\n]\r\n\r\n[other]\r\nkey = 'literal' # untouched\r\n";
    fs::write(&file, before).unwrap();
    store.add_project(Path::new("/work/a")).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), before);

    store.add_project(Path::new("/work/b")).unwrap();
    let expected = before.replace(" # first\r\n]", " # first\r\n\t\"/work/b\",\r\n]");
    assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    store.remove_project(Path::new("/work/b/")).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
}

#[test]
fn config_expands_home_in_path_arrays_and_reads_the_app_names() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("config.toml");
    fs::write(&file, "projects = ['~/code/a']\nroots = ['~', '/project-root']\neditor = 'Zed'\nterminal = 'Ghostty'\nunknown = 42\n").unwrap();
    let home = PathBuf::from(std::env::var_os("HOME").expect("home for this test process"));
    let config = FileConfigStore::new(file).load().unwrap();
    assert_eq!(config.projects, [home.join("code/a")]);
    assert_eq!(config.roots, [home, PathBuf::from("/project-root")]);
    assert_eq!(config.editor.as_deref(), Some("Zed"));
    assert_eq!(config.terminal.as_deref(), Some("Ghostty"));
    assert!(config.has_projects_key);
}

#[test]
fn discovery_lists_only_direct_repositories_sorted_by_name() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(root.join("z-jj/.jj")).unwrap();
    fs::create_dir_all(root.join("a-git")).unwrap();
    fs::write(root.join("a-git/.git"), "gitdir: /some/place").unwrap();
    fs::create_dir_all(root.join("empty/nested/.git")).unwrap();
    fs::write(root.join("ordinary-file"), "").unwrap();
    let store = FileConfigStore::new(dir.path().join("config.toml"));
    assert_eq!(
        store
            .discover(&[dir.path().join("missing"), root.clone()])
            .unwrap(),
        [root.join("a-git"), root.join("z-jj")]
    );
}

#[test]
fn a_new_projects_key_is_top_level_and_keeps_unrelated_tables_unchanged() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("config.toml");
    let before = "editor = 'Zed'\n\n# Table comment\n[unrelated]\n  key = 123 # keep\n";
    fs::write(&file, before).unwrap();
    let store = FileConfigStore::new(file.clone());
    store.add_project(Path::new("/new")).unwrap();
    assert_eq!(store.load().unwrap().projects, [PathBuf::from("/new")]);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        before.replace(
            "editor = 'Zed'\n",
            "editor = 'Zed'\nprojects = [\"/new\"]\n"
        )
    );
}
