//! `rovue pack` / `rovue unpack` move an instance between a directory tree and
//! one model file.
//!
//! The interesting cases are the round trip itself (nothing is lost and the
//! folder holds exactly the file) and the two refusals: a pack folder with
//! content beside the file is already invalid, and either command would either
//! discard that content or write duplicate `Grip-1`/`Grip-2` directories. Both
//! must fail loudly instead.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_rovue")
}

fn run(project: &Path, args: &[&str]) -> Output {
    Command::new(bin())
        .current_dir(project)
        .args(args)
        .output()
        .expect("rovue runs")
}

fn project() -> (TempDir, PathBuf) {
    let temp = TempDir::new().unwrap();
    let root = temp.path().to_path_buf();
    std::fs::create_dir_all(root.join("src/Tool/Grip")).unwrap();
    std::fs::write(
        root.join("rovue.yaml"),
        "root: src\ntree:\n  - src: src\n    target: game\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/Tool/meta.yaml"),
        "ClassName: Part\nProperties:\n  Anchored: true\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/Tool/Grip/meta.yaml"),
        "ClassName: ModuleScript\n",
    )
    .unwrap();
    std::fs::write(root.join("src/Tool/Grip/init.luau"), "return {}\n").unwrap();
    (temp, root)
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    names
}

#[test]
fn pack_and_unpack_round_trip_the_folder() {
    let (_temp, root) = project();
    let target = root.join("src/Tool");

    let packed = run(&root, &["--json", "pack", "src/Tool"]);
    assert!(
        packed.status.success(),
        "pack failed: {}",
        String::from_utf8_lossy(&packed.stderr)
    );
    assert_eq!(names(&target), vec!["pack.rbxm".to_string()]);

    let checked = run(&root, &["--json", "check"]);
    assert!(checked.status.success());
    let report = String::from_utf8_lossy(&checked.stdout);
    assert!(
        report.contains("\"counts\":{\"errors\":0,\"infos\":0,\"warnings\":0}"),
        "a freshly packed project is valid: {report}"
    );

    let unpacked = run(&root, &["--json", "unpack", "src/Tool"]);
    assert!(
        unpacked.status.success(),
        "unpack failed: {}",
        String::from_utf8_lossy(&unpacked.stderr)
    );
    assert_eq!(
        names(&target),
        vec!["Grip".to_string(), "meta.yaml".to_string()]
    );
    assert_eq!(
        names(&target.join("Grip")),
        vec!["init.luau".to_string(), "meta.yaml".to_string()],
        "scripts survive the round trip"
    );
    assert_eq!(
        std::fs::read_to_string(target.join("Grip/init.luau")).unwrap(),
        "return {}\n"
    );
    assert!(std::fs::read_to_string(target.join("meta.yaml"))
        .unwrap()
        .contains("Anchored: true"));
}

#[test]
fn unpack_refuses_a_folder_with_content_beside_the_pack() {
    let (_temp, root) = project();
    let target = root.join("src/Tool");
    assert!(run(&root, &["--json", "pack", "src/Tool"]).status.success());
    std::fs::write(target.join("notes.txt"), "newer than the file").unwrap();

    let unpacked = run(&root, &["--json", "unpack", "src/Tool"]);
    assert!(
        !unpacked.status.success(),
        "a stray entry must not turn one instance into Grip-1/Grip-2"
    );
    let message = String::from_utf8_lossy(&unpacked.stderr);
    assert!(message.contains("notes.txt"), "got: {message}");
    assert_eq!(
        names(&target),
        vec!["notes.txt".to_string(), "pack.rbxm".to_string()],
        "nothing is written when unpack refuses"
    );
}

#[test]
fn pack_refuses_to_discard_content_beside_an_existing_pack() {
    let (_temp, root) = project();
    let target = root.join("src/Tool");
    assert!(run(&root, &["--json", "pack", "src/Tool"]).status.success());
    std::fs::write(target.join("notes.txt"), "keep me").unwrap();

    let repacked = run(&root, &["--json", "pack", "src/Tool"]);
    assert!(
        !repacked.status.success(),
        "pack cannot know whether the stray file is newer than the pack"
    );
    let message = String::from_utf8_lossy(&repacked.stderr);
    assert!(message.contains("notes.txt"), "got: {message}");
    assert_eq!(
        std::fs::read_to_string(target.join("notes.txt")).unwrap(),
        "keep me"
    );
}
