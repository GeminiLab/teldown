use chrono::{TimeZone, Utc};
use std::fs;
use teldown::paths::{plan_output_path, MediaKindForPath};

#[test]
fn builds_user_year_month_directory() {
    let dir = tempfile::tempdir().unwrap();
    let created_at = Utc.with_ymd_and_hms(2026, 7, 5, 10, 0, 0).unwrap();

    let output = plan_output_path(
        dir.path(),
        123456,
        created_at,
        42,
        MediaKindForPath::Video,
        Some("video/mp4"),
        Some("clip.mp4"),
    )
    .unwrap();

    assert_eq!(
        output.dir,
        dir.path().join("123456").join("2026").join("07")
    );
    assert_eq!(output.file_name, "clip.mp4");
    assert_eq!(output.path, output.dir.join("clip.mp4"));
    assert!(output.dir.exists());
}

#[test]
fn keeps_original_filename_when_available() {
    let dir = tempfile::tempdir().unwrap();
    let created_at = Utc.with_ymd_and_hms(2026, 1, 2, 0, 0, 0).unwrap();

    let output = plan_output_path(
        dir.path(),
        1,
        created_at,
        7,
        MediaKindForPath::Document,
        Some("image/png"),
        Some("original.png"),
    )
    .unwrap();

    assert_eq!(output.file_name, "original.png");
}

#[test]
fn generates_fallback_photo_name() {
    let dir = tempfile::tempdir().unwrap();
    let created_at = Utc.with_ymd_and_hms(2026, 7, 5, 0, 0, 0).unwrap();

    let output = plan_output_path(
        dir.path(),
        1,
        created_at,
        42,
        MediaKindForPath::Photo,
        None,
        None,
    )
    .unwrap();

    assert_eq!(output.file_name, "photo_42.jpg");
}

#[test]
fn appends_suffix_when_name_exists() {
    let dir = tempfile::tempdir().unwrap();
    let created_at = Utc.with_ymd_and_hms(2026, 7, 5, 0, 0, 0).unwrap();
    let target_dir = dir.path().join("1").join("2026").join("07");
    fs::create_dir_all(&target_dir).unwrap();
    fs::write(target_dir.join("clip.mp4"), b"old").unwrap();

    let output = plan_output_path(
        dir.path(),
        1,
        created_at,
        42,
        MediaKindForPath::Video,
        Some("video/mp4"),
        Some("clip.mp4"),
    )
    .unwrap();

    assert_eq!(output.file_name, "clip (1).mp4");
}

#[test]
fn sanitizes_path_separators() {
    let dir = tempfile::tempdir().unwrap();
    let created_at = Utc.with_ymd_and_hms(2026, 7, 5, 0, 0, 0).unwrap();

    let output = plan_output_path(
        dir.path(),
        1,
        created_at,
        42,
        MediaKindForPath::Document,
        Some("image/jpeg"),
        Some("../bad/name.jpg"),
    )
    .unwrap();

    assert!(!output.file_name.contains('/'));
    assert!(!output.file_name.contains(".."));
    assert!(output.file_name.ends_with(".jpg"));
}
