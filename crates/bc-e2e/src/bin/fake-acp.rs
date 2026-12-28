//! Plays a recording of an agent that speaks the Agent Client Protocol. Started as "bin/kimi", it plays the one that
//! "bin/kimi.fixture" names and writes the folder that it runs in to "bin/kimi.cwd" and every line it was told to
//! "bin/kimi.told".
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::Value;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() -> Result<()> {
    let program = PathBuf::from(env::args_os().next().context("started without a name")?);
    let cwd = env::current_dir()?;
    if cwd.ends_with(Path::new("scratch").join("brief"))
        && !program.with_extension("brief_fixture").is_file()
    {
        return Ok(());
    }
    let name = fs::read_to_string(program.with_extension("fixture"))?;
    fs::write(
        program.with_extension("cwd"),
        cwd.to_str().context("invalid working directory")?,
    )?;
    if name == "silent" {
        fs::write("silent.pid", std::process::id().to_string())?;
        loop {
            std::thread::park();
        }
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bc-engine-acp/tests/fixtures")
        .join(format!("{name}.ndjson"));
    let mut told = fs::File::options()
        .create(true)
        .append(true)
        .open(program.with_extension("told"))?;
    let mut input = io::stdin().lock().lines();
    let mut output = io::stdout().lock();
    for line in BufReader::new(fs::File::open(path)?).lines() {
        let record: Value = serde_json::from_str(&line?)?;
        if let Some(expected) = record.get("in") {
            let Some(line) = input.next() else {
                return Ok(());
            };
            let line = line?;
            writeln!(told, "{line}")?;
            let line: Value = serde_json::from_str(&line)?;
            for field in ["id", "method", "result"] {
                ensure!(
                    line[field] == expected[field],
                    "{line} instead of {expected}"
                );
            }
        } else if let Some(frame) = record.get("out") {
            writeln!(output, "{frame}")?;
        } else if let Some(line) = record["out_raw"].as_str() {
            writeln!(output, "{line}")?;
        } else if let Some(line) = record["err"].as_str() {
            writeln!(io::stderr(), "{line}")?;
        } else if record.get("exit").is_some() {
            if name.starts_with("../told/") {
                for line in input {
                    writeln!(told, "{}", line?)?;
                }
            }
            return Ok(());
        }
    }
    bail!("the recording has no end")
}
