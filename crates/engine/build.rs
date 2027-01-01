//! What Windows shows about the program.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() && cfg!(windows) {
        winresource::WindowsResource::new()
            .set("ProductName", "Proven")
            .set("FileDescription", "Proven background process")
            .compile()?;
    }
    Ok(())
}
