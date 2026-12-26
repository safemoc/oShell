mod sync;

use std::process::ExitCode;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [] => sync::start_service(None).await,
        [cmd, path] if cmd == "--config" => sync::start_service(Some(path.as_ref())).await,
        [cmd] if cmd == "setup" => sync::setup_default(),
        [cmd, path] if cmd == "setup" => sync::setup(path.as_ref()),
        [cmd, path] if cmd == "provision" => sync::provision(path.as_ref()),
        _ => Err(
            "Usage: oshell-server [--config ENV_FILE | setup [NEW_ENV_FILE] | provision NEW_ENV_FILE]",
        ),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("oShell Server: {error}");
            ExitCode::FAILURE
        }
    }
}
