use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=platform/webos/ffmpeg-bridge.c");
    println!("cargo:rerun-if-changed=platform/webos/circle-gles2.c");
    println!("cargo:rerun-if-env-changed=UXPHOTOS_FFMPEG_SRC");
    println!("cargo:rerun-if-env-changed=UXPHOTOS_FFMPEG_LIB");
    let source = std::env::var_os("UXPHOTOS_FFMPEG_SRC")
        .expect("Use scripts/build.py to configure the pinned FFmpeg engine");
    let libraries = std::path::PathBuf::from(
        std::env::var_os("UXPHOTOS_FFMPEG_LIB").expect("FFmpeg build directory"),
    );
    cc::Build::new()
        .file("platform/webos/ffmpeg-bridge.c")
        .file("platform/webos/circle-gles2.c")
        .include(&libraries)
        .include(source)
        .warnings_into_errors(true)
        .compile("uxphotos_ffmpeg");
    for lib in ["avformat", "avcodec", "swresample", "swscale", "avutil"] {
        let directory = libraries.join(format!("lib{lib}"));
        println!(
            "cargo:rerun-if-changed={}",
            directory.join(format!("lib{lib}.a")).display()
        );
        println!("cargo:rustc-link-search=native={}", directory.display());
        println!("cargo:rustc-link-lib=static={lib}");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=bcrypt");
        println!("cargo:rerun-if-changed=assets/brand/uxphotos.rc");
        println!("cargo:rerun-if-changed=assets/brand/uxphotos.ico");
        let icon =
            std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("uxphotos-icon.o");
        let result = Command::new("llvm-windres")
            .args(["-i", "assets/brand/uxphotos.rc", "-O", "coff", "-o"])
            .arg(&icon)
            .status();
        if result.is_ok_and(|status| status.success()) {
            println!("cargo:rustc-link-arg-bins={}", icon.display());
        }
    } else {
        println!("cargo:rustc-link-lib=m");
    }
    println!("cargo:rerun-if-changed=platform/webos/media-bridge.c");
    println!("cargo:rerun-if-changed=platform/webos/storage-identity.c");
    println!("cargo:rerun-if-changed=platform/webos/storage-identity.h");
    if std::env::var("TARGET").as_deref() == Ok("armv7-unknown-linux-gnueabi") {
        cc::Build::new()
            .file("platform/webos/media-bridge.c")
            .file("platform/webos/storage-identity.c")
            .warnings_into_errors(true)
            .compile("uxphotos_media");
    }
    println!("cargo:rerun-if-changed=scripts/arm-glibc219.ld");
    println!("cargo:rerun-if-changed=scripts/arm-link.cmd");
    println!("cargo:rerun-if-changed=scripts/arm-link.sh");
    println!("cargo:rerun-if-env-changed=UXPHOTOS_BUILD_COMMIT");
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=SOURCE-COMMIT");
    if let Ok(head) = std::fs::read_to_string(".git/HEAD") {
        if let Some(reference) = head.trim().strip_prefix("ref: ") {
            println!("cargo:rerun-if-changed=.git/{reference}");
        }
    }
    let commit = std::env::var("UXPHOTOS_BUILD_COMMIT")
        .ok()
        .or_else(|| {
            std::fs::read_to_string("SOURCE-COMMIT")
                .ok()
                .map(|s| s.trim().to_owned())
        })
        .or_else(|| {
            let result = Command::new("git")
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()?;
            result
                .status
                .success()
                .then(|| String::from_utf8_lossy(&result.stdout).trim().to_owned())
        })
        .unwrap_or_else(|| "uncommitted".to_owned());
    let variant = if std::env::var_os("CARGO_FEATURE_DEV_PACKAGE").is_some() {
        assert!(
            std::env::var_os("CARGO_FEATURE_ENGINEERING").is_none(),
            "Encrypted-storage DEV builds must not enable engineering fixtures"
        );
        "b7-unlock-dev"
    } else if std::env::var_os("CARGO_FEATURE_MEDIA_TEST").is_some() {
        "media-test"
    } else if std::env::var_os("CARGO_FEATURE_ENGINEERING").is_some() {
        "engineering"
    } else if std::env::var_os("CARGO_FEATURE_B7_UNLOCK_DEV").is_some() {
        "production"
    } else {
        "legacy-no-vault"
    };
    println!("cargo:rustc-env=UXPHOTOS_BUILD_VARIANT={variant}");
    println!("cargo:rustc-env=UXPHOTOS_COMMIT={commit}");
}
