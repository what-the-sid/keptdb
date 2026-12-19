//! Notes linked to files: a changed or missing file marks the note, and
//! only the passages that concern that file.

use keptdb_core::{detect_paths, FileState, Stale, Store};
use std::path::PathBuf;

struct Project(PathBuf);
impl Project {
    fn new(name: &str) -> Project {
        let dir = std::env::temp_dir().join(format!("keptdb-links-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/middleware")).unwrap();
        let project = Project(dir);
        project.write("src/export.ts", "export const limit = 50000");
        project.write("src/middleware/auth.ts", "export const auth = 1");
        project.write("src/queue.ts", "export const queue = 'postgres'");
        project.write("Cargo.toml", "[package]");
        project
    }
    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.0.join(path), text).unwrap();
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const NOTE: &str = "Auth lives in src/middleware/auth.ts because of the edge runtime.\n\nThe export in `src/export.ts:12` times out above 50,000 rows.\n\nNothing about files here.";

fn changed(path: &str) -> Stale {
    Stale { path: path.into(), state: FileState::Changed }
}

#[test]
fn paths_in_a_text_are_found_only_when_they_are_files_inside_the_project() {
    let p = Project::new("detect");
    let text = "See src/export.ts:12, `src/middleware/auth.ts`, (Cargo.toml). And ./src/queue.ts! Twice: src/export.ts. \
                Not these: ../outside.ts /etc/hosts https://example.com/src/export.ts src/missing.ts src version 1.2 e.g. etc.";
    assert_eq!(detect_paths(text, &p.0), ["src/export.ts", "src/middleware/auth.ts", "Cargo.toml", "src/queue.ts"]);
}

#[test]
fn a_changed_or_missing_file_marks_the_note() {
    let p = Project::new("stale");
    let mut store = Store::open_in_memory().unwrap();
    store.store_item("notes/decisions", NOTE).unwrap();
    assert_eq!(store.link_files("notes/decisions", &p.0, &[], NOTE).unwrap(), ["src/middleware/auth.ts", "src/export.ts"]);
    assert!(store.stale_items(&p.0).unwrap().is_empty());

    p.write("src/export.ts", "export const limit = 100000");
    std::fs::remove_file(p.0.join("src/middleware/auth.ts")).unwrap();
    let stale = store.stale_files("notes/decisions", None, &p.0).unwrap();
    assert_eq!(stale, [changed("src/export.ts"), Stale { path: "src/middleware/auth.ts".into(), state: FileState::Missing }]);
    assert_eq!(stale[1].describe(), "src/middleware/auth.ts no longer exists");

    // Each passage answers only for the files it names.
    let passages: Vec<&str> = NOTE.split("\n\n").collect();
    assert_eq!(store.stale_files("notes/decisions", Some(passages[1]), &p.0).unwrap(), [changed("src/export.ts")]);
    assert!(store.stale_files("notes/decisions", Some(passages[2]), &p.0).unwrap().is_empty());

    // Writing the same bytes back is not a change.
    p.write("src/export.ts", "export const limit = 50000");
    assert_eq!(store.stale_files("notes/decisions", Some(passages[1]), &p.0).unwrap(), []);
}

#[test]
fn named_files_hold_for_the_whole_note_and_survive_an_update() {
    let p = Project::new("named");
    let mut store = Store::open_in_memory().unwrap();
    let text = "We tried Redis for the job queue and dropped it.";
    store.store_item("notes/queue", text).unwrap();
    assert_eq!(store.link_files("notes/queue", &p.0, &["./src/queue.ts"], text).unwrap(), ["src/queue.ts"]);
    p.write("src/queue.ts", "export const queue = 'sqs'");
    // The passage does not name the file, and is marked all the same.
    assert_eq!(store.stale_files("notes/queue", Some(text), &p.0).unwrap(), [changed("src/queue.ts")]);

    // Confirming records the file as it is now.
    assert_eq!(store.confirm_files("notes/queue", &p.0).unwrap(), 1);
    assert!(store.stale_items(&p.0).unwrap().is_empty());

    // Storing the note again with no files named keeps the named link, and confirms it.
    p.write("src/queue.ts", "export const queue = 'kafka'");
    assert_eq!(store.link_files("notes/queue", &p.0, &[], "We moved the queue again.").unwrap(), ["src/queue.ts"]);
    assert!(store.stale_items(&p.0).unwrap().is_empty());

    // Forgetting the note forgets its links.
    store.forget_item("notes/queue").unwrap();
    assert!(store.file_links("notes/queue").unwrap().is_empty());
}

#[test]
fn a_path_may_not_leave_the_project_or_be_missing() {
    let p = Project::new("bad");
    let mut store = Store::open_in_memory().unwrap();
    for bad in ["../outside.ts", "/etc/hosts", "src/../../x", "src/missing.ts", ""] {
        assert!(store.check_files(&p.0, &[bad]).is_err(), "{bad}");
        assert!(store.link_files("notes/x", &p.0, &[bad], "").is_err(), "{bad}");
    }
    assert!(store.check_files(&p.0, &["src/export.ts", "Cargo.toml"]).is_ok());
    assert!(store.file_links("notes/x").unwrap().is_empty());
}
