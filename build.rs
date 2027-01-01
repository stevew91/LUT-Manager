fn main() {
    println!("cargo:rerun-if-changed=LUT_Manager_2.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("LUT_Manager_2.ico");
        res.set("ProductName", "LUT Manager");
        res.set("FileDescription", "LUT Manager");
        if let Err(e) = res.compile() {
            println!("cargo:warning=The EXE icon was not embedded (is the Windows SDK installed?): {e}");
        }
    }
}
