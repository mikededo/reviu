use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use reviu_core::app::performance::{Metric, PerformanceSample};
use zgx_script::{ScriptHost, Shared, Value};

pub(crate) const KEY: &str = "app.performance";

const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
const PS_PATH: &str = "/bin/ps";

pub(crate) struct Performance {
    shared: Shared,
    state: RefCell<State>,
    sampling: Cell<bool>,
}

struct State {
    sample: PerformanceSample,
    metrics: Vec<Metric>,
}

struct SamplingGuard<'a>(&'a Cell<bool>);

impl Drop for SamplingGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl Performance {
    pub(crate) fn new(host: &ScriptHost) -> Self {
        let sample = PerformanceSample::default();
        let metrics = sample.metrics();
        let rows: Vec<Value> = metrics.iter().map(metric_value).collect();
        let shared = host.shared(KEY, Value::List(rows.into()));
        Self {
            shared,
            state: RefCell::new(State { sample, metrics }),
            sampling: Cell::new(false),
        }
    }

    pub(crate) fn reset(&self) {
        self.update(|sample| {
            sample.diff_ms = None;
            sample.syntax_ms = None;
        });
    }

    pub(crate) fn record_diff(&self, elapsed: Duration) {
        let ms = elapsed.as_secs_f64() * 1000.0;
        self.update(|sample| sample.diff_ms = Some(ms));
    }

    pub(crate) fn record_syntax(&self, elapsed: Duration) {
        let ms = elapsed.as_secs_f64() * 1000.0;
        self.update(|sample| sample.syntax_ms = Some(ms));
    }

    pub(crate) async fn sample(&self) {
        if !platform_supported() || self.sampling.replace(true) {
            return;
        }
        let _guard = SamplingGuard(&self.sampling);
        let mut previous: Option<(f64, Instant)> = None;
        loop {
            if let Some((reading, now)) = read_off_thread().await {
                let cpu_percent = previous.and_then(|(cpu_seconds, at)| {
                    let elapsed = now.saturating_duration_since(at).as_secs_f64();
                    (elapsed > 0.0 && reading.cpu_seconds >= cpu_seconds)
                        .then(|| (reading.cpu_seconds - cpu_seconds) / elapsed * 100.0)
                });
                previous = Some((reading.cpu_seconds, now));
                self.update_process(cpu_percent, Some(reading.rss_bytes));
            } else {
                previous = None;
                self.update_process(None, None);
            }
            zgx::timer::sleep(SAMPLE_INTERVAL).await;
        }
    }

    fn update(&self, apply: impl FnOnce(&mut PerformanceSample)) {
        {
            let mut state = self.state.borrow_mut();
            apply(&mut state.sample);
        }
        self.publish();
    }

    pub(crate) fn update_process(&self, cpu_percent: Option<f64>, memory_bytes: Option<u64>) {
        self.update(|sample| {
            sample.cpu_percent = cpu_percent;
            sample.memory_bytes = memory_bytes;
        });
    }

    fn publish(&self) {
        let mut state = self.state.borrow_mut();
        let next = state.sample.metrics();
        let mut changed = Vec::new();
        for (metric, old) in next.iter().zip(state.metrics.iter()) {
            if metric != old {
                changed.push(metric_value(metric));
            }
        }
        if changed.is_empty() {
            return;
        }
        state.metrics = next;
        drop(state);
        let _ = self.shared.upsert("key", changed);
    }
}

fn metric_value(metric: &Metric) -> Value {
    Value::record([
        ("key", Value::from(metric.key.as_str())),
        ("label", Value::from(metric.label.as_str())),
        ("value", Value::from(metric.value.as_str())),
        ("description", Value::from(metric.description.as_str())),
    ])
}

fn platform_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "linux"))
}

async fn read_off_thread() -> Option<(ProcessReading, Instant)> {
    let (tell, mut heard) = zgx::task::latest();
    std::thread::spawn(move || {
        let _ = tell.send(read_process_reading().map(|reading| (reading, Instant::now())));
    });
    heard.recv().await.flatten()
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ProcessReading {
    cpu_seconds: f64,
    rss_bytes: u64,
}

fn read_process_reading() -> Option<ProcessReading> {
    if !platform_supported() {
        return None;
    }
    let output = std::process::Command::new(PS_PATH)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .env("LC_NUMERIC", "C")
        .arg("-p")
        .arg(std::process::id().to_string())
        .arg("-o")
        .arg("time=,rss=")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let reading = parse_ps_output(&text)?;
    #[cfg(target_os = "linux")]
    let reading = ProcessReading {
        cpu_seconds: linux_cpu_seconds()?,
        ..reading
    };
    Some(reading)
}

// Linux ps rounds CPU time to whole seconds. With a two-second interval that
// loses all resolution below half a core.
#[cfg(target_os = "linux")]
fn linux_cpu_seconds() -> Option<f64> {
    static TICKS: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    let hz = if let Some(hz) = TICKS.get() {
        *hz
    } else {
        let out = std::process::Command::new("/usr/bin/getconf")
            .arg("CLK_TCK")
            .output()
            .ok()?;
        let hz = parse_u64(std::str::from_utf8(&out.stdout).ok()?.trim())?;
        if !out.status.success() || hz == 0 {
            return None;
        }
        *TICKS.get_or_init(|| hz as f64)
    };
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The parenthesized process name can itself contain spaces and parentheses.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    let user = parse_u64(fields.nth(11)?)?;
    let system = parse_u64(fields.next()?)?;
    Some((user + system) as f64 / hz)
}

fn parse_ps_output(output: &str) -> Option<ProcessReading> {
    let line = output.lines().find(|line| !line.trim().is_empty())?;
    let mut fields = line.split_whitespace();
    let cpu = fields.next()?;
    let rss = fields.next()?;
    if fields.next().is_some() {
        return None;
    }
    let cpu_seconds = parse_cpu_time(cpu)?;
    let rss_kib = parse_u64(rss)?;
    let rss_bytes = rss_kib.checked_mul(1024)?;
    Some(ProcessReading {
        cpu_seconds,
        rss_bytes,
    })
}

fn parse_cpu_time(text: &str) -> Option<f64> {
    let (days, clock) = match text.split_once('-') {
        Some((days, clock)) => (parse_u64(days)?, clock),
        None => (0, text),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    let seconds = match parts.as_slice() {
        [minutes, seconds] => {
            let minutes = parse_u64(minutes)?;
            let seconds = parse_seconds(seconds)?;
            if seconds >= 60.0 {
                return None;
            }
            minutes as f64 * 60.0 + seconds
        }
        [hours, minutes, seconds] => {
            let hours = parse_u64(hours)?;
            let minutes = parse_u64(minutes)?;
            let seconds = parse_seconds(seconds)?;
            if minutes >= 60 || seconds >= 60.0 {
                return None;
            }
            hours as f64 * 3600.0 + minutes as f64 * 60.0 + seconds
        }
        _ => return None,
    };
    Some(days as f64 * 86_400.0 + seconds)
}

fn parse_u64(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_seconds(text: &str) -> Option<f64> {
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (text, None),
    };
    let whole = parse_u64(whole)?;
    let mut value = whole as f64;
    if let Some(fraction) = fraction {
        if fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let mut scale = 0.1;
        for byte in fraction.bytes() {
            value += f64::from(byte - b'0') * scale;
            scale *= 0.1;
        }
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(text: &str) -> Option<ProcessReading> {
        parse_ps_output(text)
    }

    #[test]
    fn parses_mac_minutes_seconds_with_centiseconds() {
        let parsed = reading("   0:01.23  2048\n").expect("sample");
        assert!((parsed.cpu_seconds - 1.23).abs() < 1e-9);
        assert_eq!(parsed.rss_bytes, 2048 * 1024);
    }

    #[test]
    fn parses_hours() {
        let parsed = reading("01:02:03 10").expect("sample");
        assert!((parsed.cpu_seconds - 3723.0).abs() < 1e-9);
        assert_eq!(parsed.rss_bytes, 10 * 1024);
    }

    #[test]
    fn parses_days() {
        let parsed = reading("2-01:02:03 10").expect("sample");
        assert!((parsed.cpu_seconds - (2.0 * 86_400.0 + 3723.0)).abs() < 1e-9);
        assert_eq!(parsed.rss_bytes, 10 * 1024);
    }

    #[test]
    fn parses_hours_with_fraction() {
        let parsed = reading("1:02:03.50 10").expect("sample");
        assert!((parsed.cpu_seconds - 3723.5).abs() < 1e-9);
    }

    #[test]
    fn rejects_malformed_output() {
        assert_eq!(reading(""), None);
        assert_eq!(reading("not-a-time 100"), None);
        assert_eq!(reading("0:00.00 not-a-size"), None);
        assert_eq!(reading("0:00.00 10 extra"), None);
        assert_eq!(reading("1:99.00 10"), None);
        assert_eq!(parse_cpu_time("1:60:00"), None);
        assert_eq!(parse_cpu_time("1:2:3:4"), None);
        assert_eq!(parse_cpu_time("x:02"), None);
    }
}
