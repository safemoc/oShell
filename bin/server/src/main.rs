mod sync;

use std::process::ExitCode;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [] => sync::run().await,
        [cmd, path] if cmd == "provision" => sync::provision(path.as_ref()),
        _ => Err("Usage: oshell-server [provision NEW_ENV_FILE]"),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("oShell Server: {error}");
            ExitCode::FAILURE
        }
    }
}
