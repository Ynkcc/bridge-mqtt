use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn collect_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_sources(&path, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("cpp") {
            out.push(path);
        }
    }
}

fn main() {
    println!("cargo:rerun-if-changed=native");
    println!("cargo:rerun-if-env-changed=ANDROID_NDK_HOME");
    println!("cargo:rerun-if-env-changed=AOSP_ROOT");
    println!("cargo:rerun-if-env-changed=SOFTSIM_ROOT");
    println!("cargo:rerun-if-env-changed=UIM_HIDL_SKIP_LINK");

    // Type-check the feature-gated Rust code without an Android toolchain.
    if env::var_os("UIM_HIDL_SKIP_LINK").is_some() {
        return;
    }

    // On the host the crate is still testable; only --features hidl-shim
    // produces the hwbinder-linked binary.
    if env::var_os("CARGO_FEATURE_HIDL_SHIM").is_none() {
        return;
    }

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ndk = PathBuf::from(
        env::var("ANDROID_NDK_HOME").expect("ANDROID_NDK_HOME is required by hidl-shim"),
    );
    let softsim = PathBuf::from(env::var("SOFTSIM_ROOT").unwrap_or_else(|_| {
        manifest
            .join("../../../softsim")
            .to_string_lossy()
            .into_owned()
    }));
    let aosp = PathBuf::from(env::var("AOSP_ROOT").unwrap_or_else(|_| {
        format!(
            "{}/Projects/aosp",
            env::var("HOME").unwrap_or_else(|_| "/root".to_string())
        )
    }));
    let toolchain = ndk.join("toolchains/llvm/prebuilt/linux-x86_64/bin");
    let cxx = toolchain.join("aarch64-linux-android35-clang++");
    let ar = toolchain.join("llvm-ar");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());

    let third_party = softsim.join("third_party/hidl");
    let generated = third_party.join("hidl-gen-out/vendor/qti/hardware/radio/uim_remote_client/1.0");
    let vndk = third_party.join("prebuilts/vndk31/include");

    let includes = [
        format!("-I{}", generated.display()),
        format!("-I{}", third_party.join("hidl-gen-out").display()),
        format!("-I{}", third_party.join("hidl-base-gen").display()),
        format!("-I{}", manifest.join("native").display()),
        format!("-I{}/system/libhidl/base/include", aosp.display()),
        format!("-I{}/system/libhidl/transport/include", aosp.display()),
        format!("-I{}/system/libfmq/base", aosp.display()),
        format!("-I{}/system/libhwbinder/include", aosp.display()),
        format!("-I{}/frameworks/native/libs/binder/include", aosp.display()),
        format!("-I{}/system/libbase/include", aosp.display()),
        format!("-I{}/system/logging/liblog/include", aosp.display()),
        format!("-I{}/system/core/libutils/include", aosp.display()),
        format!("-I{}/system/core/libcutils/include", aosp.display()),
        format!("-I{}/system/core/include", aosp.display()),
    ];

    let mut sources = vec![manifest.join("native/uim_hidl_shim.cpp")];
    collect_sources(&generated, &mut sources);
    collect_sources(&third_party.join("hidl-base-gen"), &mut sources);

    let mut objects = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let object = out.join(format!("hidl-{index}.o"));
        let status = Command::new(&cxx)
            .arg("-std=c++17")
            .arg("-O2")
            .arg("-fno-rtti")
            .arg("-fno-exceptions")
            .arg("-Wno-deprecated-declarations")
            .arg("-Wno-inconsistent-missing-override")
            .arg("-nostdinc++")
            .arg(format!("-isystem{}", vndk.join("external/libcxx/include").display()))
            .arg(format!("-isystem{}", vndk.join("external/libcxxabi/include").display()))
            .arg(format!("-isystem{}", vndk.join("bionic/libc").display()))
            .args(&includes)
            .arg("-c")
            .arg(source)
            .arg("-o")
            .arg(&object)
            .status()
            .unwrap_or_else(|err| panic!("failed to run {}: {err}", cxx.display()));
        assert!(status.success(), "compiling {} failed", source.display());
        objects.push(object);
    }

    let archive = out.join("libuimhidlshim.a");
    let _ = fs::remove_file(&archive);
    let status = Command::new(&ar)
        .arg("rcs")
        .arg(&archive)
        .args(&objects)
        .status()
        .unwrap_or_else(|err| panic!("failed to run {}: {err}", ar.display()));
    assert!(status.success(), "archiving HIDL shim failed");

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=uimhidlshim");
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
