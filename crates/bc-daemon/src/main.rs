use std::io::Write as _;
use std::process::ExitCode;

fn main() -> ExitCode {
    let Err(error) = bc_daemon::main(vec![
        Box::new(bc_engine_claude::Claude),
        Box::new(bc_engine_codex::Codex),
    ]) else {
        return ExitCode::SUCCESS;
    };
    // One line that starts like this: the window shows it when the daemon does not come up.
    let _ = writeln!(std::io::stderr(), "Error: {error:#}");
    ExitCode::FAILURE
}
