//! Keeps recursion over nested expressions off the end of the stack.
//!
//! Parsing, checking, lowering, and evaluation recurse once for each level of nesting and each precedence level
//! the nesting passes through, so the stack they need grows with the configured depth limit and the number of
//! custom operator levels. On native targets, [`guard`] runs its closure on a fresh stack segment when the current
//! one is nearly used up. On WebAssembly the engine's own call stack bounds the recursion, so the configurable depth
//! is capped (`MAX_CONFIGURABLE_DEPTH`), and an engine whose maximum depth and operator levels together need more
//! stack than the builds have is refused (`WASM_NESTING_BUDGET`).

/// Runs `f`, on a new stack segment if fewer than 64 KiB of the current one remain.
#[inline(always)]
pub(crate) fn guard<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(not(target_family = "wasm"))]
    {
        stacker::maybe_grow(64 * 1024, 1024 * 1024, f)
    }
    #[cfg(target_family = "wasm")]
    {
        f()
    }
}
