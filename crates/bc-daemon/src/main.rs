use std::io::Write as _;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut engines: Vec<Box<dyn bc_engine::Engine>> = vec![
        Box::new(bc_engine_claude::Claude),
        Box::new(bc_engine_codex::Codex),
    ];
    engines.extend(bc_engine_acp::engines());
    let Err(error) = bc_daemon::main(engines) else {
        return ExitCode::SUCCESS;
    };
    // One line that starts like this: the window shows it when the daemon does not come up.
    let _ = writeln!(std::io::stderr(), "Error: {error:#}");
    ExitCode::FAILURE
}
