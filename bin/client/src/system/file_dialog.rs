use std::path::PathBuf;

pub(crate) fn choose_import_file() -> Result<Option<PathBuf>, String> {
    choose_open_file("Import hosts", "JSON files | *.json")
}

pub(crate) fn choose_export_file() -> Result<Option<PathBuf>, String> {
    choose_save_file("Export hosts", "JSON files | *.json", "oshell-hosts.json")
}

pub(crate) fn choose_open_file(title: &str, filter: &str) -> Result<Option<PathBuf>, String> {
    choose(false, title, filter, "")
}

pub(crate) fn choose_save_file(
    title: &str,
    filter: &str,
    default_name: &str,
) -> Result<Option<PathBuf>, String> {
    choose(true, title, filter, default_name)
}

fn choose(
    save: bool,
    title: &str,
    filter: &str,
    default_name: &str,
) -> Result<Option<PathBuf>, String> {
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut cmd = std::process::Command::new("zenity");
        cmd.args([
            "--file-selection",
            "--title",
            title,
            "--file-filter",
            filter,
        ]);
        if save {
            cmd.args(["--save", "--confirm-overwrite", "--filename", default_name]);
        }
        cmd
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut cmd = std::process::Command::new("/usr/bin/osascript");
        let title = title.replace('\\', "\\\\").replace('"', "\\\"");
        let default_name = default_name.replace('\\', "\\\\").replace('"', "\\\"");
        if save {
            cmd.args([
                "-e",
                &format!(
                    "try\nreturn POSIX path of (choose file name with prompt \"{title}\" default name \"{default_name}\")\non error number -128\nreturn \"\"\nend try"
                ),
            ]);
        } else {
            cmd.args([
                "-e",
                &format!(
                    "try\nreturn POSIX path of (choose file with prompt \"{title}\")\non error number -128\nreturn \"\"\nend try"
                ),
            ]);
        }
        cmd
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new("powershell.exe");
        let title = title.replace('\'', "''");
        let filter = filter.replace('\'', "''");
        let default_name = default_name.replace('\'', "''");
        let script = if save {
            format!(
                "[Console]::OutputEncoding=[Text.UTF8Encoding]::new(); Add-Type -AssemblyName System.Windows.Forms; $d=[System.Windows.Forms.SaveFileDialog]::new(); $d.Title='{title}'; $d.Filter='{filter}'; $d.DefaultExt='{ext}'; $d.FileName='{default_name}'; if($d.ShowDialog() -eq 'OK'){{ [Console]::WriteLine($d.FileName) }}",
                ext = PathBuf::from(&default_name)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or("")
            )
        } else {
            format!(
                "[Console]::OutputEncoding=[Text.UTF8Encoding]::new(); Add-Type -AssemblyName System.Windows.Forms; $d=[System.Windows.Forms.OpenFileDialog]::new(); $d.Title='{title}'; $d.Filter='{filter}'; if($d.ShowDialog() -eq 'OK'){{ [Console]::WriteLine($d.FileName) }}"
            )
        };
        cmd.creation_flags(0x08000000)
            .args(["-NoProfile", "-STA", "-Command", &script]);
        cmd
    };

    let output = command
        .output()
        .map_err(|_| "无法打开文件选择器。".to_owned())?;
    if cfg!(target_os = "linux") && output.status.code() == Some(1) && output.stderr.is_empty() {
        return Ok(None);
    }
    if !output.status.success() {
        return Err("无法打开文件选择器。".to_owned());
    }
    let path = String::from_utf8(output.stdout).map_err(|_| "无法读取所选文件名。".to_owned())?;
    let path = path.trim_end_matches(['\r', '\n']);
    Ok((!path.is_empty()).then(|| PathBuf::from(path)))
}
