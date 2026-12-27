fn main() {
    println!("cargo:rerun-if-changed=tucano-logo-laranja.ico");

    #[cfg(windows)]
    {
        if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("tucano-logo-laranja.ico");
            res.set("ProductName", "Tucano");
            res.set(
                "FileDescription",
                "Tucano — IDE agêntico 100% Rust com motor ACP oficial do Antigravity (agy)",
            );
            if let Err(err) = res.compile() {
                println!("cargo:warning=Falha ao embutir icone Windows: {err}");
            }
        }
    }
}
