fn main() -> Result<(), Box<dyn std::error::Error>> {
    slint_build::compile("ui/main.slint")?;
    println!("cargo:rerun-if-changed=ui/icon.ico");
    // What Windows shows about the program.
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() && cfg!(windows) {
        winresource::WindowsResource::new()
            .set("ProductName", "Proven")
            .set("FileDescription", "Proven")
            .set_icon("ui/icon.ico")
            .compile()?;
    }
    Ok(())
}
