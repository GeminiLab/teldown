use anyhow::Context;
use chrono::{DateTime, Datelike, Utc};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKindForPath {
    Photo,
    Video,
    Document,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputPlan {
    pub dir: PathBuf,
    pub file_name: String,
    pub path: PathBuf,
}

pub fn plan_output_path(
    root: impl AsRef<Path>,
    user_id: i64,
    created_at: DateTime<Utc>,
    task_id: i64,
    media_kind: MediaKindForPath,
    mime_type: Option<&str>,
    original_file_name: Option<&str>,
) -> anyhow::Result<OutputPlan> {
    let dir = root
        .as_ref()
        .join(user_id.to_string())
        .join(format!("{:04}", created_at.year()))
        .join(format!("{:02}", created_at.month()));
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("create output dir {}", dir.display()))?;

    let desired = desired_file_name(task_id, media_kind, mime_type, original_file_name);
    let (file_name, path) = unique_path(&dir, &desired);

    Ok(OutputPlan {
        dir,
        file_name,
        path,
    })
}

pub fn unique_path(dir: impl AsRef<Path>, desired_file_name: &str) -> (String, PathBuf) {
    let dir = dir.as_ref();
    let desired_path = dir.join(desired_file_name);
    if !desired_path.exists() {
        return (desired_file_name.to_string(), desired_path);
    }

    let desired = Path::new(desired_file_name);
    let stem = desired
        .file_stem()
        .and_then(OsStr::to_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("file");
    let ext = desired.extension().and_then(OsStr::to_str);

    for index in 1.. {
        let candidate = match ext {
            Some(ext) if !ext.is_empty() => format!("{stem} ({index}).{ext}"),
            _ => format!("{stem} ({index})"),
        };
        let path = dir.join(&candidate);
        if !path.exists() {
            return (candidate, path);
        }
    }

    unreachable!("unbounded duplicate filename search should always return")
}

fn desired_file_name(
    task_id: i64,
    media_kind: MediaKindForPath,
    mime_type: Option<&str>,
    original_file_name: Option<&str>,
) -> String {
    let sanitized = original_file_name
        .map(sanitize_file_name)
        .filter(|value| !value.is_empty());

    sanitized.unwrap_or_else(|| {
        let prefix = match media_kind {
            MediaKindForPath::Photo => "photo",
            MediaKindForPath::Video => "video",
            MediaKindForPath::Document => "document",
        };
        format!(
            "{prefix}_{task_id}.{}",
            extension_for(mime_type, media_kind)
        )
    })
}

fn sanitize_file_name(value: &str) -> String {
    let sanitized = sanitize_filename::sanitize(value);
    let without_parent = sanitized.replace("..", ".");
    without_parent.trim_matches('.').trim().to_string()
}

fn extension_for(mime_type: Option<&str>, media_kind: MediaKindForPath) -> &'static str {
    match mime_type {
        Some("image/jpeg") | Some("image/jpg") => "jpg",
        Some("image/png") => "png",
        Some("image/gif") => "gif",
        Some("image/webp") => "webp",
        Some("video/mp4") => "mp4",
        Some("video/webm") => "webm",
        Some("video/quicktime") => "mov",
        _ => match media_kind {
            MediaKindForPath::Photo => "jpg",
            MediaKindForPath::Video => "mp4",
            MediaKindForPath::Document => "bin",
        },
    }
}
