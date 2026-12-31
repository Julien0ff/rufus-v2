use std::{env, path::PathBuf, process::Command};

fn main() {
    slint_build::compile_with_config(
        "ui/app.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent".into()),
    )
    .expect("ui/app.slint");
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    if env::var("CARGO_CFG_WINDOWS").is_ok() {
        // Le manifeste demande les droits administrateur ; seulement pour l'exe, pas pour les tests.
        let res = PathBuf::from(env::var("OUT_DIR").unwrap()).join("app.res");
        let zig = env::var("ZIG").unwrap_or_else(|_| "zig".into());
        let ok = Command::new(zig).args(["rc", "app.rc"]).arg(&res).status().expect("zig rc").success();
        assert!(ok, "zig rc a échoué");
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
}
