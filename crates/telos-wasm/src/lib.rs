//! The Telos host API as a `wasm32-unknown-unknown` module: plain exports over
//! linear memory, JSON messages, no imports. No wasm-bindgen, WASI or
//! generated JS glue (`docs/rust-design.md`, seam 5); the JS adapter in `src/wasm/`
//! owns the memory views. The protocol is documented for hosts in
//! `crates/telos-wasm/README.md`.
//!
//! # Calling convention
//!
//! 1. `telos_input(len) -> ptr` sizes the module's input buffer to `len` bytes and
//!    returns its address; the host writes the UTF-8 JSON request there.
//! 2. `telos_<op>(len) -> out_len` reads the first `len` bytes of the input buffer,
//!    runs the operation and leaves the UTF-8 JSON response in the output buffer.
//! 3. `telos_output() -> ptr` is the output buffer's address; the host reads `out_len`
//!    bytes there before its next call. Memory may grow during any call, so the host
//!    takes a fresh view of `memory.buffer` after each.
//!
//! `telos_load_artifact` is the one operation whose request is raw bytes (a trusted
//! artifact from `telos compile`) rather than JSON.
//!
//! # Builds
//!
//! The default feature `compiler` builds the full module: source loading, `check`,
//! `outline`, module graphs, the standard library and host contracts, through the
//! `telos` façade. Without it (`scripts/build-wasm.sh runtime`) the module is
//! runtime-only: it loads artifacts with [`telos_embed::Program::load`] and links
//! neither the parser nor the checker. Both run loaded programs with the same
//! [`Session`] code, so calls, executions, suspensions and their JSON are the same.
//!
//! Every response is `{"ok": ...}` or `{"error": ...}`; malformed requests are
//! errors, never traps. A trap (a bug, or running out of memory) leaves the instance
//! unusable: the adapter discards it.
//!
//! # Safety
//!
//! This crate has no `unsafe` block. The only `unsafe` token is the
//! `#[unsafe(no_mangle)]` attribute on the export shims below, which names the Wasm
//! exports; every other module is `#![forbid(unsafe_code)]`. The host writes into
//! the input buffer only between calls, through the address the module gave it, as
//! any Wasm host writes into linear memory.

pub mod encode;
pub mod json;
pub mod session;

pub use session::{
    BAD_MODULE_ANSWER, INVALID_ARTIFACT, MALFORMED_REQUEST, Session, UNKNOWN_HANDLE,
};

/// The protocol version `telos_abi_version` returns. Bumped on any incompatible change
/// to the exports or the JSON messages.
pub const ABI_VERSION: u32 = 5;

mod abi {
    #![forbid(unsafe_code)]

    use std::cell::RefCell;

    use crate::session::Session;

    #[derive(Default)]
    struct State {
        session: Session,
        input: Vec<u8>,
        output: Vec<u8>,
    }

    thread_local! {
        static STATE: RefCell<State> = RefCell::new(State::default());
    }

    pub(crate) fn input(len: usize) -> usize {
        STATE.with_borrow_mut(|s| {
            s.input.clear();
            s.input.resize(len, 0);
            s.input.as_mut_ptr().addr()
        })
    }

    pub(crate) fn output() -> usize {
        STATE.with_borrow(|s| s.output.as_ptr().addr())
    }

    pub(crate) fn call(op: &str, len: usize) -> usize {
        STATE.with_borrow_mut(|s| {
            let State { session, input, output } = s;
            let answer = match input.get(..len) {
                Some(request) => session.handle(op, request),
                // Longer than the buffer `telos_input` sized: answer as for bad JSON.
                None => session.handle(op, b"\xff"),
            };
            *output = answer.into_bytes();
            output.len()
        })
    }
}

/// The protocol version ([`ABI_VERSION`]).
#[allow(unsafe_code)] // export name only; no unsafe block
#[unsafe(no_mangle)]
pub extern "C" fn telos_abi_version() -> u32 {
    ABI_VERSION
}

/// Size the input buffer to `len` bytes; its address.
#[allow(unsafe_code)] // export name only; no unsafe block
#[unsafe(no_mangle)]
pub extern "C" fn telos_input(len: usize) -> usize {
    abi::input(len)
}

/// The address of the last response.
#[allow(unsafe_code)] // export name only; no unsafe block
#[unsafe(no_mangle)]
pub extern "C" fn telos_output() -> usize {
    abi::output()
}

macro_rules! operations {
    ($($(#[$attr:meta])* $export:ident => $op:literal),* $(,)?) => {$(
        $(#[$attr])*
        #[doc = concat!("The `", $op, "` operation on the first `len` input bytes; the response length.")]
        #[allow(unsafe_code)] // export name only; no unsafe block
        #[unsafe(no_mangle)]
        pub extern "C" fn $export(len: usize) -> usize {
            abi::call($op, len)
        }
    )*};
}

// The runtime: every build, the runtime-only one included.
operations! {
    telos_load_artifact => "load_artifact",
    telos_signature => "signature",
    telos_call => "call",
    telos_start => "start",
    telos_step => "step",
    telos_pending => "pending",
    telos_outstanding => "outstanding",
    telos_complete => "complete",
    telos_complete_together => "complete_together",
    telos_cancel => "cancel",
    telos_abandon => "abandon",
    telos_drop_program => "drop_program",
    telos_drop_execution => "drop_execution",
    telos_stats => "stats",
}

// The compile side (feature `compiler`, the default): not exported by the
// runtime-only build.
operations! {
    #[cfg(feature = "compiler")]
    telos_load => "load",
    #[cfg(feature = "compiler")]
    telos_check => "check",
    #[cfg(feature = "compiler")]
    telos_outline => "outline",
    #[cfg(feature = "compiler")]
    telos_std => "std",
    #[cfg(feature = "compiler")]
    telos_contract => "contract",
    #[cfg(feature = "compiler")]
    telos_graph_begin => "graph_begin",
    #[cfg(feature = "compiler")]
    telos_graph_answer => "graph_answer",
    #[cfg(feature = "compiler")]
    telos_graph_link => "graph_link",
    #[cfg(feature = "compiler")]
    telos_graph_drop => "graph_drop",
}
