use crate::Daemon;
use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Deserialize, PartialEq)]
pub struct Gpu {
    adapter: String,
    software: bool,
}

pub struct Launch {
    pub gpu: Gpu,
    pub first_frame_ms: f64,
    pub window_mb: f64,
    pub daemon_mb: f64,
}

#[derive(Serialize, Deserialize)]
struct Frames {
    #[serde(skip_serializing)]
    step: String,
    draws: usize,
    p50_ms: Option<f64>,
    p95_ms: Option<f64>,
    max_ms: Option<f64>,
}

impl Frames {
    fn parse(line: &str, expected: &str) -> Result<Self> {
        let frames: Self = serde_json::from_str(line)?;
        ensure!(frames.step == expected, "expected {expected} timings");
        let valid = match (frames.draws, frames.p50_ms, frames.p95_ms, frames.max_ms) {
            (0, None, None, None) => expected == "idle",
            (n, Some(p50), Some(p95), Some(max)) => n > 0 && 0. <= p50 && p50 <= p95 && p95 <= max,
            _ => false,
        };
        ensure!(valid, "invalid {expected} timings");
        Ok(frames)
    }
}

#[derive(Serialize)]
struct Limits {
    first_frame_p50_ms: f64,
    total_rss_p50_mb: f64,
    draw_p95_ms: Option<f64>,
    paste_ms: f64,
    idle_draws: usize,
}

const GPU: Limits = Limits {
    first_frame_p50_ms: 200.,
    total_rss_p50_mb: 150.,
    draw_p95_ms: Some(5.5),
    paste_ms: 100.,
    idle_draws: 0,
};

const SOFTWARE: Limits = Limits {
    first_frame_p50_ms: 500.,
    total_rss_p50_mb: 230.,
    draw_p95_ms: None,
    paste_ms: 1000.,
    idle_draws: 0,
};

pub struct Draws {
    rows: u64,
    idle_seconds: usize,
    frames: [(&'static str, Frames); 6],
    /// From the key press until a sent screenshot is in the conversation.
    paste_ms: f64,
}

impl Draws {
    pub fn parse(log: &str, idle_seconds: usize) -> Result<Self> {
        let mut lines = log.lines();
        let mut next = || {
            lines
                .next()
                .context("the window did not finish the benchmark")
        };
        Frames::parse(next()?, "key")?;
        let idle = Frames::parse(next()?, "idle")?;
        let down = Frames::parse(next()?, "scroll").context("sidebar down scroll")?;
        let up = Frames::parse(next()?, "scroll").context("sidebar up scroll")?;
        let load: serde_json::Value = serde_json::from_str(next()?)?;
        let rows = load["items"].as_u64().context("missing thread length")?;
        ensure!(
            load["step"] == "load" && load["thread"] == 10 && load["threads"] == 1000,
            "expected thread 10 in a sidebar of 1,000 threads"
        );
        ensure!(rows >= 10_000, "thread 10 only loaded {rows} items");
        let thread = Frames::parse(next()?, "scroll").context("thread scroll")?;
        let stream = Frames::parse(next()?, "send")?;
        let paste: serde_json::Value = serde_json::from_str(next()?)?;
        ensure!(paste["step"] == "paste", "expected a pasted picture");
        let paste_ms = paste["ms"].as_f64().context("missing time of the paste")?;
        Frames::parse(next()?, "key")?;
        let pictures = Frames::parse(next()?, "scroll").context("pictures scroll")?;
        ensure!(lines.next().is_none(), "unexpected benchmark output");
        Ok(Self {
            rows,
            idle_seconds,
            frames: [
                ("sidebar_down", down),
                ("sidebar_up", up),
                ("thread", thread),
                ("stream", stream),
                ("pictures", pictures),
                ("idle", idle),
            ],
            paste_ms,
        })
    }
}

pub struct Report {
    daemon: Daemon,
    cold: Launch,
    runs: usize,
    first_frame_ms: f64,
    total_mb: f64,
    window_mb: f64,
    daemon_mb: f64,
    /// Only with sample data.
    draws: Option<Draws>,
    pressure: Option<f64>,
}

impl Report {
    pub fn new(
        daemon: Daemon,
        cold: Launch,
        samples: &[Launch],
        draws: Option<Draws>,
        pressure: Option<f64>,
    ) -> Result<Self> {
        ensure!(
            samples.iter().all(|s| s.gpu == cold.gpu),
            "the renderer changed during the run"
        );
        let p50 = |f: fn(&Launch) -> f64| {
            median(samples.iter().map(f).collect()).context("no warm launches")
        };
        Ok(Self {
            daemon,
            cold,
            runs: samples.len(),
            first_frame_ms: p50(|s| s.first_frame_ms)?,
            total_mb: p50(|s| s.window_mb + s.daemon_mb)?,
            window_mb: p50(|s| s.window_mb)?,
            daemon_mb: p50(|s| s.daemon_mb)?,
            draws,
            pressure,
        })
    }

    fn limits(&self) -> Limits {
        if self.cold.gpu.software {
            SOFTWARE
        } else {
            GPU
        }
    }

    fn failures(&self) -> Vec<String> {
        let limits = self.limits();
        let mut failures = Vec::new();
        let mut check = |name: &str, value: f64, limit: f64, unit: &str| {
            if value >= limit {
                failures.push(format!("{name} is {value:.3} {unit}, limit {limit} {unit}"));
            }
        };
        check(
            "first frame p50",
            self.first_frame_ms,
            limits.first_frame_p50_ms,
            "ms",
        );
        check(
            "idle memory p50",
            self.total_mb,
            limits.total_rss_p50_mb,
            "MB",
        );
        let Some(draws) = &self.draws else {
            return failures;
        };
        check("pasted picture", draws.paste_ms, limits.paste_ms, "ms");
        for (name, frames) in &draws.frames {
            if frames.step == "idle" && frames.draws > limits.idle_draws {
                failures.push(format!(
                    "idle draws in {} s reached {}, limit {}",
                    draws.idle_seconds, frames.draws, limits.idle_draws
                ));
            } else if let (Some(limit), Some(value)) = (limits.draw_p95_ms, frames.p95_ms)
                && value > limit
            {
                let step = name.replace('_', " ");
                failures.push(format!(
                    "{step} p95 draw is {value:.3} ms, limit {limit} ms"
                ));
            }
        }
        failures
    }

    pub fn print(&self, path: Option<&Path>) -> Result<()> {
        let failures = self.failures();
        let gpu = &self.cold.gpu;
        let daemon = match self.daemon {
            Daemon::Real => "real",
            Daemon::Fake => "fake",
        };
        let draws = self.draws.as_ref().map(|d| {
            let frames: BTreeMap<_, _> = d.frames.iter().map(|(k, v)| (*k, v)).collect();
            json!({
                "threads": 1000,
                "thread_items": d.rows,
                "idle_seconds": d.idle_seconds,
                "frames": frames,
                "paste_ms": d.paste_ms,
            })
        });
        let text = serde_json::to_string_pretty(&json!({
            "daemon": daemon,
            "adapter": gpu.adapter,
            "software": gpu.software,
            "cpu_pressure_percent": self.pressure,
            "warmups": 2,
            "runs": self.runs,
            "first_frame_cold_ms": self.cold.first_frame_ms,
            "first_frame_p50_ms": self.first_frame_ms,
            "rss_p50_mb": {"window": self.window_mb, "daemon": self.daemon_mb, "total": self.total_mb},
            "draws": draws,
            "limits": self.limits(),
            "failures": failures,
        }))?;
        if let Some(path) = path {
            fs::write(path, &text).with_context(|| format!("write {}", path.display()))?;
        }
        println!("{text}");

        let pressure = self
            .pressure
            .map_or_else(|| "unknown".into(), |v| format!("{v:.1}%"));
        let state = format!(
            "CPU pressure {pressure}, software rendering {}",
            gpu.software
        );
        eprintln!("{} ({state})", gpu.adapter);
        let unit = if self.runs == 1 { "launch" } else { "launches" };
        eprintln!(
            "{} warm {unit}, {daemon} daemon, cold frame {:.1} ms",
            self.runs, self.cold.first_frame_ms
        );
        eprintln!(
            "First frame p50 {:.2} ms, RSS p50 {:.2} MB (window {:.2}, daemon {:.2})",
            self.first_frame_ms, self.total_mb, self.window_mb, self.daemon_mb
        );
        if let Some(draws) = &self.draws {
            eprintln!(
                "1,000 threads, {} items in thread 10, idle for {} s",
                draws.rows, draws.idle_seconds
            );
            eprintln!("Step              Draws     p50 ms     p95 ms     Max ms");
            let ms = |t: Option<f64>| t.map_or_else(|| "-".into(), |v| format!("{v:.3}"));
            for (name, times) in &draws.frames {
                eprintln!(
                    "{:<17}{:>6}{:>11}{:>11}{:>11}",
                    name.replace('_', " "),
                    times.draws,
                    ms(times.p50_ms),
                    ms(times.p95_ms),
                    ms(times.max_ms)
                );
            }
            eprintln!(
                "A pasted screenshot was sent after {:.1} ms",
                draws.paste_ms
            );
        }
        ensure!(
            failures.is_empty(),
            "over budget, {} ({state})",
            failures.join(", ")
        );
        Ok(())
    }
}

fn median(mut samples: Vec<f64>) -> Option<f64> {
    samples.sort_by(f64::total_cmp);
    let mid = samples.len() / 2;
    let right = *samples.get(mid)?;
    if samples.len().is_multiple_of(2) {
        Some(right.midpoint(*samples.get(mid.checked_sub(1)?)?))
    } else {
        Some(right)
    }
}

#[cfg(test)]
mod tests;
