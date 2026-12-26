use reviu_core::app::shortcuts::{Key, Surface, resolve};

#[test]
fn bare_keys_resolve_by_surface_and_never_while_editing() {
    for (surface, key, shift, action) in [
        (Surface::Workspace, "1", false, "tab_code"),
        (Surface::Workspace, "2", false, "tab_guide"),
        (Surface::Workspace, "3", false, "tab_files"),
        (Surface::Code, "j", false, "next_file"),
        (Surface::Code, "k", false, "prev_file"),
        (Surface::Code, "n", false, "next_change"),
        (Surface::Code, "p", false, "prev_change"),
        (Surface::Code, "v", false, "toggle_seen"),
        (Surface::Code, "u", false, "next_changed_file"),
        (Surface::Code, "d", false, "toggle_layout"),
        (Surface::CodeTree, "j", false, "next_tree_item"),
        (Surface::CodeTree, "k", false, "prev_tree_item"),
        (Surface::CodeTree, "/", true, "focus_file_search"),
        (Surface::Code, "c", false, "comment_line"),
        (Surface::Code, "J", true, "grow_comment"),
        (Surface::Code, "K", true, "shrink_comment"),
        (Surface::Guide, "j", false, "next_stop"),
        (Surface::Guide, "k", false, "prev_stop"),
        (Surface::Guide, "n", false, "read_and_next"),
        (Surface::Workspace, "C", true, "toggle_comments"),
        (Surface::FileTree, "/", true, "focus_file_search"),
        (Surface::FileTree, "j", false, "next_tree_item"),
        (Surface::FileTree, "k", false, "prev_tree_item"),
        (Surface::FileTree, "/", false, "focus_file_search"),
        (Surface::FileViewer, "j", false, "next_line"),
        (Surface::FileViewer, "k", false, "prev_line"),
        (Surface::FileViewer, " ", false, "page_down"),
        (Surface::FileViewer, " ", true, "page_up"),
        (Surface::Files, "b", false, "blame_line"),
    ] {
        let event = |editing, modified| Key {
            key,
            shift,
            editing,
            modified,
            repeat: false,
        };
        assert_eq!(resolve(surface, event(false, false)), Some(action));
        assert_eq!(resolve(surface, event(true, false)), None);
        assert_eq!(resolve(surface, event(false, true)), None);
    }
    let repeat_j = || Key {
        key: "j",
        repeat: true,
        ..Key::default()
    };
    assert_eq!(resolve(Surface::Code, repeat_j()), Some("next_file"));
    assert_eq!(resolve(Surface::Guide, repeat_j()), None);
    assert_eq!(
        resolve(
            Surface::Guide,
            Key {
                key: "p",
                ..Key::default()
            }
        ),
        None
    );
    assert_eq!(
        resolve(
            Surface::Code,
            Key {
                key: "v",
                shift: true,
                ..Key::default()
            }
        ),
        None
    );
}
