use std::{env, io, path::Path, process::Command};

#[cfg(target_os = "linux")]
mod debian;

fn main() -> io::Result<()> {
    let format = match env::consts::OS {
        "linux" => "deb",
        "macos" => "dmg",
        "windows" => "nsis",
        system => {
            return Err(io::Error::other(format!(
                "oShell desktop packaging is unavailable on {system}"
            )));
        }
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("packaging crate is in bin/client/packaging");

    run(cargo(root).args(["packager", "--version"]))?;
    run(cargo(root).args(["build", "--release", "--locked", "-p", "oShell"]))?;

    let mut packager = cargo(root);
    packager.args([
        "packager",
        "--release",
        "--packages",
        "oShell",
        "--formats",
        format,
    ]);

    #[cfg(target_os = "linux")]
    {
        debian::package(root, &mut packager)
    }

    #[cfg(not(target_os = "linux"))]
    {
        run(&mut packager)
    }
}

fn cargo(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO"));
    command.current_dir(root);
    command
}

fn run(command: &mut Command) -> io::Result<()> {
    let status = command
        .status()
        .map_err(|error| io::Error::new(error.kind(), format!("{command:?}: {error}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{command:?} exited with {status}"
        )))
    }
}
