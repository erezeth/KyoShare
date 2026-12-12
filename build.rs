fn main() {
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        let rc_path = std::env::current_dir()
            .expect("cwd")
            .join("app.rc");
        res.set_resource_file(rc_path.to_str().expect("rc path utf8"));
        res.compile()
            .expect("failed to compile app.rc (needs Windows SDK rc.exe)");
        // GNU windres emits a COFF resource.o that MSVC link.exe accepts as a
        // direct input, but winres' lib directives do not reach the MSVC link.
        // On MSVC toolkits winres already links its .lib, so only do this when
        // the .o exists.
        // shortcut: GNU windres omits VS_FIXEDFILEINFO, so Explorer shows blank
        // version fields locally. Upgrade = build with MSVC rc.exe (CI runner).
        let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
        let obj = std::path::Path::new(&out_dir).join("resource.o");
        if obj.exists() {
            println!("cargo:rustc-link-arg={}", obj.display());
        }
    }
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/kyo-share.ico");
}
