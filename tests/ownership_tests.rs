#![cfg(unix)]

mod common;

use std::fs;
use std::os::unix::fs::MetadataExt;
use teldown::ownership::OutputOwnership;

#[test]
fn sets_requested_file_owner_and_preserves_unspecified_ids() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mp4");
    fs::write(&path, b"media").unwrap();
    let initial = path.metadata().unwrap();
    let requested = common::output_ownership(&path);

    OutputOwnership {
        uid: None,
        gid: requested.gid,
    }
    .apply(&path)
    .unwrap();
    let metadata = path.metadata().unwrap();
    assert_eq!(metadata.uid(), initial.uid());
    assert_eq!(metadata.gid(), requested.gid.unwrap());

    OutputOwnership {
        uid: requested.uid,
        gid: None,
    }
    .apply(&path)
    .unwrap();
    let metadata = path.metadata().unwrap();
    assert_eq!(metadata.uid(), requested.uid.unwrap());
    assert_eq!(metadata.gid(), requested.gid.unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"media");
}

#[test]
fn owns_new_directories_and_leaves_existing_directories_alone() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().metadata().unwrap();
    let requested = common::output_ownership(dir.path());
    let month = dir.path().join("downloads/100/2026/12");
    requested.create_dir_all(&month).unwrap();
    for relative in [
        "downloads",
        "downloads/100",
        "downloads/100/2026",
        "downloads/100/2026/12",
    ] {
        let metadata = dir.path().join(relative).metadata().unwrap();
        assert_eq!(metadata.uid(), requested.uid.unwrap());
        assert_eq!(metadata.gid(), requested.gid.unwrap());
    }
    requested.create_dir_all(dir.path()).unwrap();
    let existing = dir.path().metadata().unwrap();
    assert_eq!(existing.uid(), original.uid());
    assert_eq!(existing.gid(), original.gid());
}

#[test]
fn reports_ownership_errors_but_unset_ownership_is_a_noop() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.part");
    OutputOwnership::default().apply(&missing).unwrap();
    let error = common::output_ownership(dir.path())
        .apply(&missing)
        .unwrap_err();
    assert!(error.to_string().contains("ownership"));
}

#[test]
fn failed_directory_ownership_does_not_leave_an_unowned_directory() {
    let dir = tempfile::tempdir().unwrap();
    if dir.path().metadata().unwrap().uid() == 0 {
        return; // root can assign any valid owner; exercised by the non-root test run.
    }
    let path = dir.path().join("downloads");
    let requested = OutputOwnership {
        uid: Some(0),
        gid: None,
    };
    assert!(requested.create_dir_all(&path).is_err());
    assert!(!path.exists());
}
