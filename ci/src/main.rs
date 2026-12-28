//! Tool of the release build.
//!   notices <cargo.json>                                licence texts of the Rust libraries in the program
//!   list <system folder> <name> <version> <cargo.json>  parts list of the ISO (CycloneDX)
//!   iso <folder of a release> <bios|uefi|uefi-secure> <folder for pictures>
//!                                                       installs the ISO in a virtual machine and uses it to the end
//! cargo.json is the output of: cargo metadata --locked --format-version 1
#[cfg(unix)]
mod browser;
mod parts;
#[cfg(unix)]
mod scenario;
#[cfg(unix)]
mod vm;

pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["notices", cargo] => parts::notices(cargo),
        ["list", root, name, version, cargo] => parts::list(root, name, version, cargo),
        #[cfg(unix)]
        ["iso", release, firmware, pictures] => {
            vm::prepare()?;
            scenario::run(release, firmware, pictures)
        }
        _ => Err("see the first lines of src/main.rs".into()),
    }
}
