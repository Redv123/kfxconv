# Agent notes

## Building bokai

From the workspace root, always with `--profile fast`; `--release` is for shipping binaries and links for tens of minutes.

```sh
cargo test --profile fast -p bokai --lib <filter>   # while iterating
cargo test --profile fast -p bokai                  # once, before committing
cargo build --profile fast -p bokai --features nbk --bin bokai --bin kfx-compare   # → target/fast/
```

## Testing bokai

- By default, cover a change with a row or an assertion in an existing test. A new test function is for an invariant, a data-corruption bug or a contract between formats that no test holds yet.
- Test a behaviour once, at the outermost layer that shows it: `export_html` in `storyline/tests.rs` states KFX export in a line of HTML.
- A test cleanup removes more lines than it adds; report both counts from `git diff --stat`.
- Integration tests are modules of `bokai/tests/all/main.rs`, so the suite links once.
