//! The router of `build.rs`.
#![allow(clippy::unwrap_used, dead_code)]

#[path = "../build_support/routes.rs"]
mod routes;

use std::path::Path;

use routes::{Group, Node, render, scan};

fn tree(files: &[&str]) -> Result<Group, String> {
    let dir = tempfile::tempdir().unwrap();
    for file in files {
        let path = dir.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    scan(dir.path())
}

fn names(group: &Group) -> Vec<String> {
    let name = |node: &Node| match node {
        Node::Command { name, .. } => name.clone(),
        Node::Group(group) => format!("{}/{}", group.name, names(group).join("+")),
    };
    group.children.iter().map(name).collect()
}

#[test]
fn files_become_commands_in_sorted_order() {
    let files = [
        "_group.rs",
        "status.rs",
        "login.rs",
        "payment_links/_group.rs",
        "payment_links/use.rs",
        "payment_links/a/_group.rs",
        "payment_links/a/b.rs",
        ".DS_Store",
    ];
    let root = tree(&files).unwrap();
    assert_eq!(names(&root), ["login", "payment_links/a/b+use", "status"]);
    let code = render(&root);
    assert!(code.contains(r#"name: "payment-links""#), "{code}");
    assert!(code.contains("pub mod r#use;") && code.contains("root::r#payment_links::r#use::run"), "{code}");
}

#[test]
fn mistakes_are_named() {
    let refused = |files: &[&str]| tree(files).unwrap_err();
    assert!(refused(&["a.rs"]).contains("no _group.rs"));
    assert!(refused(&["_group.rs", "x/a.rs"]).contains("no _group.rs"));
    assert!(refused(&["_group.rs"]).contains("no commands"));
    assert!(refused(&["_group.rs", "x/_group.rs"]).contains("no commands"));
    for bad in ["Login.rs", "log-in.rs", "a__b.rs", "a_.rs", "1a.rs", "mod.rs", "self.rs", "group.rs"] {
        let message = refused(&["_group.rs", bad]);
        assert!(message.contains("snake_case") || message.contains("reserved"), "{bad}: {message}");
    }
    assert!(refused(&["_group.rs", "notes.txt"]).contains("only .rs files"));
    assert!(refused(&["_group.rs", "a.rs", "a/_group.rs", "a/b.rs"]).contains("both a file and a folder"));
}

#[test]
fn paths_are_written_with_forward_slashes() {
    let root = Group {
        name: String::new(),
        group_file: Path::new(r"C:\repo\src\commands\_group.rs").into(),
        children: vec![Node::Command { name: "a".into(), file: Path::new(r"C:\repo\src\commands\a.rs").into() }],
    };
    let code = render(&root);
    assert!(code.contains(r#"#[path = "C:/repo/src/commands/a.rs"]"#), "{code}");
}
