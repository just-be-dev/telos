//! Stable task identities (§9.3, §10.4).

use std::fmt;
use std::str::FromStr;

/// A task's position in the run's task tree: the root task is `0`, the child it forks
/// second is `0.1`, that child's first child `0.1.0`. Paths come from fork order alone,
/// so the same program with the same host inputs gives every task the same path. The
/// rendering and parsing match `telos_journal::TaskPath`, which names the requesting
/// task in a durable operation ID.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TaskPath(Vec<u32>);

impl TaskPath {
    /// The root task, `0`.
    #[must_use]
    pub const fn root() -> Self {
        Self(Vec::new())
    }

    /// The child this task forked `index`-th (from 0).
    #[must_use]
    pub fn child(&self, index: u32) -> Self {
        let mut path = self.0.clone();
        path.push(index);
        Self(path)
    }

    /// The forking task; `None` for the root.
    #[must_use]
    pub fn parent(&self) -> Option<Self> {
        let (_, rest) = self.0.split_last()?;
        Some(Self(rest.to_vec()))
    }

    /// The fork indices from the root down; empty for the root.
    #[must_use]
    pub fn indices(&self) -> &[u32] {
        &self.0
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_render_and_parse_like_journal_ids() {
        let p = TaskPath::root().child(1).child(0);
        assert_eq!(p.to_string(), "0.1.0");
        assert_eq!("0.1.0".parse::<TaskPath>(), Ok(p.clone()));
        assert_eq!(p.parent(), Some(TaskPath::root().child(1)));
        assert_eq!(TaskPath::root().parent(), None);
        assert!("1.0".parse::<TaskPath>().is_err());
        assert!("0.01".parse::<TaskPath>().is_err());
    }
}
