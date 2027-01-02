// Directory messages use the session's existing private title prefix. Encode
// the path as data so shell metacharacters and OSC separators stay literal.
const REPORT: &str = r#"
__oshell_cwd() {
    [ "${__oshell_previous_dir-}" != "$PWD" ] || return 0
    __oshell_previous_dir=$PWD
    printf '\033]2;@MARKER@:cwd:%s:end\007' "$(printf '%s' "$PWD" | command od -An -v -tx1 | command tr -d '[:space:]')"
}
"#;

pub(super) fn bash(marker: &str) -> String {
    let script = r#"
if (( BASH_VERSINFO[0] >= 5 )); then
    __oshell_suffix='\[\e]2;@MARKER@:ready\a\]'
    __oshell_prompt() {
        __oshell_cwd
        [[ $PS1 == *"$__oshell_suffix" ]] || PS1+="$__oshell_suffix"
    }
    # Capture the result before any preexisting prompt command changes $?.
    # Return the same status so the user's original prompt hooks still see it.
    __oshell_status() {
        local __oshell_exit=$?
        printf '\033]2;@MARKER@:status:%s\007' "$__oshell_exit"
        return "$__oshell_exit"
    }
    PROMPT_COMMAND=(__oshell_status "${PROMPT_COMMAND[@]}" __oshell_prompt)
    PS0=$'\e]2;@MARKER@:busy\a'"${PS0-}"
else
    PROMPT_COMMAND="${PROMPT_COMMAND-}"$'\n__oshell_cwd'
fi
"#;
    [REPORT, script].concat().replace("@MARKER@", marker)
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

// zsh reads .zshenv before its normal login and interactive startup files.
// Restore ZDOTDIR immediately so all remaining files come from the user's setup.
fn zsh(marker: &str) -> String {
    let init = r#"
__oshell_tmp=$OSHELL_INIT_DIR
unset OSHELL_INIT_DIR
if [[ -n $OSHELL_OLD_ZDOTDIR ]]; then export ZDOTDIR=$OSHELL_OLD_ZDOTDIR; else unset ZDOTDIR; fi
unset OSHELL_OLD_ZDOTDIR
if [[ $__oshell_tmp == /tmp/oshell-zsh.???????? ]]; then
    command rm -f -- "$__oshell_tmp/.zshenv"
    command rmdir -- "$__oshell_tmp"
fi
unset __oshell_tmp
[[ ! -r ${ZDOTDIR:-$HOME}/.zshenv ]] || source "${ZDOTDIR:-$HOME}/.zshenv"
"#;
    let source = [init, REPORT, "\nprecmd_functions+=(__oshell_cwd)\n"]
        .concat()
        .replace("@MARKER@", marker);
    format!(
        r#"d=$(mktemp -d /tmp/oshell-zsh.XXXXXXXX) || exec "$SHELL" -i
printf '%s' {} > "$d/.zshenv" || exec "$SHELL" -i
export OSHELL_INIT_DIR="$d" OSHELL_OLD_ZDOTDIR="${{ZDOTDIR-}}" ZDOTDIR="$d"
exec "$SHELL" "$@""#,
        quote(&source)
    )
}

fn fish(marker: &str) -> String {
    r#"function __oshell_cwd --on-event fish_prompt
    if not set -q __oshell_previous_dir; or test "$__oshell_previous_dir" != "$PWD"
        set -g __oshell_previous_dir "$PWD"
        printf '\033]2;@MARKER@:cwd:%s:end\007' (printf '%s' "$PWD" | command od -An -v -tx1 | command tr -d '[:space:]')
    end
end"#.replace("@MARKER@", marker)
}

// POSIX interactive sh reads ENV instead of an rcfile. The wrapper is
// private to this login and removes itself before loading the user's ENV.
fn posix_shell(marker: &str) -> String {
    let init = r#"
case "${OSHELL_INIT_FILE-}" in /tmp/oshell-sh.????????) command rm -f -- "$OSHELL_INIT_FILE";; esac
unset OSHELL_INIT_FILE
if [ -n "${OSHELL_OLD_ENV-}" ]; then
    ENV=$OSHELL_OLD_ENV
    export ENV
    [ ! -r "$ENV" ] || . "$ENV"
else
    unset ENV
fi
unset OSHELL_OLD_ENV
__oshell_pwd() {
    printf '\033]2;@MARKER@:cwd:%s:end\007' "$(printf '%s' "$PWD" | command od -An -v -tx1 | command tr -d '[:space:]')"
}
PS1='$(__oshell_pwd)'"$PS1"
"#;
    format!(
        r#"f=$(mktemp /tmp/oshell-sh.XXXXXXXX) || exec "$SHELL" "$@"
printf '%s' {} > "$f" || exec "$SHELL" "$@"
export OSHELL_INIT_FILE="$f" OSHELL_OLD_ENV="${{ENV-}}" ENV="$f"
exec "$SHELL" "$@""#,
        quote(&init.replace("@MARKER@", marker))
    )
}

pub(super) fn local_args(shell: &str, marker: &str) -> Option<Vec<String>> {
    match shell {
        "zsh" => Some(vec!["-c".into(), zsh(marker), "oshell".into(), "-i".into()]),
        "fish" => Some(vec!["-C".into(), fish(marker)]),
        "pwsh" | "pwsh.exe" | "powershell" | "powershell.exe" => Some(vec![
            "-NoExit".into(), "-Command".into(),
            r#"$global:__oshell_prompt = $function:prompt
function global:prompt {
    $result = & $global:__oshell_prompt
    if ($PWD.Provider.Name -eq 'FileSystem') {
        $hex = [BitConverter]::ToString([Text.Encoding]::UTF8.GetBytes($PWD.ProviderPath)).Replace('-', '')
        [Console]::Write("$([char]27)]2;@MARKER@:cwd:${hex}:end`a")
    }
    "$result$([char]27)]2;@MARKER@:completion-ready`a"
}"#.replace("@MARKER@",marker)
        ]),
        "sh" | "dash" | "ash" | "ksh" => Some(vec![
            "-c".into(),
            posix_shell(marker),
            "oshell".into(),
            "-i".into(),
        ]),
        _ => None,
    }
}

pub(crate) fn login_command(marker: &str) -> String {
    // A remote SSH login does not normally accept custom SendEnv variables.
    // Pass only generated setup code and the session marker, never a path.
    let profile = r#"
[[ ! -r /etc/profile ]] || source /etc/profile
for __oshell_rc in ~/.bash_profile ~/.bash_login ~/.profile ~/.bashrc; do
    if [[ -r $__oshell_rc ]]; then source "$__oshell_rc"; break; fi
done
unset __oshell_rc
"#;
    let launch = r#"rc=$1; shift; exec "$SHELL" --rcfile <(printf '%s' "$rc") -i"#;
    let wrapper = format!(
        r#"__oshell_kernel=$(command uname -s 2>/dev/null)
__oshell_distro=''
if [ "$__oshell_kernel" = Linux ]; then
    __oshell_release=/etc/os-release
    [ -r "$__oshell_release" ] || __oshell_release=/usr/lib/os-release
    __oshell_distro=$(command sed -n 's/^ID=//p' "$__oshell_release" 2>/dev/null | command head -n 1 | command tr -cd '[:alnum:]_.-')
fi
printf '\033]2;{marker}:system:%s:%s\007' "$__oshell_kernel" "$__oshell_distro"
unset __oshell_kernel __oshell_distro __oshell_release
SHELL=${{SHELL:-/bin/sh}}
export SHELL
case "${{SHELL##*/}}" in
bash) exec "$SHELL" -c {} oshell {} ;;
zsh) set -- -il
{} ;;
fish) exec "$SHELL" -il -C {} ;;
sh|dash|ash|ksh) set -- -il
{} ;;
*) exec "${{SHELL:-/bin/sh}}" -l ;;
esac"#,
        quote(launch),
        quote(&format!("{profile}{}", bash(marker))),
        zsh(marker),
        quote(&fish(marker)),
        posix_shell(marker)
    );
    format!("exec sh -c {}", quote(&wrapper))
}

pub(crate) fn parse(payload: &str, remote: bool) -> Option<String> {
    let encoded = payload.strip_suffix(":end")?;
    if !remote
        && cfg!(windows)
        && let Some(dir) = encoded.strip_prefix("win:")
    {
        return (std::path::Path::new(dir).is_absolute() && !dir.chars().any(char::is_control))
            .then(|| dir.to_owned());
    }
    let (pairs, remainder) = encoded.as_bytes().as_chunks::<2>();
    if pairs.is_empty() || pairs.len() > 4096 || !remainder.is_empty() {
        return None;
    }
    let bytes = pairs
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect::<Option<Vec<_>>>()?;
    let path = String::from_utf8(bytes).ok()?;
    let absolute = if remote {
        path.starts_with('/')
    } else {
        std::path::Path::new(&path).is_absolute()
    };
    (absolute && !path.chars().any(char::is_control)).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_absolute_paths_are_accepted() {
        assert_eq!(parse("2f61203b62:end", true).as_deref(), Some("/a ;b"));
        for bad in [
            "2f61", "61:end", "2f00:end", "2f0a:end", "2f0:end", "2fff:end", "zz:end",
        ] {
            assert!(parse(bad, true).is_none());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn visible_command_reports_real_exit_status_without_replacing_user_prompt_hook() {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let root = tempfile::tempdir().unwrap();
        let mut rcfile = tempfile::NamedTempFile::new().unwrap();
        // Reproduce an existing user PROMPT_COMMAND that checks the last status.
        rcfile
            .write_all(
                br#"PROMPT_COMMAND='printf "user-status=%s\n" "$?"'
"#,
            )
            .unwrap();
        rcfile
            .write_all(bash("visible-fixture").as_bytes())
            .unwrap();
        let mut child = Command::new("/bin/bash")
            .arg("--rcfile")
            .arg(rcfile.path())
            .arg("-i")
            .env("HOME", root.path())
            .env_remove("BASH_ENV")
            .env_remove("PROMPT_COMMAND")
            .current_dir(root.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "false\ntrue\nexit 0").unwrap();
        let output = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains("visible-fixture:status:1\x07"),
            "{stdout:?}"
        );
        assert!(
            stdout.contains("visible-fixture:status:0\x07"),
            "{stdout:?}"
        );
        assert!(stdout.contains("user-status=1"), "{stdout:?}");
        assert!(stdout.contains("user-status=0"), "{stdout:?}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn interactive_shell_reports_actual_changes_with_local_and_ssh_startup() {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let root = tempfile::tempdir().unwrap();
        let name = "测试 ; $(false) 'x' ";
        let sub = root.path().join(name);
        std::fs::create_dir(&sub).unwrap();
        for (program, remote) in [
            ("/bin/bash", false),
            ("/bin/bash", true),
            ("/bin/sh", false),
            ("/bin/sh", true),
        ] {
            let mut shell = Command::new(program);
            let mut rcfile = tempfile::NamedTempFile::new().unwrap();
            if remote {
                shell.args(["-c", &login_command("test-hook")]);
            } else if program == "/bin/sh" {
                shell.args(local_args("sh", "test-hook").unwrap());
            } else {
                rcfile.write_all(bash("test-hook").as_bytes()).unwrap();
                shell.arg("--rcfile").arg(rcfile.path()).arg("-i");
            }
            let mut child = shell
                .env("SHELL", program)
                .env("HOME", root.path())
                .env_remove("ENV")
                .env_remove("PROMPT_COMMAND")
                .env_remove("BASH_ENV")
                .current_dir(root.path())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            writeln!(
                child.stdin.take().unwrap(),
                "cd -- {}\ncd missing-dir\ncd -\nexit 0",
                quote(name)
            )
            .unwrap();
            let output = child.wait_with_output().unwrap();
            // dash expands PS1 on stderr; Bash runs PROMPT_COMMAND on stdout.
            let out = if program == "/bin/sh" {
                &output.stderr
            } else {
                &output.stdout
            };
            let out = String::from_utf8_lossy(out);
            let paths: Vec<_> = out
                .split("test-hook:cwd:")
                .skip(1)
                .filter_map(|part| parse(part.split('\x07').next()?, remote))
                .map(std::path::PathBuf::from)
                .collect();
            let mut paths = paths;
            paths.dedup();
            assert_eq!(
                paths,
                [root.path(), sub.as_path(), root.path()],
                "remote={remote} {:?}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}
