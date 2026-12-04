use std::{env, fs, path::PathBuf};
fn main() {
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let keys = [
        "HOST",
        "TARGET",
        "OUT_DIR",
        "OPT_LEVEL",
        "CARGO_PKG_NAME",
        "CC_x86_64_unknown_linux_gnu",
        "AR_x86_64_unknown_linux_gnu",
    ];
    for key in ["CC_x86_64-unknown-linux-gnu", "AR_x86_64-unknown-linux-gnu"] {
        assert!(env::var_os(key).is_none());
    }
    fs::write(
        dir.join("unit.txt"),
        keys.map(|k| format!("{k}={}\n", env::var(k).unwrap()))
            .concat(),
    )
    .unwrap();
    // Force cc-rs's real 4000-byte archive batching with only three tiny objects.
    let mut objects = dir.clone();
    for _ in 0..10 {
        objects.push("x".repeat(200));
    }
    fs::create_dir_all(&objects).unwrap();
    let probe = |compiler: Option<&str>| {
        let mut b = cc::Build::new();
        if let Some(c) = compiler {
            b.compiler(c);
        }
        (
            b.get_compiler().is_like_gnu(),
            b.is_flag_supported("-fPIC").unwrap(),
            b.is_flag_supported("-fno-such-fixture-option").unwrap(),
        )
    };
    assert_eq!(probe(Some("/usr/bin/cc")), (true, true, false));
    assert_eq!(probe(None), (true, true, false));
    let rsp = dir.join("config.rsp");
    fs::write(&rsp, "-DSAMPLE=5\n-USAMPLE\n-DSAMPLE=7\n").unwrap();
    cc::Build::new()
        .out_dir(&objects)
        .flag(format!("@{}", rsp.display()))
        .flag("-save-temps=obj")
        .flag("-ffunction-sections")
        .files(["sample.c", "bonus.S", "unused.c"])
        .compile("inputs");
    fs::remove_file(rsp).unwrap();
    let link = dir.join("link.rsp");
    fs::write(
        &link,
        format!(
            "--why-extract={}\n-Map={}\n--print-gc-sections\n",
            dir.join("extracted.tsv").display(),
            dir.join("link.map").display()
        ),
    )
    .unwrap();
    println!("cargo:rustc-link-arg-bin=sample=-Wl,@{}", link.display());
}
