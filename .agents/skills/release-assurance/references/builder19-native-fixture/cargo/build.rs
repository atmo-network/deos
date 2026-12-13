use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let src = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("input.c");
    let run = |program: &str, args: &[&str]| {
        assert!(Command::new(program).args(args).current_dir(&dir).status().unwrap().success());
    };
    for name in ["first", "second"] {
        let flags = if name == "second" { "-DFIXTURE_VALUE=13\n" } else { "" };
        fs::write(dir.join("cc.rsp"), format!("-O2\n-fPIC\n-DFIXTURE_NAME={name}_value\n{flags}")).unwrap();
        run("cc", &["@cc.rsp", "-save-temps=obj", "-c", src.to_str().unwrap(), "-o", &format!("{name}.o")]);
        run("cc", &["@cc.rsp", "-E", "-dM", src.to_str().unwrap(), "-o", &format!("{name}.macros")]);
        fs::remove_file(dir.join("cc.rsp")).unwrap();
    }
    fs::write(dir.join("ar.rsp"), "crsD\nlibinputs.a\nfirst.o\nsecond.o\n").unwrap();
    run("ar", &["@ar.rsp"]);
    fs::remove_file(dir.join("ar.rsp")).unwrap();
    let rsp = dir.join("link.rsp");
    fs::write(&rsp, format!("--why-extract={}\n-Map={}\n", dir.join("extracted.tsv").display(), dir.join("fixture.map").display())).unwrap();
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-arg-bin=sample=-Wl,@{}", rsp.display());
    println!("cargo:rustc-check-cfg=cfg(second)");
    if env::var_os("CARGO_FEATURE_SECOND").is_some() { println!("cargo:rustc-cfg=second"); }
}
