#[cfg(unix)]
pub fn output_ownership(path: &std::path::Path) -> teldown::ownership::OutputOwnership {
    use std::os::unix::fs::MetadataExt;
    let metadata = path.metadata().unwrap();
    if metadata.uid() == 0 {
        return teldown::ownership::OutputOwnership {
            uid: Some(1001),
            gid: Some(1002),
        };
    }
    // A supplementary group lets an unprivileged test exercise an actual change.
    let groups = std::process::Command::new("id").arg("-G").output().unwrap();
    assert!(groups.status.success());
    let gid = String::from_utf8(groups.stdout)
        .unwrap()
        .split_whitespace()
        .map(|value| value.parse::<u32>().unwrap())
        .find(|gid| *gid != metadata.gid())
        .unwrap_or(metadata.gid());
    teldown::ownership::OutputOwnership {
        uid: Some(metadata.uid()),
        gid: Some(gid),
    }
}
