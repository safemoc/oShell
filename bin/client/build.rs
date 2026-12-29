fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/icons/oShell.ico");
        winresource::WindowsResource::new()
            .set_icon("assets/icons/oShell.ico")
            .compile()
            .expect("embed the oShell executable icon");
    }
}
