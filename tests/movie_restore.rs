//! Raw movie restoration through the shipped CLI (DESIGN §10). Use only
//! checked-in media and an empty search path, including for verification.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn media(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/media")
        .join(name)
}

fn copy(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tagform-restore-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    fs::copy(media(name), &path).unwrap();
    path
}

fn run(args: &[&str], source: &str, target: &Path, expected: i32) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_tagform"))
        .env("PATH", "/nonexistent")
        .args(args)
        .arg("--")
        .arg(media(source))
        .arg(target)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(expected), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn restore_mp4_table_and_packet_independently() {
    let dst = copy("changed.mp4");
    let src = "fields.mp4";
    let before = fs::read(media(src)).unwrap();
    let remaining = run(
        &["restore", "--group", "/moov[0]/udta[0]/meta[0]"],
        src,
        &dst,
        1,
    );
    assert!(remaining.contains("/uuid[0]"));
    assert!(!remaining.contains("/meta[0]/"));
    assert!(run(&["restore"], src, &dst, 0).contains("Metadata bytes match"));
    run(&["diff"], src, &dst, 0);
    let restored = fs::read(&dst).unwrap();
    assert!(run(&["restore"], src, &dst, 0).contains("No edits needed"));
    assert_eq!(fs::read(&dst).unwrap(), restored);
    assert_eq!(fs::read(media(src)).unwrap(), before);
    fs::remove_file(dst).unwrap();
}

#[test]
fn restore_mov_text_and_xmp_keeps_copy_only_records_visible() {
    let dst = copy("common.mov");
    let src = "conflict.mov";
    let args = [
        "restore",
        "--group",
        "/moov[0]/udta[0]/%A9nam[0]",
        "--group",
        "/moov[0]/udta[0]/XMP_[0]",
    ];
    let remaining = run(&args, src, &dst, 1);
    assert_eq!(remaining.lines().filter(|s| s.starts_with('/')).count(), 4);
    assert!(remaining.contains("/%A9ART[0]"));
    assert!(!remaining.contains("/%A9nam[0]"));
    assert!(!remaining.contains("/XMP_[0]"));
    assert!(run(&["restore"], src, &dst, 1).contains("No edits needed"));
    fs::remove_file(dst).unwrap();
}

#[test]
fn refused_movie_restores_leave_the_copy_untouched() {
    for name in ["plain.mp4", "fragment-mdta.mp4"] {
        let dst = copy(name);
        let before = fs::read(&dst).unwrap();
        run(&["restore"], "fields.mp4", &dst, 2);
        assert_eq!(fs::read(&dst).unwrap(), before);
        fs::remove_file(dst).unwrap();
    }
}
