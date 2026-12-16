use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use reviu_core::app::performance::{Metric, PerformanceSample};
use zgx::compose::View;
use zgx_script::{ScriptHost, Shared, Value};

pub(crate) const KEY: &str = "app.performance";

const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
const PS_PATH: &str = "/bin/ps";

#[derive(Clone)]
pub(crate) struct Performance {
    inner: Rc<Inner>,
}

struct Inner {
    shared: Shared,
    state: RefCell<State>,
    sampling: Cell<bool>,
    activity: Cell<bool>,
    startup_remaining: Cell<u8>,
    idle_request: Cell<bool>,
}

struct State {
    sample: PerformanceSample,
    metrics: Vec<Metric>,
    pending_process: Option<(Option<f64>, Option<u64>)>,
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
            inner: Rc::new(Inner {
                shared,
                state: RefCell::new(State {
                    sample,
                    metrics,
                    pending_process: None,
                }),
                sampling: Cell::new(false),
                activity: Cell::new(false),
                // The first sample has RSS; CPU needs two readings.
                startup_remaining: Cell::new(2),
                idle_request: Cell::new(false),
            }),
        }
    }

    pub(crate) fn observe_input(&self, view: View) -> View {
        let performance = self.clone();
        view.on_document_event(move |_| performance.note_input())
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

    pub(crate) async fn sample(&self, runtime: zgx::reactive::Runtime) {
        if !platform_supported() || self.inner.sampling.replace(true) {
            return;
        }
        let _guard = SamplingGuard(&self.inner.sampling);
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
            self.request_idle_if_needed(&runtime);
            zgx::timer::sleep(SAMPLE_INTERVAL).await;
        }
    }

    fn update(&self, apply: impl FnOnce(&mut PerformanceSample)) {
        {
            let mut state = self.inner.state.borrow_mut();
            apply(&mut state.sample);
        }
        self.publish();
    }

    pub(crate) fn update_process(&self, cpu_percent: Option<f64>, memory_bytes: Option<u64>) {
        let active = self.inner.activity.replace(false);
        let remaining = self.inner.startup_remaining.get();
        let reading = (cpu_percent, memory_bytes);
        let previous = self
            .inner
            .state
            .borrow_mut()
            .pending_process
            .replace(reading);
        if remaining > 0 && memory_bytes.is_some() {
            self.inner.startup_remaining.set(if cpu_percent.is_some() {
                0
            } else {
                remaining - 1
            });
        }
        if remaining > 0 || active {
            self.publish_pending_process();
        } else if previous.is_none() {
            self.inner.idle_request.set(true);
        }
    }

    fn note_input(&self) {
        if !self.inner.activity.replace(true) {
            self.publish_pending_process();
        }
    }

    fn request_idle_if_needed(&self, runtime: &zgx::reactive::Runtime) {
        if self.inner.idle_request.replace(false) {
            zgx::idle::request(runtime);
        }
    }

    fn publish_pending_process(&self) {
        let pending = self.inner.state.borrow_mut().pending_process.take();
        let Some((cpu_percent, memory_bytes)) = pending else {
            return;
        };
        self.update(|sample| {
            sample.cpu_percent = cpu_percent;
            sample.memory_bytes = memory_bytes;
        });
    }

    fn publish(&self) {
        let mut state = self.inner.state.borrow_mut();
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
        let _ = self.inner.shared.upsert("key", changed);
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

    fn performance() -> (Performance, zgx::reactive::Runtime, ScriptHost) {
        let runtime = zgx::reactive::Runtime::new();
        let host = ScriptHost::inline(&runtime, "performance", "return ui.column {}");
        let performance = Performance::new(&host);
        (performance, runtime, host)
    }

    fn metric(performance: &Performance, key: &str) -> String {
        performance.inner.shared.with_untracked(|value| {
            let Value::List(rows) = value else {
                return String::new();
            };
            rows.iter()
                .find(|row| {
                    matches!(
                        row.field("key"),
                        Some(Value::Str(found)) if found.as_ref() == key
                    )
                })
                .and_then(|row| row.field("value"))
                .and_then(|value| match value {
                    Value::Str(text) => Some(text.as_ref().to_owned()),
                    _ => None,
                })
                .unwrap_or_default()
        })
    }

    #[test]
    fn process_samples_publish_on_launch_then_wait_for_input() {
        let (performance, _runtime, _host) = performance();
        assert_eq!(metric(&performance, "cpu_percent"), "—");
        assert_eq!(metric(&performance, "memory_bytes"), "—");

        performance.update_process(None, None);
        performance.update_process(None, Some(100 * 1024 * 1024));
        assert_eq!(metric(&performance, "cpu_percent"), "—");
        assert_eq!(metric(&performance, "memory_bytes"), "100.0 MiB");

        performance.update_process(Some(12.0), Some(120 * 1024 * 1024));
        assert_eq!(metric(&performance, "cpu_percent"), "12.0 %");
        assert_eq!(metric(&performance, "memory_bytes"), "120.0 MiB");

        let published = performance.inner.shared.version();
        performance.update_process(Some(40.0), Some(140 * 1024 * 1024));
        performance.update_process(Some(55.0), Some(160 * 1024 * 1024));
        assert_eq!(performance.inner.shared.version(), published);
        assert_eq!(metric(&performance, "cpu_percent"), "12.0 %");
        assert_eq!(metric(&performance, "memory_bytes"), "120.0 MiB");

        performance.note_input();
        assert_eq!(metric(&performance, "cpu_percent"), "55.0 %");
        assert_eq!(metric(&performance, "memory_bytes"), "160.0 MiB");
        let resumed = performance.inner.shared.version();
        performance.note_input();
        assert_eq!(performance.inner.shared.version(), resumed);
        assert_eq!(metric(&performance, "cpu_percent"), "55.0 %");

        performance.update_process(Some(65.0), Some(180 * 1024 * 1024));
        assert_eq!(metric(&performance, "cpu_percent"), "65.0 %");
        let settled = performance.inner.shared.version();
        performance.update_process(Some(75.0), Some(200 * 1024 * 1024));
        assert_eq!(performance.inner.shared.version(), settled);
        assert_eq!(metric(&performance, "cpu_percent"), "65.0 %");
    }

    #[test]
    fn settling_idle_asks_the_host_for_a_trim_once() {
        let (performance, runtime, _host) = performance();
        performance.update_process(None, Some(100 * 1024 * 1024));
        performance.update_process(Some(12.0), Some(120 * 1024 * 1024));
        performance.update_process(Some(20.0), Some(140 * 1024 * 1024));
        performance.request_idle_if_needed(&runtime);
        assert!(zgx::idle::take_request(&runtime));

        performance.update_process(Some(30.0), Some(150 * 1024 * 1024));
        performance.request_idle_if_needed(&runtime);
        assert!(!zgx::idle::take_request(&runtime));
    }

    #[test]
    fn diff_and_syntax_timings_publish_without_input() {
        let (performance, _runtime, _host) = performance();
        performance.update_process(Some(12.0), Some(120 * 1024 * 1024));
        performance.update_process(Some(20.0), Some(130 * 1024 * 1024));
        assert_eq!(metric(&performance, "cpu_percent"), "12.0 %");

        performance.record_diff(Duration::from_millis(12));
        performance.record_syntax(Duration::ZERO);
        assert_eq!(metric(&performance, "diff_ms"), "12.0 ms");
        assert_eq!(metric(&performance, "syntax_ms"), "0.0 ms");

        performance.reset();
        assert_eq!(metric(&performance, "diff_ms"), "—");
        assert_eq!(metric(&performance, "syntax_ms"), "—");
    }

    #[test]
    fn document_input_flushes_pending_process_sample_and_unmount_stops_it() {
        use zgx::compose::prelude::*;
        use zgx::input::{InputEvent, Key, Modifiers, PointerButton};
        use zgx::widgets::Ui;

        let (performance, runtime, _host) = performance();
        performance.update_process(None, Some(50 * 1024 * 1024));
        performance.update_process(Some(10.0), Some(60 * 1024 * 1024));
        performance.update_process(Some(20.0), Some(70 * 1024 * 1024));
        assert_eq!(metric(&performance, "cpu_percent"), "10.0 %");

        let mut ui = Ui::with_runtime(runtime, 200., 100.);
        let view = ui.mount(performance.observe_input(div().size(200., 100.)));
        ui.prepare_frame();

        ui.dispatch(InputEvent::Scroll {
            x: 10.,
            y: 10.,
            delta_x: 0.,
            delta_y: 4.,
        });
        assert_eq!(metric(&performance, "cpu_percent"), "20.0 %");

        performance.update_process(Some(30.0), Some(80 * 1024 * 1024));
        assert_eq!(metric(&performance, "cpu_percent"), "30.0 %");
        performance.update_process(Some(40.0), Some(90 * 1024 * 1024));
        assert_eq!(metric(&performance, "cpu_percent"), "30.0 %");
        ui.dispatch(InputEvent::KeyDown {
            key: Key::Escape,
            modifiers: Modifiers::default(),
            repeat: false,
        });
        assert_eq!(metric(&performance, "cpu_percent"), "40.0 %");

        performance.update_process(Some(50.0), Some(100 * 1024 * 1024));
        performance.update_process(Some(60.0), Some(110 * 1024 * 1024));
        ui.dispatch(InputEvent::PointerDown {
            x: 10.,
            y: 10.,
            button: PointerButton::Primary,
        });
        assert_eq!(metric(&performance, "cpu_percent"), "60.0 %");

        performance.update_process(Some(70.0), Some(120 * 1024 * 1024));
        performance.update_process(Some(80.0), Some(130 * 1024 * 1024));
        view.unmount();
        ui.prepare_frame();
        ui.dispatch(InputEvent::KeyDown {
            key: Key::Escape,
            modifiers: Modifiers::default(),
            repeat: false,
        });
        assert_eq!(metric(&performance, "cpu_percent"), "70.0 %");
        assert_eq!(metric(&performance, "memory_bytes"), "120.0 MiB");
    }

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
