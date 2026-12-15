use anyhow::Context;
use std::fs;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Copy, Default)]
pub struct OutputOwnership {
    pub uid: Option<u32>,
    pub gid: Option<u32>,
}

impl OutputOwnership {
    pub fn apply(self, path: &Path) -> anyhow::Result<()> {
        if self.uid.is_none() && self.gid.is_none() {
            return Ok(());
        }

        #[cfg(unix)]
        {
            std::os::unix::fs::chown(path, self.uid, self.gid)
                .with_context(|| format!("set output ownership for {}", path.display()))
        }

        #[cfg(not(unix))]
        {
            anyhow::bail!(
                "output UID/GID ownership is only supported on Unix: {}",
                path.display()
            )
        }
    }

    pub fn create_dir_all(self, path: &Path) -> anyhow::Result<()> {
        if self.uid.is_none() && self.gid.is_none() {
            return fs::create_dir_all(path)
                .with_context(|| format!("create output dir {}", path.display()));
        }
        if path.as_os_str().is_empty() || path.is_dir() {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            self.create_dir_all(parent)?;
        }
        match fs::create_dir(path) {
            Ok(()) => {
                if let Err(error) = self.apply(path) {
                    // Keep a later retry from accepting a directory whose chown failed.
                    let _ = fs::remove_dir(path);
                    return Err(error);
                }
            }
            // Another worker may have created this directory in the meantime.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => {}
            Err(error) => {
                return Err(error).with_context(|| format!("create output dir {}", path.display()));
            }
        }
        Ok(())
    }
}
