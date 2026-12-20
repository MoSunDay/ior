//! Entry point for `ior-daemon` (standalone pure-Rust Linux IME daemon).

use std::env;
use std::process::ExitCode;

use ior_linux_daemon::cli::{self, CliCommand};

#[cfg(target_os = "linux")]
fn run_linux_command(cmd: CliCommand) -> ExitCode {
    use ior_linux_daemon::{ctl_ipc, daemon_run};

    match cmd {
        CliCommand::Run(cfg) => daemon_run::run_daemon(cfg),
        CliCommand::Doctor => {
            let sock = ctl_ipc::default_socket_path();
            let rep = ctl_ipc::collect_doctor_report(&sock);
            print!("{}", ctl_ipc::format_doctor_text(&rep));
            ExitCode::SUCCESS
        }
        CliCommand::Status => run_ctl("status"),
        CliCommand::Reload => run_ctl("reload"),
        CliCommand::Toggle => run_ctl("toggle"),
        CliCommand::Help | CliCommand::Version => ExitCode::SUCCESS,
    }
}

#[cfg(target_os = "linux")]
fn run_ctl(cmd: &str) -> ExitCode {
    use ior_linux_daemon::ctl_ipc;

    let sock = ctl_ipc::default_socket_path();
    match ctl_ipc::send_ctl_command(&sock, cmd) {
        Ok(reply) => {
            println!("{reply}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("ior-daemon: {err}");
            ExitCode::from(1)
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn run_linux_command(_cmd: CliCommand) -> ExitCode {
    eprintln!("ior-daemon: Linux runtime is only supported on target_os = \"linux\"");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    match cli::parse_args(env::args().skip(1)) {
        Ok(CliCommand::Help) => {
            print!("{}", cli::usage_text());
            ExitCode::SUCCESS
        }
        Ok(CliCommand::Version) => {
            println!("{}", cli::version_text());
            ExitCode::SUCCESS
        }
        Ok(cmd) => run_linux_command(cmd),
        Err(msg) => {
            eprintln!("ior-daemon: {msg}\n\n{}", cli::usage_text());
            ExitCode::from(2)
        }
    }
}
