use std::env;

fn main() {
    println!("cargo:rerun-if-env-changed=UIM_HIDL_SKIP_LINK");

    // The HIDL crate's build script compiles the shim, but cargo does not
    // always forward its native link directives to the final binary when the
    // feature is enabled through a workspace dependency. Emit them here too.
    if env::var_os("CARGO_FEATURE_HIDL").is_none()
        || env::var_os("UIM_HIDL_SKIP_LINK").is_some()
    {
        return;
    }

    let third_party = env::var("SOFTSIM_ROOT").unwrap_or_else(|_| {
        format!("{}/../../softsim", env::var("CARGO_MANIFEST_DIR").unwrap())
    });
    let third_party = std::path::Path::new(&third_party).join("third_party/hidl");
    println!(
        "cargo:rustc-link-search=native={}",
        third_party.join("hidl-probe-libs").display()
    );
    println!(
        "cargo:rustc-link-search=native={}",
        third_party.join("prebuilts/vndk31").display()
    );
    for library in [
        "hidlbase",
        "hidltransport",
        "hwbinder",
        "binder",
        "utils",
        "cutils",
        "base",
        "log",
    ] {
        println!("cargo:rustc-link-lib=dylib={library}");
    }
    println!("cargo:rustc-link-arg=-l:device-libc++.so");
    println!("cargo:rustc-link-arg=-Wl,--allow-shlib-undefined");
}
