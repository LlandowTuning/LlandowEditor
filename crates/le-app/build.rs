// Packaging sets the release version without rewriting the workspace manifests
// or their lockfiles. Cargo tracks this environment variable across rebuilds.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=LLANDOW_EDITOR_VERSION");
    println!("cargo:rerun-if-env-changed=LLANDOW_EDITOR_PACKAGE");
    let package = std::env::var("LLANDOW_EDITOR_PACKAGE").unwrap_or_else(|_| "portable".into());
    assert!(matches!(package.as_str(), "msi" | "portable"), "Expected a portable or msi build");
    println!("cargo:rustc-env=LE_BUILD_PACKAGE={package}");
    let v = std::env::var("LLANDOW_EDITOR_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").into());
    let fields: Vec<_> = v.split('.').collect();
    assert!(
        fields.len() == 3 && fields.iter().all(|p| p.parse::<u64>().is_ok_and(|n| n.to_string() == *p)),
        "Expected a stable major.minor.patch release version"
    );
    println!("cargo:rustc-env=LE_BUILD_VERSION={v}");
}
