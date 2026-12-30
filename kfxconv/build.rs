//! Fold a release stamp into what `kfxconv --version` prints.

fn main() {
    println!("cargo:rerun-if-env-changed=KFXCONV_BUILD");
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let stamped = match std::env::var("KFXCONV_BUILD") {
        Ok(stamp) if !stamp.is_empty() && stamp != "dev" => format!("{version} ({stamp})"),
        _ => version,
    };
    println!("cargo:rustc-env=KFXCONV_VERSION={stamped}");
}
