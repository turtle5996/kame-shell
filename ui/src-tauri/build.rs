use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    ensure_cli_sidecar();
    tauri_build::build();
}

/// Ensures the bundled `kame` CLI sidecar exists before `tauri_build::build()`
/// validates `bundle.externalBin` (release scripts stage it beforehand).
fn ensure_cli_sidecar() {
    let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let target = std::env::var("TARGET").unwrap();
    let profile = std::env::var("PROFILE").unwrap();
    let exe_suffix = if target.contains("windows") { ".exe" } else { "" };
    let staged = manifest_dir.join("bin").join(format!("kame-{target}{exe_suffix}"));
    println!("cargo:rerun-if-changed={}", staged.display());
    if staged.is_file() {
        return;
    }

    let workspace_target = manifest_dir.join("../../target");
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    // Avoid deadlocking on Cargo's target lock if an outer invocation shares `../../target`.
    let cli_target_dir = if out_dir.starts_with(&workspace_target) {
        out_dir.join("cli-target")
    } else {
        workspace_target
    };

    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.arg("build")
        .arg("--manifest-path")
        .arg(manifest_dir.join("../../Cargo.toml"))
        .args(["-p", "kame-cli", "--target", &target])
        .arg("--target-dir")
        .arg(&cli_target_dir)
        .env_remove("CARGO_TARGET_DIR");
    if profile == "release" {
        cmd.arg("--release");
    }
    let status = cmd.status().expect("failed to invoke cargo for kame-cli");
    assert!(status.success(), "cargo build -p kame-cli failed with {status}");

    let built = cli_target_dir.join(&target).join(&profile).join(format!("kame{exe_suffix}"));
    if let Some(parent) = staged.parent() {
        fs::create_dir_all(parent).expect("failed to create bin dir");
    }
    copy_file(&built, &staged);
}

fn copy_file(src: &Path, dst: &Path) {
    fs::copy(src, dst)
        .unwrap_or_else(|e| panic!("failed to copy {} to {}: {e}", src.display(), dst.display()));
}
