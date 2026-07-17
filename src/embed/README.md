# bun_embed (libloaf)

This crate turns Bun into an **embeddable library**. It compiles to
`libloaf.a` / `libloaf.{so,dylib}` and exposes a small, stable **C ABI**
(`include/loaf.h`) over Bun's runtime (`bun_jsc` + `bun_runtime`).

It exists so that [**loaf**](https://github.com/wess/loaf) — a Rust crate that
embeds Bun the way [`mlua`](https://github.com/mlua-rs/mlua) embeds Lua — can
link one prebuilt native library on stable Rust, instead of pulling Bun's
~105-crate workspace (pinned nightly, `panic = "abort"`, custom allocator, fat
LTO, JavaScriptCore) into every downstream crate graph.

## Why it lives in the Bun tree

`bun_embed` depends on Bun's internal crates (`bun_jsc`, `bun_runtime`,
`bun_bundler`, …) by path. Those crates are `pub(crate)`-scoped internals of the
Bun workspace, so the embed layer has to live *inside* that workspace — hence
loaf forks Bun to add this one crate. It makes no invasive changes to Bun; it
only adds `src/embed` as a new workspace member.

## Layout

| File | Role |
| --- | --- |
| `lib.rs` | the `extern "C"` `loaf_*` surface (mirrors `include/loaf.h`) |
| `support.rs` | runtime lifecycle, GC-rooted value handles, API-lock helper, exception plumbing |
| `hostfn.rs` | `#[bun_jsc::host_fn]` trampoline bridging JS calls to a C `LoafHostFn` |
| `eval.rs` | transpile (TS/JSX) + evaluate |
| `include/loaf.h` | the C ABI contract |

## Building

```sh
# From the Bun fork root, after Bun's normal dependency setup
# (JSC prebuilds etc.):
cargo build -p bun_embed --release
# -> target/release/libloaf.a  (+ libloaf.{so,dylib})
```

Then point loaf at it:

```sh
export LOAF_LIB_DIR=/path/to/bun/target/release
export LOAF_INCLUDE_DIR=/path/to/bun/src/embed/include
cargo build   # in the loaf repo, with --features link
```

## Status

The JS value/object/array/function/eval/event-loop surface is wired to real
`bun_jsc` calls. Lines tagged `NOTE:` touch a Bun symbol whose exact name may
need reconciling against a specific Bun revision (Bun's Rust rewrite currently
targets Linux x64 glibc). TypeScript transpilation is stubbed to refuse rather
than mis-evaluate until the `bun_bundler::Transpiler` pipeline is wired for the
target revision.
