#[cfg(any(target_os = "macos", all(test, unix)))]
mod cleaner;
#[cfg(target_os = "macos")]
mod desktop;
#[cfg(any(target_os = "macos", test))]
mod session;

#[cfg(target_os = "macos")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    desktop::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("System Data Boomer requires macOS.");
    std::process::exit(1);
}
