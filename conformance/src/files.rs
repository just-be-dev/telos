//! [`NativeFiles`]: a native host for the `File` capability of `File.open`
//! ([`telos_syntax::library`], audit R11), on real files.
//!
//! The grant is a directory: a request names a path relative to it, and any other
//! path (absolute, or with a `..`, `.` or root component) is `PermissionDenied`
//! without touching the file system. Nothing else is reachable: no ambient file
//! access. Opening never creates a file. Handles are numbered from 1 per host.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

use telos::{Family, HostValue, Int, Request};

/// Real files below one granted directory.
#[derive(Debug)]
pub struct NativeFiles {
    root: PathBuf,
    open: BTreeMap<i64, BufReader<File>>,
    next: i64,
    /// Every request answered, as `Op(args)`, in order.
    pub log: Vec<String>,
}

impl NativeFiles {
    /// A host granting the files below `root`.
    #[must_use]
    pub fn new(root: &Path) -> Self {
        Self { root: root.to_owned(), open: BTreeMap::new(), next: 1, log: Vec::new() }
    }

    /// The handles not closed yet.
    #[must_use]
    pub fn open_handles(&self) -> Vec<i64> {
        self.open.keys().copied().collect()
    }

    /// Perform a `File` request and give its answer.
    ///
    /// # Errors
    ///
    /// A message for a request this host cannot answer: another effect, bad
    /// arguments, an unknown handle, or an I/O failure of a read, write or close (the
    /// caller fails the run as a defect).
    pub fn answer(&mut self, request: &Request) -> Result<HostValue, String> {
        if request.effect != "File" {
            return Err(format!("not a File request: {}.{}", request.effect, request.op));
        }
        let args: Vec<String> = request.args.iter().map(plain).collect();
        self.log.push(format!("{}({})", request.op, args.join(", ")));
        match (request.op.as_str(), request.args.as_slice()) {
            ("Open", [HostValue::String(path)]) => Ok(self.open(path)),
            ("ReadLine", [HostValue::Int(h)]) => {
                let file = self.handle(h)?;
                let mut line = String::new();
                file.read_line(&mut line).map_err(|e| format!("read: {e}"))?;
                let line = line.strip_suffix('\n').unwrap_or(&line);
                Ok(ok(HostValue::String(line.strip_suffix('\r').unwrap_or(line).to_owned())))
            }
            ("ReadAll", [HostValue::Int(h)]) => {
                let file = self.handle(h)?;
                let mut rest = String::new();
                file.read_to_string(&mut rest).map_err(|e| format!("read: {e}"))?;
                Ok(ok(HostValue::String(rest)))
            }
            ("Write", [HostValue::Int(h), HostValue::String(text)]) => {
                let file = self.handle(h)?.get_mut();
                file.write_all(text.as_bytes()).map_err(|e| format!("write: {e}"))?;
                Ok(HostValue::Unit)
            }
            ("Close", [HostValue::Int(h)]) => {
                let key = number(h)?;
                let file =
                    self.open.remove(&key).ok_or_else(|| format!("close: no handle {key}"))?;
                file.into_inner().sync_all().map_err(|e| format!("close: {e}"))?;
                Ok(HostValue::Unit)
            }
            (op, args) => Err(format!("bad File request {op}{args:?}")),
        }
    }

    fn open(&mut self, path: &str) -> HostValue {
        let relative = Path::new(path);
        let granted =
            !path.is_empty() && relative.components().all(|c| matches!(c, Component::Normal(_)));
        if !granted {
            return file_error("PermissionDenied", path);
        }
        match OpenOptions::new().read(true).append(true).open(self.root.join(relative)) {
            Ok(file) => {
                let handle = self.next;
                self.next += 1;
                self.open.insert(handle, BufReader::new(file));
                ok(HostValue::Int(Int::from(handle)))
            }
            Err(e) if e.kind() == ErrorKind::NotFound => file_error("FileNotFound", path),
            Err(_) => file_error("PermissionDenied", path),
        }
    }

    fn handle(&mut self, h: &Int) -> Result<&mut BufReader<File>, String> {
        let key = number(h)?;
        self.open.get_mut(&key).ok_or_else(|| format!("no open handle {key}"))
    }
}

/// `1`, `"text"`, or the debug form of anything else.
fn plain(v: &HostValue) -> String {
    match v {
        HostValue::Int(n) => n.to_string(),
        HostValue::String(s) => format!("{s:?}"),
        other => format!("{other:?}"),
    }
}

fn number(h: &Int) -> Result<i64, String> {
    h.to_string().parse().map_err(|_| format!("bad handle {h}"))
}

fn ok(value: HostValue) -> HostValue {
    HostValue::Variant { family: Family::Result, tag: "Ok".into(), fields: vec![value] }
}

fn file_error(tag: &str, path: &str) -> HostValue {
    let error = HostValue::Variant {
        family: Family::Error,
        tag: tag.into(),
        fields: vec![HostValue::String(path.into())],
    };
    HostValue::Variant { family: Family::Result, tag: "Err".into(), fields: vec![error] }
}

/// A fresh directory below the system temporary directory, removed on drop.
#[derive(Debug)]
pub struct TempDir(PathBuf);

impl TempDir {
    /// Create one named after `label`.
    ///
    /// # Errors
    ///
    /// When the directory cannot be created.
    pub fn new(label: &str) -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("telos-{label}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }

    /// Its path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
