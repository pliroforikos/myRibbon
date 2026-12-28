fn main() {
    println!("cargo:rerun-if-changed=assets/myRibbon.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/myRibbon.ico");
        res.set("ProductName", "myRibbon");
        res.set("FileDescription", "myRibbon - macOS-style Application Launcher Dock");
        res.set("CompanyName", "Prokopis");
        if let Err(e) = res.compile() {
            println!("cargo:warning=winresource failed: {e}");
        }
    }
}
