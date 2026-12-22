//! Gives crabtube.exe its icon on Windows.

const ICON: &str = "assets/icon/crabtube.ico";

fn main() {
    println!("cargo:rerun-if-changed={ICON}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && let Err(e) = winresource::WindowsResource::new().set_icon(ICON).compile()
    {
        // Still a working program without it.
        println!("cargo:warning=building without the icon: {e}");
    }
}
