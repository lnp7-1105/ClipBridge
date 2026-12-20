use std::{
    env,
    path::PathBuf,
    process::{Command, Output},
};

fn run(command: &mut Command, description: &str) -> Output {
    let output = command
        .output()
        .unwrap_or_else(|error| panic!("failed to start {description}: {error}"));
    if !output.status.success() {
        panic!(
            "{description} failed with {}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    output
}

fn main() {
    println!("cargo:rerun-if-changed=assets/clipbridge.rc");
    println!("cargo:rerun-if-changed=assets/clipbridge.ico");

    let target = env::var("TARGET").expect("Cargo did not provide TARGET");
    if !target.contains("windows") {
        return;
    }

    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let output_dir = PathBuf::from(env::var_os("OUT_DIR").expect("output dir"));
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let object = if target_env == "msvc" {
        let output = output_dir.join("clipbridge-icon.res");
        let rc = env::var_os("RC").unwrap_or_else(|| "rc.exe".into());
        let mut command = Command::new(rc);
        command
            .current_dir(&manifest)
            .arg("/nologo")
            .arg(format!("/fo{}", output.display()))
            .arg("assets/clipbridge.rc");
        run(&mut command, "Microsoft resource compiler");
        output
    } else if target_env == "gnu" {
        let output = output_dir.join("clipbridge-icon.o");
        let windres = env::var_os("WINDRES").unwrap_or_else(|| {
            if target.starts_with("x86_64-") {
                "x86_64-w64-mingw32-windres".into()
            } else {
                "windres".into()
            }
        });
        let mut command = Command::new(windres);
        command
            .current_dir(&manifest)
            .arg("--input-format=rc")
            .arg("--output-format=coff")
            .arg("--target=pe-x86-64")
            .arg("--output")
            .arg(&output)
            .arg("assets/clipbridge.rc");
        run(&mut command, "GNU windres");
        output
    } else {
        panic!("unsupported Windows target environment '{target_env}'");
    };

    println!("cargo:rustc-link-arg={}", object.display());
}
