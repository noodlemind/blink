use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::time::Instant;

use fs2::FileExt;

pub struct FileLock {
    file: File,
}

impl FileLock {
    pub fn acquire(path: &Path) -> io::Result<Self> {
        let start = Instant::now();
        for _ in 0..16 {
            let file = open_lock_file(path)?;
            file.lock_exclusive()?;
            if lock_matches_path(&file, path)? {
                crate::trace::emit(
                    "lock.acquire",
                    Some(start.elapsed().as_secs_f64() * 1000.0),
                    &path.display().to_string(),
                );
                return Ok(Self { file });
            }
            let _ = file.unlock();
        }
        Err(io::Error::other("failed to stabilize lock file identity"))
    }
}

fn open_lock_file(path: &Path) -> io::Result<File> {
    let make_opts = || {
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_SHARE_READ: u32 = 0x1;
            const FILE_SHARE_WRITE: u32 = 0x2;
            opts.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
        }
        opts
    };

    match make_opts().open(path) {
        Ok(file) => Ok(file),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            make_opts().open(path)
        }
        Err(err) => Err(err),
    }
}

fn lock_matches_path(file: &File, path: &Path) -> io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let held = file.metadata()?;
        match std::fs::symlink_metadata(path) {
            Ok(on_disk) => Ok(!on_disk.file_type().is_symlink()
                && held.dev() == on_disk.dev()
                && held.ino() == on_disk.ino()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(err),
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        const FILE_SHARE_WRITE: u32 = 0x2;
        let held = crate::fs_safe::win_fs::file_info(file)?;
        let on_disk = match OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(path)
        {
            Ok(f) => crate::fs_safe::win_fs::file_info(&f)?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err),
        };
        Ok(
            held.dw_volume_serial_number == on_disk.dw_volume_serial_number
                && held.n_file_index_high == on_disk.n_file_index_high
                && held.n_file_index_low == on_disk.n_file_index_low,
        )
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Ok(path.exists())
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

pub fn with_notebook_lock<F, T>(lock_path: &Path, f: F) -> io::Result<T>
where
    F: FnOnce() -> io::Result<T>,
{
    let _guard = FileLock::acquire(lock_path)?;
    f()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn acquire_reopens_when_lock_file_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join(".blink.lock");

        let first = FileLock::acquire(&lock_path).unwrap();
        std::fs::remove_file(&lock_path).unwrap();
        drop(first);

        let second = FileLock::acquire(&lock_path).unwrap();
        assert!(lock_matches_path(&second.file, &lock_path).unwrap());
    }
}
