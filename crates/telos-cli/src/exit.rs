//! Exit statuses. `check` keeps those of the TypeScript `telos-check`
//! (`src/check/cli.ts`); `run` reuses them for load refusals and adds its own for
//! what happens after the program is loaded.

/// How a `telos` invocation ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Exit {
    /// Every file verified, or the entry returned a value that is not `Err`.
    Ok,
    /// A file was rejected (syntax or type error) or could not be read.
    Rejected,
    /// Nothing was rejected, but the checker did not establish some part of a program
    /// (`check` without `--allow-incomplete`, and every such `run`).
    Incomplete,
    /// The entry ran to completion and returned `Err(e)` (an expected error, §8).
    ErrValue,
    /// A defect ended the run (§8: a located runtime diagnostic).
    Defect,
    /// The host's answers ended (standard input reached its end) while the entry
    /// waited on a request, so `run` cancelled the execution.
    Cancelled,
    /// Bad command line: unknown command or flag, a malformed argument, no such entry,
    /// or arguments that do not fit the entry's parameters (`EX_USAGE`).
    Usage,
    /// This implementation cannot run the program or entry yet: an unimplemented
    /// construct, or a signature whose requirement row is not established
    /// (`EX_UNAVAILABLE`).
    Unsupported,
    /// The runtime refused a program the checker admitted: a bug in `telos`
    /// (`EX_SOFTWARE`).
    Internal,
    /// `bind --check`: the output directory does not hold the bindings `bind` would
    /// write.
    Stale,
    /// `bind`: files in the output directory are in the way; nothing was written
    /// (`EX_CANTCREAT`).
    Conflict,
    /// Writing the output failed (`EX_IOERR`).
    Io,
}

impl Exit {
    /// The process exit status.
    pub(crate) const fn code(self) -> u8 {
        match self {
            Self::Ok => 0,
            Self::Rejected | Self::Stale => 1,
            Self::Incomplete => 2,
            Self::ErrValue => 3,
            Self::Defect => 4,
            Self::Cancelled => 5,
            Self::Usage => 64,
            Self::Unsupported => 69,
            Self::Internal => 70,
            Self::Conflict => 73,
            Self::Io => 74,
        }
    }
}
