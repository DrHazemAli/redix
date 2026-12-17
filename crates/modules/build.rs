use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=shim.c");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let obj = out.join("redix_shim.o");
    let lib = out.join("libredix_shim.a");
    let cc = env::var("CC").unwrap_or_else(|_| "cc".into());
    let status = Command::new(&cc)
        .args(["-O2", "-fPIC", "-c", "shim.c", "-o"])
        .arg(&obj)
        .status()
        .expect("failed to invoke C compiler for module shim");
    assert!(status.success(), "module shim compilation failed");
    let status = Command::new("ar")
        .args(["rcs"])
        .arg(&lib)
        .arg(&obj)
        .status()
        .expect("failed to invoke ar for module shim");
    assert!(status.success(), "module shim archiving failed");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=redix_shim");
}
