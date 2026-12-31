use anyhow::{Context as _, Result, ensure};
use bc_proto::machines::Load;

#[cfg(target_os = "linux")]
fn counters() -> Result<(u64, u64, u32)> {
    let stat = std::fs::read_to_string("/proc/stat")?;
    let mut lines = stat.lines();
    let ticks = lines
        .next()
        .context("Missing CPU counters")?
        .split_ascii_whitespace()
        .skip(1)
        .take(8)
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(ticks.len() >= 5, "Incomplete CPU counters");
    let cpus = lines.take_while(|line| line.starts_with("cpu")).count();
    Ok((ticks.iter().sum(), ticks[3] + ticks[4], cpus.try_into()?))
}

#[cfg(target_os = "linux")]
pub fn sample() -> Result<Load> {
    let (start, idle, _) = counters()?;
    std::thread::sleep(std::time::Duration::from_millis(200));
    let (end, rest, cpus) = counters()?;
    ensure!(
        end > start && rest >= idle && rest - idle <= end - start,
        "CPU counters changed during the sample"
    );
    let mem = std::fs::read_to_string("/proc/meminfo")?;
    let bytes = |key: &str| -> Result<u64> {
        let kb = mem
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|s| s.split_whitespace().next())
            .context("Missing memory counters")?;
        Ok(kb.parse::<u64>()? * 1024)
    };
    Ok(Load {
        cpus,
        busy: 100. * (1. - (rest - idle) as f64 / (end - start) as f64),
        available: bytes("MemAvailable:")?,
        total: bytes("MemTotal:")?,
    })
}

#[cfg(target_os = "macos")]
pub fn sample() -> Result<Load> {
    let read = |exe: &str, args: &[&str]| -> Result<String> {
        let result = std::process::Command::new(exe)
            .env("LC_ALL", "C")
            .args(args)
            .output()?;
        ensure!(result.status.success(), "Could not read {exe}");
        Ok(String::from_utf8(result.stdout)?.trim().into())
    };
    let top = read("/usr/bin/top", &["-l", "2", "-s", "1", "-n", "0"])?;
    let idle = top
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("CPU usage:"))
        .and_then(|s| s.strip_suffix("% idle"))
        .and_then(|s| s.split_whitespace().last())
        .context("Missing CPU usage")?
        .parse::<f64>()?;
    let memory = read("/usr/bin/vm_stat", &[])?;
    let pages = |key: &str| -> Result<u64> {
        Ok(memory
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .context("Missing page count")?
            .trim()
            .trim_end_matches('.')
            .parse()?)
    };
    let sys = |name: &str| read("/usr/sbin/sysctl", &["-n", name]);
    let available =
        (pages("Pages free:")? + pages("Pages inactive:")? + pages("Pages speculative:")?)
            * sys("hw.pagesize")?.parse::<u64>()?;
    Ok(Load {
        cpus: sys("hw.logicalcpu")?.parse()?,
        busy: 100. - idle,
        available,
        total: sys("hw.memsize")?.parse()?,
    })
}

#[test]
fn machines_sample_cpu_and_memory_on_request() {
    let load = sample().unwrap();
    assert!(load.cpus > 0 && (0.0..=100.).contains(&load.busy));
    assert!(load.total > 0 && load.total >= load.available);
}
