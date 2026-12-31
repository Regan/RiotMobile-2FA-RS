fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=assets/icon.ico");
        if std::path::Path::new("assets/icon.ico").exists() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/icon.ico");
            res.set("ProductName", "RiotMobile-2FA-RS");
            res.set(
                "FileDescription",
                "Riot Mobile 2FA Desktop Client (Rust + GPUI)",
            );
            let _ = res.compile();
        }
    }
}
