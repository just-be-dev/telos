---
source: language-spec-v0.1 (ChatGPT draft, verified; adopted 2026-12-14)
type: Language specification
status: Working draft
version: "0.1"
date: 2026-12-13
---


# Telos

**Language specification · Working draft 0.1 · Direct effects and scoped implementations**

Telos is an embeddable scripting language with deterministic execution by default. Calls perform their work directly. The compiler infers the capabilities a function needs. A scoped implementation can satisfy those needs for one call tree. The host supplies the remaining capabilities and decides whether to persist execution.

This draft uses **Core** for agreed design choices, **Proposed** for working rules that make the examples precise, and **Open** for unresolved questions. Library names are illustrative.


<!-- spec-nav:start -->
[Index](README.md) · Next: [1. A complete script](01-complete-script.md)
<!-- spec-nav:end -->
