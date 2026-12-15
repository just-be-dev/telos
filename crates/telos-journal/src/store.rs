//! Journal storage: an append-only sequence of records with conditional appends
//! (§10.3: "durable storage with atomic conditional commits").
//!
//! [`MemoryStore`] is for tests and hosts that bring their own persistence;
//! [`FileStore`] (native targets) keeps a journal in one file.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

/// Why a store operation failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// An append named a position other than the end: another writer advanced the
    /// journal (a stale worker is fenced).
    Conflict {
        /// The position the append expected.
        expected: u64,
        /// The journal's actual length.
        found: u64,
    },
    /// Another worker holds the journal.
    Busy(String),
    /// Committed records are damaged somewhere other than an interrupted final append.
    Corrupt(String),
    /// An I/O error; after a failed append the store must be reopened.
    Io(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict { expected, found } => write!(
                f,
                "conditional append at record {expected} refused: the journal has {found} records"
            ),
            Self::Busy(m) | Self::Corrupt(m) | Self::Io(m) => f.write_str(m),
        }
    }
}

/// Append-only record storage.
///
/// Obligations of an implementation: [`Store::append`] returns `Ok` only once the
/// record is durable (it survives process and machine loss to the degree the host
/// promises) and only if `index` equals the current length (a compare-and-append);
/// [`Store::records`] returns exactly the committed records in order, never a torn
/// one.
pub trait Store {
    /// Every committed record, in order.
    ///
    /// # Errors
    ///
    /// The store's.
    fn records(&mut self) -> Result<Vec<Vec<u8>>, StoreError>;

    /// Commit `record` as record number `index` (from 0).
    ///
    /// # Errors
    ///
    /// [`StoreError::Conflict`] if the journal does not have exactly `index` records.
    fn append(&mut self, index: u64, record: &[u8]) -> Result<(), StoreError>;
}

/// An in-memory store. Clones share the same records, so two clones act as two
/// workers on one journal, and a clone kept aside survives a dropped run.
#[derive(Clone, Debug, Default)]
pub struct MemoryStore(Rc<RefCell<Vec<Vec<u8>>>>);

impl MemoryStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many records are committed.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }

    /// Whether nothing is committed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.borrow().is_empty()
    }

    /// Replace record `index` (to test tampered or diverging histories).
    pub fn overwrite(&self, index: usize, record: Vec<u8>) {
        self.0.borrow_mut()[index] = record;
    }

    /// Drop every record from `len` on.
    pub fn truncate(&self, len: usize) {
        self.0.borrow_mut().truncate(len);
    }
}

impl Store for MemoryStore {
    fn records(&mut self) -> Result<Vec<Vec<u8>>, StoreError> {
        Ok(self.0.borrow().clone())
    }

    fn append(&mut self, index: u64, record: &[u8]) -> Result<(), StoreError> {
        let mut records = self.0.borrow_mut();
        let found = records.len() as u64;
        if index != found {
            return Err(StoreError::Conflict { expected: index, found });
        }
        records.push(record.to_vec());
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub use file::FileStore;

#[cfg(not(target_arch = "wasm32"))]
mod file {
    use std::fs::{File, OpenOptions, TryLockError};
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};

    use super::{Store, StoreError};
    use crate::sha256::{hex, sha256};

    const MAGIC: &[u8] = b"TJ1 ";

    /// A journal in one file, one framed record after another:
    ///
    /// ```text
    /// TJ1 <payload length, hex> <SHA-256 of payload, hex>\n<payload>\n
    /// ```
    ///
    /// Opening takes an exclusive OS lock on the file for the store's lifetime, so a
    /// second worker on the same file gets [`StoreError::Busy`]; the OS drops the lock
    /// when the process dies, so a lost worker never blocks recovery. Every append is
    /// written and `fsync`ed (`sync_data`) before it returns. Opening scans every frame:
    /// an incomplete or checksum-failing **final** frame is an interrupted append and is
    /// cut off (and the cut synced); damage before the final frame is
    /// [`StoreError::Corrupt`] and nothing is cut. A failed append poisons the store
    /// until it is reopened, which repairs the tail.
    #[derive(Debug)]
    pub struct FileStore {
        path: PathBuf,
        file: File,
        records: Vec<Vec<u8>>,
        end: u64,
        poisoned: bool,
        repaired: Option<u64>,
    }

    fn io(path: &Path, what: &str, e: &std::io::Error) -> StoreError {
        StoreError::Io(format!("{what} {}: {e}", path.display()))
    }

    impl FileStore {
        /// Open (or create) the journal at `path`, lock it and recover its tail.
        ///
        /// # Errors
        ///
        /// [`StoreError::Busy`] when another store holds it, [`StoreError::Corrupt`]
        /// for damage before the final frame, [`StoreError::Io`] otherwise.
        pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
            let path = path.as_ref().to_path_buf();
            let created = !path.exists();
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .map_err(|e| io(&path, "cannot open journal", &e))?;
            match file.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => {
                    return Err(StoreError::Busy(format!(
                        "journal {} is held by another worker",
                        path.display()
                    )));
                }
                Err(TryLockError::Error(e)) => return Err(io(&path, "cannot lock journal", &e)),
            }
            if created {
                sync_parent(&path)?;
            }
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(|e| io(&path, "cannot read journal", &e))?;
            let (records, end) = scan(&bytes).map_err(|at| {
                StoreError::Corrupt(format!(
                    "journal {} is damaged at byte {at}, before its final record",
                    path.display()
                ))
            })?;
            let mut repaired = None;
            if end < bytes.len() as u64 {
                file.set_len(end).map_err(|e| io(&path, "cannot cut torn tail of", &e))?;
                file.sync_all().map_err(|e| io(&path, "cannot sync", &e))?;
                repaired = Some(bytes.len() as u64 - end);
            }
            Ok(Self { path, file, records, end, poisoned: false, repaired })
        }

        /// How many bytes of an interrupted final append [`FileStore::open`] cut off.
        #[must_use]
        pub const fn repaired(&self) -> Option<u64> {
            self.repaired
        }

        /// The journal's path.
        #[must_use]
        pub fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Store for FileStore {
        fn records(&mut self) -> Result<Vec<Vec<u8>>, StoreError> {
            Ok(self.records.clone())
        }

        fn append(&mut self, index: u64, record: &[u8]) -> Result<(), StoreError> {
            if self.poisoned {
                return Err(StoreError::Io(format!(
                    "journal {} had a failed append; reopen it",
                    self.path.display()
                )));
            }
            let found = self.records.len() as u64;
            if index != found {
                return Err(StoreError::Conflict { expected: index, found });
            }
            let mut frame = Vec::with_capacity(record.len() + 90);
            frame.extend_from_slice(MAGIC);
            frame.extend_from_slice(
                format!("{:x} {}\n", record.len(), hex(&sha256(record))).as_bytes(),
            );
            frame.extend_from_slice(record);
            frame.push(b'\n');
            let written = self
                .file
                .seek(SeekFrom::Start(self.end))
                .and_then(|_| self.file.write_all(&frame))
                .and_then(|()| self.file.sync_data());
            if let Err(e) = written {
                self.poisoned = true;
                return Err(io(&self.path, "cannot append to journal", &e));
            }
            self.end += frame.len() as u64;
            self.records.push(record.to_vec());
            Ok(())
        }
    }

    /// The records of `bytes` and the length of the valid prefix; `Err(offset)` for a
    /// bad frame that is not the last.
    fn scan(bytes: &[u8]) -> Result<(Vec<Vec<u8>>, u64), u64> {
        let mut records = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            match frame(&bytes[at..]) {
                Ok((record, len)) => {
                    records.push(record.to_vec());
                    at += len;
                }
                // Incomplete: the bytes end inside this frame, so it is the torn tail.
                Err(Bad::Incomplete) => break,
                // A complete but bad frame is a torn tail only if nothing follows it.
                Err(Bad::Invalid(Some(len))) if at + len == bytes.len() => break,
                Err(Bad::Invalid(_)) => return Err(at as u64),
            }
        }
        Ok((records, at as u64))
    }

    enum Bad {
        Incomplete,
        /// The frame's full length when its header could be read.
        Invalid(Option<usize>),
    }

    fn frame(bytes: &[u8]) -> Result<(&[u8], usize), Bad> {
        // The header line is at most MAGIC + 16 + 1 + 64 + 1 bytes.
        let Some(nl) = bytes.iter().take(96).position(|&b| b == b'\n') else {
            return Err(if bytes.len() < 96 { Bad::Incomplete } else { Bad::Invalid(None) });
        };
        let header = std::str::from_utf8(&bytes[..nl]).map_err(|_| Bad::Invalid(None))?;
        let fields = header.strip_prefix("TJ1 ").ok_or(Bad::Invalid(None))?;
        let (len, sum) = fields.split_once(' ').ok_or(Bad::Invalid(None))?;
        let len = usize::from_str_radix(len, 16).map_err(|_| Bad::Invalid(None))?;
        let total = nl + 1 + len + 1;
        if bytes.len() < total {
            return Err(Bad::Incomplete);
        }
        let payload = &bytes[nl + 1..nl + 1 + len];
        if bytes[total - 1] != b'\n' || hex(&sha256(payload)) != sum {
            return Err(Bad::Invalid(Some(total)));
        }
        Ok((payload, total))
    }

    fn sync_parent(path: &Path) -> Result<(), StoreError> {
        // Make the new file's directory entry durable (POSIX); not possible on Windows.
        #[cfg(unix)]
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            File::open(dir)
                .and_then(|d| d.sync_all())
                .map_err(|e| io(path, "cannot sync directory of", &e))?;
        }
        #[cfg(not(unix))]
        let _ = path;
        Ok(())
    }
}
