/*
 * TarFs - A simple read-only filesystem for accessing files in a tar archive.
 *
 * Author: Fabian Ruhland, Heinrich Heine University Duesseldorf, 2026-01-14
 * License: GPLv3
 */

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::min;
use tar_no_std::{ArchiveEntry, TarArchiveRef};
use usrlib::once::Once;
use usrlib::spinlock::Spinlock;
use crate::thread::scheduler::scheduler;

/// Global TarFs filesystem instance.
/// This instance is initialized once during kernel startup with a tar archive reference.
/// After initialization, it can be accessed via the `filesystem()` function.
static FILESYSTEM: Once<TarFs> = Once::new();

/// cached  filelist of initrd
static FILE_LIST: Once<Vec<(String, usize)>> = Once::new();

/// Initialize the global TarFs filesystem with the given tar archive reference.
/// This function should be called once during kernel startup.
/// After calling this function, the filesystem can be accessed via the `filesystem()` function.
pub fn init_filesystem(archive: TarArchiveRef<'static>) {
    FILESYSTEM.init(|| TarFs::new(archive));
}

/// Get a reference to the global TarFs filesystem instance.
/// This function panics if the filesystem has not been initialized yet.
pub fn filesystem() -> &'static TarFs {
    FILESYSTEM.get().expect("Filesystem not initialized")
}

/// A simple read-only filesystem that provides access to files stored in a tar archive.
/// It allows opening files by path, reading data, seeking within files, and getting file sizes.
pub struct TarFs {
    /// The tar archive reference used to read files from.
    archive: TarArchiveRef<'static>,
    /// Maps of open file handles for each process.
    open_handles: Spinlock<BTreeMap<usize, BTreeMap<FileHandle, OpenFile>>>,
    /// The map of next available file handle IDs for each process.
    next_handles: Spinlock<BTreeMap<usize, usize>>,
}

#[derive(Copy, Clone, PartialOrd, PartialEq, Ord, Eq, Debug)]
/// A handle representing an open file in the TarFs filesystem.
/// The filesystem returns such handles when files are opened, and they are used to access the opened files for reading.
/// This works similarly to file descriptors in Unix-like operating systems.
pub struct FileHandle(usize);

#[derive(Debug)]
/// Possible errors that can occur when interacting with the TarFs filesystem.
pub enum FsError {
    /// The specified file was not found in the archive.
    FileNotFound,
    /// The provided file handle is invalid (e.g. not opened or already closed).
    InvalidHandle,
    /// The file has reached the end and no more data can be read.
    EndOfFile
}

/// Modes for seeking within a file, specifying the reference point for the offset.
pub enum SeekMode {
    /// Seek from the beginning of the file.
    Start,
    /// Seek from the current position in the file.
    Current,
    /// Seek from the end of the file.
    End
}

/// An open file in the TarFs filesystem, containing the archive entry and the current read position.
struct OpenFile {
    /// The entry in the tar archive representing the file.
    /// This contains the file data and metadata.
    data: ArchiveEntry<'static>,
    /// The current read position within the file data.
    /// This is updated as data is read from the file and can be modified via seeking.
    position: usize,
}

impl TarFs {
    /// Create a new TarFs filesystem instance with the given tar archive reference.
    pub const fn new(archive: TarArchiveRef<'static>) -> Self {
        TarFs {
            archive,
            open_handles: Spinlock::new(BTreeMap::new()),
            next_handles: Spinlock::new(BTreeMap::new()),
        }
    }

    /// Generate the next unique file handle ID for the current process.
    /// This function is called internally when a new file handle is created.
    fn next_handle_id(&self) -> usize {
        let pid = scheduler().get_active_pid();
        let mut handles = self.next_handles.lock();

        match handles.get(&pid) {
            Some(&handle) => {
                handles.insert(pid, handle + 1);
                handle
            }
            None => {
                handles.insert(pid, 1);
                0
            }
        }
    }

    /// Remove the process from the map of open handles and next available handle IDs.
    /// This should be called when the process is terminated to free up resources.
    pub fn remove_process(&self, pid: usize) {
        self.open_handles.lock().remove(&pid);
        self.next_handles.lock().remove(&pid);
    }

    /// Open a file by its path in the TarFs filesystem.
    /// If the file is found, a `FileHandle` is returned for accessing the opened file.
    /// If the file is not found, an `FsError::FileNotFound` error is returned.
    pub fn open(&self, mut path: &str) -> Result<FileHandle, FsError> {
        // Paths in tar archives do not start with a leading slash, so we remove it if present.
        if path.starts_with('/') {
            path = &path[1..];
        }

        // Find the entry in the archive matching the given path.
        for entry in self.archive.entries() {
            if let Ok(name) = entry.filename().as_str() {
                let stripped = name.strip_prefix("./").unwrap_or(name);
                if stripped == path {
                    let pid = scheduler().get_active_pid();
                    let handle = FileHandle(self.next_handle_id());
                    let open_file = OpenFile { data: entry, position: 0 };
                    let mut open_handles = self.open_handles.lock();
                    open_handles.entry(pid).or_insert_with(BTreeMap::new).insert(handle, open_file);
                    return Ok(handle);
                }
            }
        }

        Err(FsError::FileNotFound)
    }

    /// Read data from an opened file into the provided buffer.
    /// The function reads up to `buffer.len()` bytes from the file starting at the current position.
    /// If the end of the file is reached, only the available bytes are read.
    /// The actual number of bytes read is returned.
    /// If the file is already at the end at the start of the read operation, an `FsError::EndOfFile` error is returned.
    /// If the provided file handle is invalid, an `FsError::InvalidHandle` error is returned.
    pub fn read(&self, handle: FileHandle, buffer: &mut [u8]) -> Result<usize, FsError> {
        let pid = scheduler().get_active_pid();
        let mut open_handles = self.open_handles.lock();
        let handles = open_handles.entry(pid).or_insert_with(BTreeMap::new);
        let open_file = handles.get_mut(&handle).ok_or(FsError::InvalidHandle)?;

        let file_data = open_file.data.data();
        let file_size = file_data.len();

        if open_file.position >= file_size {
            return Err(FsError::EndOfFile);
        }

        let available = file_size - open_file.position;
        let to_read = min(buffer.len(), available);

        buffer[..to_read].copy_from_slice(&file_data[open_file.position..open_file.position + to_read]);
        open_file.position += to_read;

        Ok(to_read)
    }

    /// Seek to a new position within an opened file.
    /// The new position is calculated based on the provided offset and seek mode.
    /// Negative offsets are allowed. The resulting position is clamped to the valid range of the file (0 to file size).
    /// The function returns the new position within the file after seeking.
    /// If the provided file handle is invalid, an `FsError::InvalidHandle` error is returned.
    pub fn seek(&self, handle: FileHandle, offset: isize, mode: SeekMode) -> Result<usize, FsError> {
        let pid = scheduler().get_active_pid();
        let mut open_handles = self.open_handles.lock();
        let handles = open_handles.entry(pid).or_insert_with(BTreeMap::new);
        let open_file = handles.get_mut(&handle).ok_or(FsError::InvalidHandle)?;

        let file_size = open_file.data.data().len();

        let new_pos = match mode {
            SeekMode::Start => offset as isize,
            SeekMode::Current => open_file.position as isize + offset,
            SeekMode::End => file_size as isize + offset,
        };

        let new_pos = new_pos.clamp(0, file_size as isize) as usize;
        open_file.position = new_pos;

        Ok(new_pos)
    }

    /// Get the size of an opened file in bytes.
    /// If the provided file handle is invalid, an `FsError::InvalidHandle` error is returned.
    pub fn size(&self, handle: FileHandle) -> Result<usize, FsError> {
        let pid = scheduler().get_active_pid();
        let mut open_handles = self.open_handles.lock();
        let handles = open_handles.entry(pid).or_insert_with(BTreeMap::new);
        let open_file = handles.get(&handle).ok_or(FsError::InvalidHandle)?;
        Ok(open_file.data.data().len())
    }

    /// Close an opened file and invalidate its handle.
    /// If the provided file handle is invalid, an `FsError::InvalidHandle` error is returned.
    pub fn close(&self, handle: FileHandle) -> Result<(), FsError> {
        let pid = scheduler().get_active_pid();
        let mut open_handles = self.open_handles.lock();
        open_handles.entry(pid).or_insert_with(BTreeMap::new).remove(&handle).ok_or(FsError::InvalidHandle)?;
        Ok(())
    }

    /// list all files in initrd.
    pub fn list_files(&self) -> &'static [(String, usize)] {
        FILE_LIST.init(|| {
            let mut files = Vec::new();

            for entry in self.archive.entries() {
                if let Ok(name) = entry.filename().as_str() {
                    let stripped = name.strip_prefix("./").unwrap_or(name);
                    files.push((String::from(stripped), entry.data().len()));
                }
            }

            files
        })
    }
}
