use std::{fs, io, os::unix::fs::PermissionsExt, path::Path, process::Command};

use super::run;

pub(super) fn package(root: &Path, packager: &mut Command) -> io::Result<()> {
    let dist = root.join("dist");
    fs::create_dir_all(&dist)?;
    let work = tempfile::Builder::new()
        .prefix(".debian-build.")
        .tempdir_in(&dist)?;
    run(packager.arg("--out-dir").arg(work.path()))?;

    let packages = fs::read_dir(work.path())?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    let mut packages = packages
        .iter()
        .filter(|path| path.extension().is_some_and(|extension| extension == "deb"));
    let package = match (packages.next(), packages.next()) {
        (Some(package), None) => package,
        _ => return Err(io::Error::other("Expected one oShell Debian package")),
    };

    let staging = work.path().join("staging");
    run(Command::new("dpkg-deb")
        .arg("--raw-extract")
        .arg(package)
        .arg(&staging))?;

    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("debian");
    for (source, hook) in [
        ("prerm", "prerm"),
        ("clear-uninstall-marker", "postinst"),
        ("clear-uninstall-marker", "postrm"),
    ] {
        let destination = staging.join("DEBIAN").join(hook);
        fs::copy(scripts.join(source), &destination)?;
        fs::set_permissions(destination, fs::Permissions::from_mode(0o755))?;
    }

    let complete = work.path().join("complete.deb");
    run(Command::new("dpkg-deb")
        .args(["--root-owner-group", "--build"])
        .arg(&staging)
        .arg(&complete))?;
    let output = dist.join(package.file_name().expect("package came from read_dir"));
    fs::rename(complete, &output)?;
    println!("Built {}", output.display());
    Ok(())
}
