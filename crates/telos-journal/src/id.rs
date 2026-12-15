//! Durable identities: runs, task paths, logical operation IDs, digests and the
//! correlation key an external answer carries (§10.3 item 1).
//!
//! These are data, never process-local handles: a [`telos::Token`] stays inside one
//! worker, while an [`OpId`] or a [`Correlation`] can be printed, stored and sent to a
//! provider as an idempotency key, and parsed back on another worker.

use std::fmt;
use std::str::FromStr;

use crate::sha256::hex;

/// A host-chosen run identifier: 1 to 128 ASCII letters, digits, `-`, `_` or `.`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RunId(String);

impl RunId {
    /// A run ID, if `id` is well formed.
    #[must_use]
    pub fn new(id: &str) -> Option<Self> {
        let ok = !id.is_empty()
            && id.len() <= 128
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
        ok.then(|| Self(id.to_owned()))
    }

    /// The ID as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RunId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A task's position in the run's task tree: the root task is `0`, its second child
/// `0.1`. Child identities come from deterministic fork order (§10.4). Until
/// `telos` runs concurrent tasks every operation belongs to the root.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TaskPath(Vec<u32>);

impl TaskPath {
    /// The root task.
    #[must_use]
    pub const fn root() -> Self {
        Self(Vec::new())
    }

    /// The child forked `index`-th (from 0) by this task.
    #[must_use]
    pub fn child(&self, index: u32) -> Self {
        let mut path = self.0.clone();
        path.push(index);
        Self(path)
    }
}

impl fmt::Display for TaskPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("0")?;
        for i in &self.0 {
            write!(f, ".{i}")?;
        }
        Ok(())
    }
}

impl FromStr for TaskPath {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let mut parts = s.split('.');
        if parts.next() != Some("0") {
            return Err(format!("task path {s:?} does not start at the root 0"));
        }
        parts
            .map(|p| match p.parse::<u32>() {
                Ok(n) if n.to_string() == p => Ok(n),
                _ => Err(format!("bad task path {s:?}")),
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }
}

/// The stable logical identity of one host operation: the run, the requesting task
/// and that task's operation sequence number (from 0). Re-execution of the same
/// program with the same history assigns the same IDs; two requests from one source
/// line get two sequence numbers, and a script-level retry is a new request with a
/// new number. Rendered `run/task/seq`, e.g. `order-7/0/2`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OpId {
    /// The run.
    pub run: RunId,
    /// The requesting task.
    pub task: TaskPath,
    /// The task's operation number.
    pub seq: u64,
}

impl fmt::Display for OpId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}/{}", self.run, self.task, self.seq)
    }
}

impl FromStr for OpId {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let mut parts = s.split('/');
        let (Some(run), Some(task), Some(seq), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(format!("operation ID {s:?} is not run/task/seq"));
        };
        let run = RunId::new(run).ok_or_else(|| format!("bad run ID in {s:?}"))?;
        let seq = match seq.parse::<u64>() {
            Ok(n) if n.to_string() == seq => n,
            _ => return Err(format!("bad sequence number in {s:?}")),
        };
        Ok(Self { run, task: task.parse()?, seq })
    }
}

/// A SHA-256 digest (of a canonical request input, or of program source).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Digest(pub [u8; 32]);

impl Digest {
    /// The digest of `bytes`.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        Self(crate::sha256::sha256(bytes))
    }
}

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex(&self.0))
    }
}

impl FromStr for Digest {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        crate::codec::parse_hex32(s).map(Self).ok_or_else(|| format!("bad digest {s:?}"))
    }
}

/// What an external answer must name to complete a pending operation: its ID and the
/// digest of the exact input it answers (§10.1: bind an approval to the run, the
/// pending request and the draft digest). Durable and serializable, unlike a token.
/// Rendered `op_id@digest`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Correlation {
    /// The operation.
    pub op: OpId,
    /// The digest of the request's effect, operation and arguments.
    pub input: Digest,
}

impl fmt::Display for Correlation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.op, self.input)
    }
}

impl FromStr for Correlation {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let (op, input) =
            s.split_once('@').ok_or_else(|| format!("correlation {s:?} is not op@digest"))?;
        Ok(Self { op: op.parse()?, input: input.parse()? })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{Correlation, Digest, OpId, RunId, TaskPath};

    #[test]
    fn ids_render_and_parse_back() {
        let op =
            OpId { run: RunId::new("order-7").unwrap(), task: TaskPath::root().child(2), seq: 3 };
        assert_eq!(op.to_string(), "order-7/0.2/3");
        assert_eq!(op.to_string().parse::<OpId>().unwrap(), op);
        let c = Correlation { op, input: Digest::of(b"x") };
        assert_eq!(c.to_string().parse::<Correlation>().unwrap(), c);
        for bad in ["a/0", "a/1/0", "a/0/01", "a b/0/1", "a/0.x/1", "a/0/1/2"] {
            assert!(bad.parse::<OpId>().is_err(), "{bad}");
        }
        assert!(RunId::new("").is_none());
    }
}
