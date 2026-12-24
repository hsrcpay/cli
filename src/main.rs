use std::process::ExitCode;
use std::sync::Arc;

use hsrcpay_cli::env::Env;
use hsrcpay_cli::router;
use hsrcpay_cli::terminal::SystemTerminal;

#[tokio::main]
async fn main() -> ExitCode {
    // Answers the shell on Tab and exits; must run before anything prints.
    clap_complete::CompleteEnv::with_factory(router::root_command).complete();

    hsrcpay_cli::run(std::env::args_os().collect(), Env::from_process(), Arc::new(SystemTerminal)).await
}
