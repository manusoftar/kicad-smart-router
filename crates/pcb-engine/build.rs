//! Stamps the engine with the build number the packaging script passes in `KSR_BUILD`.

fn main() {
    println!("cargo:rerun-if-env-changed=KSR_BUILD");
    let build = std::env::var("KSR_BUILD").unwrap_or_else(|_| "dev".into());
    let version = std::env::var("CARGO_PKG_VERSION").expect("cargo sets the version");
    println!("cargo:rustc-env=KSR_ENGINE_VERSION={version} build {build}");
}
