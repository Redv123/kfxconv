# kfxconv

Build and test with `--profile fast` from the workspace root; `--release` links for tens of minutes.

```sh
cargo test --profile fast -p kfxconv --lib <filter>   # while iterating
cargo test --profile fast -p kfxconv                  # once, before committing
cargo build --profile fast -p kfxconv --features nbk --bin kfxconv --bin kfx-compare   # to compare KFX output; → target/fast/
```

Set `SOURCE_DATE_EPOCH=1700000000` for every conversion whose output is compared. Dates and ids come from the clock, so without it two runs of one build differ.

Cover a change with a row or assertion in an existing test. Add a test function only for an invariant, data corruption or a cross-format contract that no test holds.

Test each behaviour once, through `export_html` in `storyline/tests.rs` for KFX export. Integration tests are modules of `kfxconv/tests/all/main.rs`.

A test cleanup keeps every behaviour covered; fewer lines is the usual result, not the goal.
