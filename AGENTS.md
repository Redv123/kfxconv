# Agent notes

## Building and testing bokai

Build tests and local probe binaries with `--profile fast`, from the workspace root:

```sh
cargo test --profile fast -p bokai --lib <filter>   # while iterating
cargo test --profile fast -p bokai                  # once, before committing
cargo build --profile fast -p bokai --features nbk --bin bokai --bin kfx-compare   # → target/fast/
```

`--release` is only for shipping binaries. Its thin LTO and single codegen unit turn a test run that executes in ~3s into tens of minutes of linking; `fast` builds the suite cold in ~40s and after an edit in ~6s.

Integration tests are modules of one binary, `bokai/tests/all/main.rs`: add a new test as a module there (gated with `#[cfg(feature = "...")]` when it needs an optional feature), so the suite keeps a single link.
