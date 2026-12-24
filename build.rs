fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=windows/siames.ico");
        winresource::WindowsResource::new()
            .set_icon("windows/siames.ico")
            .set("ProductName", "Siames")
            .set("FileDescription", "Siames")
            .compile()
            .expect("could not embed Windows icon");
    }
}
