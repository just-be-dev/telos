//! The extension corpus (`conformance/extensions`): acceptance cases for features the
//! reference prototype does not implement, derived from the spec.
//!
//! ```text
//! extensions/
//!   index.json                README bullet -> positive, negative and pending ids
//!   cases/<area>/<name>.json  telos-conformance/1 cases (read with [`corpus`])
//!   pending/<area>/<name>.telos  programs that are not cases yet
//! ```
//!
//! The cases use the core format unchanged. Two conventions differ from the core corpus:
//! a negative case's load failure has `loc: null` and no message, meaning "location not
//! pinned yet" (run with [`LoadLocations::UnpinnedWhenNull`]); and pending programs are
//! listed in the index with what they need, never run and never counted as passing.
//!
//! [`LoadLocations::UnpinnedWhenNull`]: crate::LoadLocations::UnpinnedWhenNull

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::corpus::{CorpusError, LoadedCase};
use crate::format::LoadOutcome;

/// The `format` of `index.json`.
pub const INDEX_FORMAT: &str = "telos-conformance-index/1";

/// The extension corpus shipped in this repository (`conformance/extensions`).
#[must_use]
pub fn default_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("extensions")
}

/// `index.json`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Index {
    /// [`INDEX_FORMAT`].
    pub format: String,
    /// The README section the bullets come from.
    pub readme: ReadmeRef,
    /// Provisional decisions the cases cite (`P1` ...), by key.
    pub provisional: BTreeMap<String, String>,
    /// One entry per README bullet, in README order, then the features added
    /// since (`added`).
    pub bullets: Vec<Bullet>,
}

/// Where the bullets come from: `path` at git revision `rev`, section `section`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReadmeRef {
    /// Git revision.
    pub rev: String,
    /// File.
    pub path: String,
    /// Section heading.
    pub section: String,
}

/// One README bullet: a feature area.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Bullet {
    /// Short id, the `--feature` name (e.g. `control-transfers`).
    pub id: String,
    /// The bullet's text, verbatim; for an added feature, a summary.
    pub readme: String,
    /// Set for a feature added after the README's revision: the commit that
    /// specified it. Such entries follow the README bullets.
    #[serde(default)]
    pub added: Option<String>,
    /// Spec sections behind it.
    pub spec: Vec<String>,
    /// Cases that load and run.
    pub positive: Vec<String>,
    /// Cases whose source a conforming implementation rejects at load.
    pub negative: Vec<String>,
    /// Programs that are not cases yet.
    pub pending: Vec<PendingProgram>,
}

/// A program below `pending/` whose expectation cannot be written yet.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PendingProgram {
    /// Path below `pending/` without `.telos`.
    pub id: String,
    /// What blocks it.
    pub needs: Need,
    /// One line: the missing protocol or decision.
    pub gap: String,
}

/// What a pending program waits for.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum Need {
    /// A host protocol `telos-conformance/1` cannot express yet.
    HostProtocol,
    /// A spec decision.
    SpecDecision,
}

impl Need {
    /// The index spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HostProtocol => "host-protocol",
            Self::SpecDecision => "spec-decision",
        }
    }
}

impl fmt::Display for Need {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which cases of a feature to select.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Polarity {
    /// Positive and negative cases.
    #[default]
    Both,
    /// Only cases that load and run.
    Positive,
    /// Only load rejections.
    Negative,
}

/// The extension corpus on disk: its index and the pending programs found.
#[derive(Clone, Debug)]
pub struct Extensions {
    /// The extension root.
    pub dir: PathBuf,
    /// The decoded index.
    pub index: Index,
    /// Ids of the files below `pending/`, sorted.
    pub pending_files: Vec<String>,
}

/// A selection of the extension corpus.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// Case ids to run.
    pub cases: BTreeSet<String>,
    /// Pending programs of the selected features, with their bullet id.
    pub pending: Vec<(String, PendingProgram)>,
}

impl Extensions {
    /// Read `dir/index.json` and list `dir/pending`.
    ///
    /// # Errors
    ///
    /// When the index cannot be read or decoded, or a directory cannot be listed.
    pub fn open(dir: &Path) -> Result<Self, CorpusError> {
        let path = dir.join("index.json");
        let text = fs::read_to_string(&path)
            .map_err(|error| CorpusError::Io { path: path.clone(), error })?;
        let index: Index = serde_json::from_str(&text)
            .map_err(|e| CorpusError::Extensions { problems: vec![format!("index.json: {e}")] })?;
        let mut pending_files = Vec::new();
        let pending_dir = dir.join("pending");
        if pending_dir.is_dir() {
            list_telos(&pending_dir, &pending_dir, &mut pending_files)?;
        }
        pending_files.sort();
        Ok(Self { dir: dir.to_owned(), index, pending_files })
    }

    /// The case directory, `dir/cases`.
    #[must_use]
    pub fn cases_dir(&self) -> PathBuf {
        self.dir.join("cases")
    }

    /// Feature ids in index order.
    pub fn features(&self) -> impl Iterator<Item = &str> {
        self.index.bullets.iter().map(|b| b.id.as_str())
    }

    /// The bullet a case or pending id is listed under.
    #[must_use]
    pub fn feature_of(&self, id: &str) -> Option<&str> {
        self.index.bullets.iter().find_map(|b| {
            let listed = b.positive.iter().chain(&b.negative).any(|c| c == id)
                || b.pending.iter().any(|p| p.id == id);
            listed.then_some(b.id.as_str())
        })
    }

    /// Problems with the index against every case of the corpus (`cases` must be all of
    /// them, not a selection) and the pending files. Empty when consistent.
    #[must_use]
    pub fn validate(&self, cases: &[LoadedCase]) -> Vec<String> {
        let mut out = Vec::new();
        if self.index.format != INDEX_FORMAT {
            out.push(format!("index.json: format must be {INDEX_FORMAT}"));
        }
        let loads: BTreeMap<&str, &LoadedCase> = cases.iter().map(|c| (c.id.as_str(), c)).collect();
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        let mut features = BTreeSet::new();
        for b in &self.index.bullets {
            if !features.insert(b.id.as_str()) {
                out.push(format!("index: feature {} appears twice", b.id));
            }
            let mut claim = |id: &str, out: &mut Vec<String>| {
                if let Some(prior) = seen.insert(id.to_owned(), b.id.clone()) {
                    out.push(format!("index: {id} listed under {prior} and {}", b.id));
                }
            };
            if b.positive.len() + b.negative.len() + b.pending.len() == 0 {
                out.push(format!("index: feature {} has no cases", b.id));
            }
            if b.positive.len() + b.negative.len() > 0
                && (b.positive.is_empty() || b.negative.is_empty())
            {
                out.push(format!("index: feature {} needs positive and negative cases", b.id));
            }
            for id in &b.positive {
                claim(id, &mut out);
                match loads.get(id.as_str()) {
                    None => out.push(format!("index: no case {id}")),
                    Some(c) if c.case.load != LoadOutcome::Ok => {
                        out.push(format!(
                            "index: {id} is listed positive but expects a load failure"
                        ));
                    }
                    Some(c) if c.case.runs.is_empty() => {
                        out.push(format!("{id}: a positive case needs at least one run"));
                    }
                    Some(_) => {}
                }
            }
            for id in &b.negative {
                claim(id, &mut out);
                match loads.get(id.as_str()).map(|c| (&c.case.load, c.case.runs.len())) {
                    None => out.push(format!("index: no case {id}")),
                    Some((LoadOutcome::Ok, _)) => {
                        out.push(format!("index: {id} is listed negative but expects to load"));
                    }
                    Some((LoadOutcome::Failure(f), runs)) => {
                        if f.loc.is_some() || f.message.is_some() {
                            out.push(format!(
                                "{id}: extension load failures leave loc null and message out"
                            ));
                        }
                        if runs > 0 {
                            out.push(format!("{id}: a load rejection has no runs"));
                        }
                    }
                }
            }
            for p in &b.pending {
                claim(&p.id, &mut out);
                if self.pending_files.binary_search(&p.id).is_err() {
                    out.push(format!("index: missing pending/{}.telos", p.id));
                }
            }
        }
        for id in
            cases.iter().map(|c| c.id.as_str()).chain(self.pending_files.iter().map(String::as_str))
        {
            if !seen.contains_key(id) {
                out.push(format!("index: {id} is not listed under any feature"));
            }
        }
        out
    }

    /// The cases and pending programs of `features` (all when empty) with `polarity`.
    ///
    /// # Errors
    ///
    /// Names an unknown feature.
    pub fn select(&self, features: &[String], polarity: Polarity) -> Result<Selection, String> {
        for f in features {
            if !self.index.bullets.iter().any(|b| &b.id == f) {
                let known = self.features().collect::<Vec<_>>().join(", ");
                return Err(format!("unknown feature {f} (known: {known})"));
            }
        }
        let mut sel = Selection::default();
        for b in
            self.index.bullets.iter().filter(|b| features.is_empty() || features.contains(&b.id))
        {
            if polarity != Polarity::Negative {
                sel.cases.extend(b.positive.iter().cloned());
            }
            if polarity != Polarity::Positive {
                sel.cases.extend(b.negative.iter().cloned());
            }
            sel.pending.extend(b.pending.iter().map(|p| (b.id.clone(), p.clone())));
        }
        Ok(sel)
    }
}

fn list_telos(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), CorpusError> {
    let io_err = |error| CorpusError::Io { path: dir.to_owned(), error };
    for entry in fs::read_dir(dir).map_err(io_err)? {
        let path = entry.map_err(io_err)?.path();
        if path.is_dir() {
            list_telos(root, &path, out)?;
        } else if path.extension().is_some_and(|e| e == "telos") {
            let rel = path.strip_prefix(root).unwrap_or(&path).with_extension("");
            let id = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>();
            out.push(id.join("/"));
        }
    }
    Ok(())
}
