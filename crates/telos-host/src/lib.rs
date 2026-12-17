//! Runtime support for the Rust host bindings `telos bind --target rust` writes
//! (`docs/telos-bind.md`, "The rust target").
//!
//! Generated bindings depend on this crate alone (it re-exports [`telos`]). It holds
//! what every binding shares, so the generated code is only what is particular to
//! one program:
//!
//! - [`Codec`]: exact conversion between typed Rust values and [`HostValue`]s, for
//!   primitives and containers here, and for the program's types in the bindings.
//! - [`load`]: link and check a script, then compare its host contract with the one
//!   the bindings were generated from ([`Error::Incompatible`]).
//! - [`call`] and [`run`]: start an entry, answer its requests through a dispatch
//!   function, and when a request cannot be answered, cancel the execution there and
//!   run its cleanup ([`Error::Request`], [`Cleanup`]).
//!
//! # The contract check
//!
//! The bindings embed the host contract they were generated from (`CONTRACT`, in
//! canonical JSON). [`load`] derives the loaded program's contract for the same
//! entries and compares the two section by section (`telos_bindgen::compat`, the
//! rules telos-js's TypeScript bindings follow): each entry, effect, type and error
//! as a host depends on it. A stale binding fails with [`Error::Incompatible`],
//! naming every section that differs. The fingerprint (`fnv1a64:...`) is reported
//! alongside for reference only; the check does not rely on it.
//!
//! It is not an authentication or integrity check: a script with the same interface
//! but different behavior passes. Nothing relies on it for safety: every argument and
//! answer is still checked by the runtime against the program's declared types, and
//! every value coming back is decoded by a [`Codec`] that refuses a value of another
//! shape. Load scripts you trust, as with any embedded code.

pub mod codec;
mod error;

pub use codec::{Codec, DecodeError, ErrorValue};
pub use error::{Cleanup, Error, HostFailure, RequestFailure};
pub use telos;
pub use telos::{CallError, Family, HostValue, Int, Program, Request};

use telos::{Cancel, Execution, State, Token};
use telos_contract::Origins;
use telos_core::Source;
use telos_modules::{MemoryHost, load_graph};

/// The result of a handler: the answer, or why the host cannot give one.
pub type HostResult<T> = Result<T, HostFailure>;

/// Load the program whose entry module is `module` from `sources` (module id and
/// text: `checkers`, `ledger`, `geometry/shapes`; `std/...` modules are bundled),
/// through the checker gate, and check that the host contract of `entries` is
/// `contract` (the canonical document the bindings embed), section by section.
///
/// # Errors
///
/// [`Error::Load`] when the script does not load or is not verified;
/// [`Error::Incompatible`] when its contract differs from the bound one.
pub fn load(
    module: &str,
    sources: &[(&str, &str)],
    entries: &[&str],
    contract: &str,
) -> Result<Program, Error> {
    let (program, origins) = link(module, sources)?;
    let names: Vec<String> = entries.iter().map(|e| (*e).to_owned()).collect();
    let incompatible = |found: String, differences: Vec<String>| Error::Incompatible {
        expected: fingerprint_of(contract),
        found,
        differences,
    };
    let found = match telos_contract::contract(program.report(), &origins, Some(&names)) {
        Ok(json) => json.encode(),
        Err(telos_contract::ContractError::UnknownEntry(entry)) => {
            return Err(incompatible("none".to_owned(), vec![format!("entry {entry} is gone")]));
        }
        Err(e) => return Err(Error::Load(e.to_string())),
    };
    match telos_bindgen::compat::differences(contract, &found) {
        Ok(differences) if differences.is_empty() => Ok(program),
        Ok(differences) => Err(incompatible(fingerprint_of(&found), differences)),
        Err(why) => Err(incompatible(fingerprint_of(&found), vec![why])),
    }
}

fn fingerprint_of(document: &str) -> String {
    telos_bindgen::Contract::parse(document)
        .map_or_else(|e| format!("unreadable ({e})"), |c| c.fingerprint().to_owned())
}

/// [`load`] without the contract check: the program and the host contract of
/// `entries` as JSON, or why there is none (such as a missing entry).
///
/// # Errors
///
/// [`Error::Load`] when the script does not load or is not verified.
pub fn load_unchecked(
    module: &str,
    sources: &[(&str, &str)],
    entries: &[&str],
) -> Result<(Program, Result<String, String>), Error> {
    let (program, origins) = link(module, sources)?;
    let names: Vec<String> = entries.iter().map(|e| (*e).to_owned()).collect();
    let found = telos_contract::contract(program.report(), &origins, Some(&names))
        .map(|json| json.encode())
        .map_err(|e| e.to_string());
    Ok((program, found))
}

/// The host contract (`docs/host-contract.md`) of `entries` of the program [`load`]
/// would load, every function of the entry module when `None`: the document
/// `telos inspect` prints and `telos bind` generates from.
///
/// # Errors
///
/// [`Error::Load`] when the script does not load or is not verified, or names no
/// such entry.
pub fn contract(
    module: &str,
    sources: &[(&str, &str)],
    entries: Option<&[&str]>,
) -> Result<String, Error> {
    let (program, origins) = link(module, sources)?;
    let names: Option<Vec<String>> = entries.map(|es| es.iter().map(|e| (*e).to_owned()).collect());
    telos_contract::contract(program.report(), &origins, names.as_deref())
        .map(|json| json.encode())
        .map_err(|e| Error::Load(e.to_string()))
}

/// Link the module graph of `module` and load it through the checker gate.
fn link(module: &str, sources: &[(&str, &str)]) -> Result<(Program, Origins), Error> {
    let mut host = MemoryHost::new();
    for (id, text) in sources {
        host.insert(*id, *text);
    }
    let mut linked = load_graph(&mut host, module).map_err(|r| {
        Error::Load(
            r.diagnostics.iter().map(|d| r.sources.render(d)).collect::<Vec<_>>().join("\n"),
        )
    })?;
    let source = match linked.sources.iter().next() {
        Some((_, s)) => s.clone(),
        None => Source::new(module, "").map_err(|e| Error::Load(format!("{e:?}")))?,
    };
    let decls = std::mem::take(&mut linked.program.decls);
    let program =
        Program::from_parsed(&source, telos_syntax::ast::Program { decls }).map_err(|e| {
            Error::Load(e.diagnostic().map_or_else(|| e.to_string(), |d| linked.render(d)))
        })?;
    Ok((program, Origins::linked(&linked)))
}

/// Call `entry`, which requires nothing of the host, with `args`.
///
/// # Errors
///
/// [`Error::Call`] when the runtime refuses the call or a defect ends it.
pub fn call(program: &Program, entry: &str, args: &[HostValue]) -> Result<HostValue, Error> {
    Ok(program.call(entry, args)?)
}

/// Run `entry` with `args`, granting `capabilities`, and answer each request it
/// makes with `dispatch(host, request)` until it returns.
///
/// Requests are answered one at a time, in the order the runtime issues them (after
/// a fork, the first outstanding request first). When `dispatch` fails, or the
/// runtime refuses its answer, the execution is cancelled at that request: it
/// unwinds, its `bracket` releases run, and requests they make go to `dispatch` too
/// ([`Cleanup`]). If `dispatch` panics, the execution is dropped and its releases
/// are skipped.
///
/// # Errors
///
/// [`Error::Call`] when the runtime refuses the start or a defect ends the run;
/// [`Error::Request`] when a request could not be answered.
pub fn run<H: ?Sized>(
    program: &Program,
    entry: &str,
    args: &[HostValue],
    capabilities: &[&str],
    host: &mut H,
    mut dispatch: impl FnMut(&mut H, Request) -> Result<HostValue, RequestFailure>,
) -> Result<HostValue, Error> {
    let mut execution = program.start(entry, args, capabilities)?;
    let mut state = execution.run()?;
    loop {
        let suspension = match state {
            State::Done(value) => return Ok(value),
            State::Cancelled => return Err(Error::Cancelled),
            State::Suspended(s) => s,
        };
        let effect = suspension.request.effect.clone();
        let op = suspension.request.op.clone();
        let failure = match dispatch(host, suspension.request) {
            Ok(answer) => match execution.complete(suspension.token, &answer) {
                Ok(()) => {
                    state = execution.run()?;
                    continue;
                }
                Err(e) => RequestFailure::Refused(Box::new(e)),
            },
            Err(failure) => failure,
        };
        let cleanup = cancel(&mut execution, suspension.token, host, &mut dispatch);
        return Err(Error::Request { effect, op, failure, cleanup });
    }
}

/// Cancel `execution` at `token` and run its cleanup to the end.
fn cancel<H: ?Sized>(
    execution: &mut Execution,
    token: Token,
    host: &mut H,
    dispatch: &mut impl FnMut(&mut H, Request) -> Result<HostValue, RequestFailure>,
) -> Cleanup {
    match execution.begin_cancel(token) {
        Err(e) => return Cleanup::Failed(Box::new(e)),
        Ok(Cancel::Deferred) => {
            execution.abandon();
            return Cleanup::Abandoned("a release was running at the request".to_owned());
        }
        Ok(Cancel::Unwinding) => {}
    }
    loop {
        let suspension = match execution.run() {
            Err(e) => return Cleanup::Failed(Box::new(e)),
            Ok(State::Cancelled | State::Done(_)) => return Cleanup::Completed,
            Ok(State::Suspended(s)) => s,
        };
        let what = format!("{}.{}", suspension.request.effect, suspension.request.op);
        let refused = match dispatch(host, suspension.request) {
            Ok(answer) => match execution.complete(suspension.token, &answer) {
                Ok(()) => continue,
                Err(e) => format!("the answer to {what} made by cleanup was refused: {e}"),
            },
            Err(failure) => format!("request {what} made by cleanup failed: {failure}"),
        };
        execution.abandon();
        return Cleanup::Abandoned(refused);
    }
}

/// The arguments of a request, by position, for a dispatch function: `N` of them.
///
/// # Errors
///
/// [`RequestFailure::Decode`] when the request has another number of arguments.
pub fn args<const N: usize>(request: Request) -> Result<[HostValue; N], RequestFailure> {
    let what = format!("{}.{}", request.effect, request.op);
    Ok(codec::fields::<N>(request.args, &what)?)
}

/// Encode an answer for a dispatch function.
#[must_use]
pub fn answer<T: Codec>(value: &T) -> HostValue {
    value.encode()
}

/// Decode an entry's result.
///
/// # Errors
///
/// [`Error::Decode`] when it does not fit `T`.
pub fn result<T: Codec>(value: HostValue) -> Result<T, Error> {
    T::decode(value).map_err(Error::Decode)
}
