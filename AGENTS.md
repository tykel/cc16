# cc16 Project Notes

This repository contains `cc16`, a zero-dependency Rust C compiler targeting the Chip16 VM.

## Key Facts

- Build & test: `cargo build`, `cargo test`.
- Target assembler: local `as16` (`../as16/as16`, version 1.1.0+ with `-c`/`.o16` support). Note `/usr/bin/as16` may be an older release without `-c`.
- Target specs: `../chip16.wiki/Machine-Specification.md`, `../chip16.wiki/Instructions.md`, and `../mash16/src/core/cpu_ops.cpp`.
- Symbol convention: C globals prefixed with `_` (e.g., `_main`, `___udiv16`, `___heap_start`), TU-local statics `.S_<name>`, block statics `.S<id>_<name>`, internal labels `.L<n>` (never start labels with `r`).
- Avoid deprecated `jmc` (emit `jc`/`jnc`) and `sal` (emit `shl`). Emit raw `db` encodings for `snc` (`0x0f`) and `pal rx` (`0xd1`).
- Pad data sections and end-of-TU output to 4-byte boundaries.
