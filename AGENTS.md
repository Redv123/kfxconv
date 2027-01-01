# kfxconv

Build and test with `--profile fast` from the workspace root; `--release` links for tens of minutes.

```sh
cargo test --profile fast -p kfxconv --features nbk --lib <filter>   # while iterating
cargo test --profile fast -p kfxconv --features nbk                  # once, before committing
cargo test --profile fast -p kfxconv --features nbk --test all --no-run   # to compare KFX output: builds target/fast/kfxconv and kfx-compare
cargo clean --profile fast -p kfxconv                                # to clear stale caches
```

Build the programs through `cargo test` with `--features nbk`, as above: `cargo build`, or other features, compiles and caches a second copy of the library.

Cargo never deletes the caches an older `Cargo.toml` left. Run the `cargo clean` line after changing a version, dependency or feature there, and at the end of any task that leaves `target/` over 3 GB. If it is still over, delete `target/debug`, then `target/fast`; the rest of `target/` is release files to keep.

Set `SOURCE_DATE_EPOCH=1700000000` for every conversion whose output is compared. Dates and ids come from the clock, so without it two runs of one build differ.

Cover a change with a row or assertion in an existing test. Add a test function only for an invariant, data corruption or a cross-format contract that no test holds.

Test each behaviour once, through `export_html` in `storyline/tests.rs` for KFX export. Integration tests are modules of `kfxconv/tests/all/main.rs`.

A test cleanup keeps every behaviour covered; fewer lines is the usual result, not the goal.
