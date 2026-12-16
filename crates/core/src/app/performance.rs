const EMPTY: &str = "—";
const BYTES_PER_MIB: f64 = 1024.0 * 1024.0;

const FPS: &str = "fps";
const FRAME_MS: &str = "frame_ms";
const DROPPED_FRAMES: &str = "dropped_frames";
const INPUT_MS: &str = "input_ms";
const CPU_PERCENT: &str = "cpu_percent";
const MEMORY_BYTES: &str = "memory_bytes";
const GPU_PERCENT: &str = "gpu_percent";
const DIFF_MS: &str = "diff_ms";
const SYNTAX_MS: &str = "syntax_ms";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PerformanceSample {
    pub fps: Option<f64>,
    pub frame_ms: Option<f64>,
    pub dropped_frames: Option<u64>,
    pub input_ms: Option<f64>,
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
    pub gpu_percent: Option<f64>,
    pub diff_ms: Option<f64>,
    pub syntax_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metric {
    pub key: String,
    pub label: String,
    pub value: String,
    pub description: String,
}

impl PerformanceSample {
    pub fn metrics(&self) -> Vec<Metric> {
        vec![
            metric(
                FPS,
                "FPS",
                format_fps(self.fps),
                description(
                    "Fotogramas presentados por segundo.",
                    self.fps.is_none(),
                    "No disponible: la versión fijada de zgx no expone contadores de fotogramas presentados.",
                ),
            ),
            metric(
                FRAME_MS,
                "Fotograma",
                format_ms(self.frame_ms),
                description(
                    "Tiempo entre fotogramas presentados.",
                    self.frame_ms.is_none(),
                    "No disponible: la versión fijada de zgx no expone el tiempo de fotograma presentado.",
                ),
            ),
            metric(
                DROPPED_FRAMES,
                "Perdidos",
                format_dropped(self.dropped_frames),
                description(
                    "Fotogramas que no llegaron a presentarse.",
                    self.dropped_frames.is_none(),
                    "No disponible: la versión fijada de zgx no expone fotogramas perdidos.",
                ),
            ),
            metric(
                INPUT_MS,
                "Entrada",
                format_ms(self.input_ms),
                description(
                    "Latencia desde la entrada del usuario hasta que se muestra en pantalla.",
                    self.input_ms.is_none(),
                    "No disponible: la versión fijada de zgx no expone la latencia de entrada a pantalla.",
                ),
            ),
            metric(
                CPU_PERCENT,
                "CPU",
                format_percent(self.cpu_percent),
                "Uso de CPU del proceso Reviu, muestreado cada 2 s.".to_string(),
            ),
            metric(
                MEMORY_BYTES,
                "RAM",
                format_memory(self.memory_bytes),
                "Memoria residente del proceso Reviu, muestreada cada 2 s.".to_string(),
            ),
            metric(
                GPU_PERCENT,
                "GPU",
                format_percent(self.gpu_percent),
                description(
                    "Uso de GPU del proceso.",
                    self.gpu_percent.is_none(),
                    "No disponible: la versión fijada de zgx no expone la utilización de GPU.",
                ),
            ),
            metric(
                DIFF_MS,
                "Diff",
                format_ms(self.diff_ms),
                "Tiempo de la última carga aceptada del diff.".to_string(),
            ),
            metric(
                SYNTAX_MS,
                "Sintaxis",
                format_ms(self.syntax_ms),
                "Tiempo del último resaltado aceptado.".to_string(),
            ),
        ]
    }
}

fn metric(key: &str, label: &str, value: String, description: String) -> Metric {
    Metric {
        key: key.to_string(),
        label: label.to_string(),
        value,
        description,
    }
}

fn description(base: &str, unavailable: bool, reason: &str) -> String {
    if unavailable {
        format!("{base} {reason}")
    } else {
        base.to_string()
    }
}

fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|number| number.is_finite())
}

fn format_fps(value: Option<f64>) -> String {
    finite(value).map_or_else(|| EMPTY.to_string(), |fps| format!("{fps:.0} fps"))
}

fn format_ms(value: Option<f64>) -> String {
    finite(value).map_or_else(|| EMPTY.to_string(), |ms| format!("{ms:.1} ms"))
}

fn format_percent(value: Option<f64>) -> String {
    finite(value).map_or_else(|| EMPTY.to_string(), |percent| format!("{percent:.1} %"))
}

fn format_memory(value: Option<u64>) -> String {
    value.map_or_else(
        || EMPTY.to_string(),
        |bytes| format!("{:.1} MiB", bytes as f64 / BYTES_PER_MIB),
    )
}

fn format_dropped(value: Option<u64>) -> String {
    value.map_or_else(
        || EMPTY.to_string(),
        |count| {
            if count == 1 {
                "1 fotograma".to_string()
            } else {
                format!("{count} fotogramas")
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(sample: &PerformanceSample, key: &str) -> String {
        sample
            .metrics()
            .into_iter()
            .find(|metric| metric.key == key)
            .map(|metric| metric.value)
            .unwrap_or_default()
    }

    fn description(sample: &PerformanceSample, key: &str) -> String {
        sample
            .metrics()
            .into_iter()
            .find(|metric| metric.key == key)
            .map(|metric| metric.description)
            .unwrap_or_default()
    }

    #[test]
    fn unavailable_measurements_show_an_em_dash() {
        let metrics = PerformanceSample::default().metrics();
        assert_eq!(
            metrics.iter().map(|m| m.key.as_str()).collect::<Vec<_>>(),
            vec![
                "fps",
                "frame_ms",
                "dropped_frames",
                "input_ms",
                "cpu_percent",
                "memory_bytes",
                "gpu_percent",
                "diff_ms",
                "syntax_ms",
            ]
        );
        assert!(metrics.iter().all(|metric| metric.value == "—"));
        assert!(metrics.iter().all(|metric| !metric.label.is_empty()));
        assert!(metrics.iter().all(|metric| !metric.description.is_empty()));
    }

    #[test]
    fn unsupported_metrics_explain_the_platform_limit() {
        let sample = PerformanceSample::default();
        for key in [
            "fps",
            "frame_ms",
            "dropped_frames",
            "input_ms",
            "gpu_percent",
        ] {
            assert!(
                description(&sample, key).contains("No disponible"),
                "{key}: {}",
                description(&sample, key)
            );
        }
    }

    #[test]
    fn zero_is_a_measurement() {
        let sample = PerformanceSample {
            fps: Some(0.0),
            frame_ms: Some(0.0),
            dropped_frames: Some(0),
            input_ms: Some(0.0),
            cpu_percent: Some(0.0),
            memory_bytes: Some(0),
            gpu_percent: Some(0.0),
            diff_ms: Some(0.0),
            syntax_ms: Some(0.0),
        };
        assert_eq!(value(&sample, "fps"), "0 fps");
        assert_eq!(value(&sample, "frame_ms"), "0.0 ms");
        assert_eq!(value(&sample, "dropped_frames"), "0 fotogramas");
        assert_eq!(value(&sample, "input_ms"), "0.0 ms");
        assert_eq!(value(&sample, "cpu_percent"), "0.0 %");
        assert_eq!(value(&sample, "memory_bytes"), "0.0 MiB");
        assert_eq!(value(&sample, "gpu_percent"), "0.0 %");
        assert_eq!(value(&sample, "diff_ms"), "0.0 ms");
        assert_eq!(value(&sample, "syntax_ms"), "0.0 ms");
    }

    #[test]
    fn units_belong_to_the_formatted_value() {
        let sample = PerformanceSample {
            fps: Some(59.6),
            frame_ms: Some(16.67),
            dropped_frames: Some(3),
            input_ms: Some(12.34),
            cpu_percent: Some(24.56),
            memory_bytes: Some(157_286_400),
            gpu_percent: Some(8.91),
            diff_ms: Some(123.45),
            syntax_ms: Some(12.34),
        };
        assert_eq!(value(&sample, "fps"), "60 fps");
        assert_eq!(value(&sample, "frame_ms"), "16.7 ms");
        assert_eq!(value(&sample, "dropped_frames"), "3 fotogramas");
        assert_eq!(value(&sample, "input_ms"), "12.3 ms");
        assert_eq!(value(&sample, "cpu_percent"), "24.6 %");
        assert_eq!(value(&sample, "memory_bytes"), "150.0 MiB");
        assert_eq!(value(&sample, "gpu_percent"), "8.9 %");
        assert_eq!(value(&sample, "diff_ms"), "123.5 ms");
        assert_eq!(value(&sample, "syntax_ms"), "12.3 ms");
        assert_eq!(
            description(&sample, "cpu_percent"),
            "Uso de CPU del proceso Reviu, muestreado cada 2 s."
        );
    }

    #[test]
    fn one_dropped_frame_uses_the_singular_unit() {
        let sample = PerformanceSample {
            dropped_frames: Some(1),
            ..PerformanceSample::default()
        };
        assert_eq!(value(&sample, "dropped_frames"), "1 fotograma");
    }

    #[test]
    fn non_finite_numbers_are_unavailable() {
        let sample = PerformanceSample {
            cpu_percent: Some(f64::NAN),
            diff_ms: Some(f64::INFINITY),
            ..PerformanceSample::default()
        };
        assert_eq!(value(&sample, "cpu_percent"), "—");
        assert_eq!(value(&sample, "diff_ms"), "—");
    }
}
