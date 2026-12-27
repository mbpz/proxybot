//! Redacted diagnostics, latency telemetry and atomic status-file writer.
//!
//! Every event, error, crash note and status JSON string passes through
//! [`crate::redaction::RedactedText`]/[`redact_text`]. No draft/body content is written to the
//! status file; only byte counts and non-sensitive telemetry survive.

use crate::redaction::{RedactedText, redact_text};
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_DIAGNOSTIC_EVENTS: usize = 64;
const MAX_LATENCY_SAMPLES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagLevel {
    Info,
    Success,
    Warning,
    Error,
}

impl DiagLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Success => "ok",
            Self::Warning => "warn",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticEvent {
    pub seq: u64,
    pub level: DiagLevel,
    pub text: RedactedText,
}

#[derive(Debug, Default)]
pub struct DiagnosticsState {
    events: VecDeque<DiagnosticEvent>,
    next_seq: u64,
    crash: Option<RedactedText>,
    copy_count: u64,
}

impl DiagnosticsState {
    pub fn push(&mut self, level: DiagLevel, text: impl AsRef<str>) {
        let event = DiagnosticEvent {
            seq: self.next_seq,
            level,
            text: RedactedText::new(text),
        };
        self.next_seq = self.next_seq.saturating_add(1);
        if self.events.len() >= MAX_DIAGNOSTIC_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    #[cfg(test)]
    pub fn record_crash(&mut self, raw: impl AsRef<str>) {
        let redacted = RedactedText::new(raw);
        self.push(DiagLevel::Error, format!("crash: {redacted}"));
        self.crash = Some(redacted);
    }

    pub fn mark_copied(&mut self) {
        self.copy_count = self.copy_count.saturating_add(1);
    }

    pub fn copy_count(&self) -> u64 {
        self.copy_count
    }

    pub fn crash_redacted(&self) -> bool {
        self.crash.is_some()
    }

    pub fn crash(&self) -> Option<&RedactedText> {
        self.crash.as_ref()
    }

    pub fn events(&self) -> &VecDeque<DiagnosticEvent> {
        &self.events
    }

    pub fn render(&self, summary: impl AsRef<str>) -> String {
        let summary = RedactedText::new(summary);
        let mut out = String::new();
        out.push_str("ProxyBot Rune shell diagnostics (redacted)\n");
        out.push_str(summary.as_str());
        if !summary.as_str().ends_with('\n') {
            out.push('\n');
        }
        if let Some(crash) = &self.crash {
            out.push_str("last_crash: ");
            out.push_str(crash.as_str());
            out.push('\n');
        }
        for event in &self.events {
            out.push_str(&format!(
                "[{}] {} {}\n",
                event.seq,
                event.level.label(),
                event.text.as_str()
            ));
        }
        redact_text(&out)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SeriesSummary {
    pub samples: u64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
}

impl Default for SeriesSummary {
    fn default() -> Self {
        Self {
            samples: 0,
            p50_ms: 0.0,
            p95_ms: 0.0,
            max_ms: 0.0,
        }
    }
}

/// Bounded latency series (milliseconds) sampled from Rune frame hooks.
#[derive(Debug, Default)]
pub struct LatencyStats {
    input_to_frame_samples: VecDeque<f64>,
    update_samples: VecDeque<f64>,
    encode_samples: VecDeque<f64>,
    pending_input_at: Option<Instant>,
    frames: u64,
}

impl LatencyStats {
    fn push_bounded(series: &mut VecDeque<f64>, value: f64) {
        if !value.is_finite() || value < 0.0 {
            return;
        }
        if series.len() >= MAX_LATENCY_SAMPLES {
            series.pop_front();
        }
        series.push_back(value);
    }

    pub fn note_input(&mut self, at: Option<Instant>) {
        if let Some(at) = at {
            self.pending_input_at = Some(match self.pending_input_at {
                Some(previous) => previous.min(at),
                None => at,
            });
        }
    }

    pub fn record_frame(
        &mut self,
        update_ms: Option<f64>,
        encode_ms: Option<f64>,
        input_to_frame: Option<Duration>,
    ) {
        self.frames = self.frames.saturating_add(1);
        if let Some(value) = update_ms {
            Self::push_bounded(&mut self.update_samples, value);
        }
        if let Some(value) = encode_ms {
            Self::push_bounded(&mut self.encode_samples, value);
        }
        if let Some(value) = input_to_frame {
            Self::push_bounded(
                &mut self.input_to_frame_samples,
                value.as_secs_f64() * 1000.0,
            );
        }
    }

    /// Records a frame using Rune's own `input_to_frame` when available (native OS input), or
    /// falling back to the handler-captured `Tx::input_time()` timestamp to frame encode time
    /// (which also works for `--window-script` synthetic user input).
    pub fn record_frame_at(
        &mut self,
        update_ms: Option<f64>,
        encode_ms: Option<f64>,
        input_to_frame: Option<Duration>,
        encoded_at: Option<Instant>,
    ) {
        let dispatch_to_frame = match input_to_frame {
            Some(value) => {
                self.pending_input_at = None;
                Some(value)
            }
            None => self
                .pending_input_at
                .take()
                .and_then(|at| encoded_at.map(|now| now.saturating_duration_since(at))),
        };
        self.record_frame(update_ms, encode_ms, dispatch_to_frame);
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn input_to_frame(&self) -> SeriesSummary {
        summarize(&self.input_to_frame_samples)
    }

    pub fn update(&self) -> SeriesSummary {
        summarize(&self.update_samples)
    }

    pub fn encode(&self) -> SeriesSummary {
        summarize(&self.encode_samples)
    }
}

pub type SharedLatency = Arc<Mutex<LatencyStats>>;

pub fn new_shared_latency() -> SharedLatency {
    Arc::new(Mutex::new(LatencyStats::default()))
}

fn summarize(series: &VecDeque<f64>) -> SeriesSummary {
    if series.is_empty() {
        return SeriesSummary::default();
    }
    let mut sorted: Vec<f64> = series.iter().copied().collect();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let index = |p: f64| -> f64 {
        let pos = ((sorted.len() - 1) as f64 * p).round() as usize;
        sorted[pos.min(sorted.len() - 1)]
    };
    SeriesSummary {
        samples: sorted.len() as u64,
        p50_ms: index(0.50),
        p95_ms: index(0.95),
        max_ms: *sorted.last().unwrap_or(&0.0),
    }
}

/// Non-sensitive status document written atomically for release/perf/cleanup evidence.
#[derive(Debug, Clone)]
pub struct StatusDocument {
    pub rune_rev: String,
    pub backend: String,
    pub backend_error_kind: Option<String>,
    pub phase: String,
    pub route: String,
    pub dark: bool,
    pub connection: String,
    pub operation: String,
    pub dialog_open: bool,
    pub draft_bytes: usize,
    pub event_count: u64,
    pub last_event: RedactedText,
    pub last_error: Option<RedactedText>,
    pub bridge_closed: bool,
    pub bridge_running: bool,
    pub bridge_joined: bool,
    pub quit_cleanup_count: u32,
    pub produced: u64,
    pub coalesced: u64,
    pub dropped_full: u64,
    pub received: u64,
    pub enqueued: u64,
    pub peak_queue: u64,
    pub queue_len: usize,
    pub queue_capacity: usize,
    pub commands_submitted: u64,
    pub commands_accepted: u64,
    pub commands_rejected: u64,
    pub operations_started: u64,
    pub operations_completed: u64,
    pub operations_failed: u64,
    pub operations_cancelled: u64,
    pub operations_rejected: u64,
    pub reconnects: u64,
    pub tasks_started: u64,
    pub tasks_stopped: bool,
    pub setup_ms: u64,
    pub first_poll_ms: u64,
    pub heartbeat_ms: u64,
    pub auto_exit_ms: Option<u64>,
    pub uptime_ms: u64,
    pub window_width: f32,
    pub window_height: f32,
    pub input_to_frame: SeriesSummary,
    pub update_ms: SeriesSummary,
    pub encode_ms: SeriesSummary,
    pub frames: u64,
    pub rune_cpu_first: String,
    pub rune_gpu_backend: String,
    pub diagnostics_copy_count: u64,
    pub navigate_count: u64,
    pub toast_count: u64,
    pub crash_redacted: bool,
    pub crash_text: Option<RedactedText>,
    pub redacted_log_events: usize,
    pub traffic_loaded_rows: usize,
    pub traffic_total: u64,
    pub traffic_loading: bool,
    pub traffic_paused: bool,
    pub traffic_stream_gap: bool,
    pub traffic_filter_active: bool,
    pub traffic_live_received: u64,
    pub traffic_live_inserted: u64,
    pub traffic_live_filtered: u64,
    pub traffic_live_duplicates: u64,
    pub traffic_live_overflow: u64,
    pub traffic_pending_live: u64,
    pub traffic_detail_cache_entries: usize,
    pub traffic_detail_cache_bytes: usize,
    pub traffic_export_active: bool,
    pub traffic_export_bytes: usize,
}

impl StatusDocument {
    pub fn to_json(&self) -> String {
        let last_event = escape_json(redact_text(self.last_event.as_str()).trim_end());
        let last_error = match &self.last_error {
            Some(error) => format!(
                "\"{}\"",
                escape_json(redact_text(error.as_str()).trim_end())
            ),
            None => "null".into(),
        };
        let crash_text = match &self.crash_text {
            Some(crash) => format!(
                "\"{}\"",
                escape_json(redact_text(crash.as_str()).trim_end())
            ),
            None => "null".into(),
        };
        let auto_exit = self
            .auto_exit_ms
            .map(|value| value.to_string())
            .unwrap_or_else(|| "null".into());
        let backend_error_kind = match &self.backend_error_kind {
            Some(kind) => format!("\"{}\"", escape_json(kind)),
            None => "null".into(),
        };
        format!(
            concat!(
                "{{\"rune_rev\":\"{}\",\"backend\":\"{}\",\"backend_error_kind\":{},\"phase\":\"{}\",\"route\":\"{}\",\"dark\":{},",
                "\"connection\":\"{}\",\"operation\":\"{}\",\"dialog_open\":{},",
                "\"draft_bytes\":{},\"event_count\":{},\"last_event\":\"{}\",\"last_error\":{},",
                "\"bridge_closed\":{},\"bridge_running\":{},\"bridge_joined\":{},",
                "\"quit_cleanup_count\":{},\"produced\":{},\"coalesced\":{},\"dropped_full\":{},",
                "\"received\":{},\"enqueued\":{},\"peak_queue\":{},\"queue_len\":{},",
                "\"queue_capacity\":{},\"commands_submitted\":{},\"commands_accepted\":{},",
                "\"commands_rejected\":{},\"operations_started\":{},\"operations_completed\":{},",
                "\"operations_failed\":{},\"operations_cancelled\":{},\"operations_rejected\":{},",
                "\"reconnects\":{},\"tasks_started\":{},\"tasks_stopped\":{},",
                "\"setup_ms\":{},\"first_poll_ms\":{},\"heartbeat_ms\":{},\"auto_exit_ms\":{},",
                "\"uptime_ms\":{},\"window_width\":{},\"window_height\":{},",
                "\"frames\":{},\"input_to_frame_samples\":{},\"input_to_frame_p50_ms\":{:.3},",
                "\"input_to_frame_p95_ms\":{:.3},\"input_to_frame_max_ms\":{:.3},",
                "\"update_p95_ms\":{:.3},\"update_max_ms\":{:.3},",
                "\"encode_p95_ms\":{:.3},\"encode_max_ms\":{:.3},",
                "\"rune_cpu_first\":\"{}\",\"rune_gpu_backend\":\"{}\",",
                "\"diagnostics_copy_count\":{},\"navigate_count\":{},\"toast_count\":{},",
                "\"crash_redacted\":{},\"crash_text\":{},\"redacted_log_events\":{},",
                "\"traffic_loaded_rows\":{},\"traffic_total\":{},\"traffic_loading\":{},",
                "\"traffic_paused\":{},\"traffic_stream_gap\":{},\"traffic_filter_active\":{},",
                "\"traffic_live_received\":{},\"traffic_live_inserted\":{},\"traffic_live_filtered\":{},",
                "\"traffic_live_duplicates\":{},\"traffic_live_overflow\":{},\"traffic_pending_live\":{},",
                "\"traffic_detail_cache_entries\":{},\"traffic_detail_cache_bytes\":{},",
                "\"traffic_export_active\":{},\"traffic_export_bytes\":{}}}\n"
            ),
            escape_json(&self.rune_rev),
            escape_json(&self.backend),
            backend_error_kind,
            escape_json(&self.phase),
            escape_json(&self.route),
            self.dark,
            escape_json(&self.connection),
            escape_json(&self.operation),
            self.dialog_open,
            self.draft_bytes,
            self.event_count,
            last_event,
            last_error,
            self.bridge_closed,
            self.bridge_running,
            self.bridge_joined,
            self.quit_cleanup_count,
            self.produced,
            self.coalesced,
            self.dropped_full,
            self.received,
            self.enqueued,
            self.peak_queue,
            self.queue_len,
            self.queue_capacity,
            self.commands_submitted,
            self.commands_accepted,
            self.commands_rejected,
            self.operations_started,
            self.operations_completed,
            self.operations_failed,
            self.operations_cancelled,
            self.operations_rejected,
            self.reconnects,
            self.tasks_started,
            self.tasks_stopped,
            self.setup_ms,
            self.first_poll_ms,
            self.heartbeat_ms,
            auto_exit,
            self.uptime_ms,
            self.window_width,
            self.window_height,
            self.frames,
            self.input_to_frame.samples,
            self.input_to_frame.p50_ms,
            self.input_to_frame.p95_ms,
            self.input_to_frame.max_ms,
            self.update_ms.p95_ms,
            self.update_ms.max_ms,
            self.encode_ms.p95_ms,
            self.encode_ms.max_ms,
            escape_json(&self.rune_cpu_first),
            escape_json(&self.rune_gpu_backend),
            self.diagnostics_copy_count,
            self.navigate_count,
            self.toast_count,
            self.crash_redacted,
            crash_text,
            self.redacted_log_events,
            self.traffic_loaded_rows,
            self.traffic_total,
            self.traffic_loading,
            self.traffic_paused,
            self.traffic_stream_gap,
            self.traffic_filter_active,
            self.traffic_live_received,
            self.traffic_live_inserted,
            self.traffic_live_filtered,
            self.traffic_live_duplicates,
            self.traffic_live_overflow,
            self.traffic_pending_live,
            self.traffic_detail_cache_entries,
            self.traffic_detail_cache_bytes,
            self.traffic_export_active,
            self.traffic_export_bytes,
        )
    }
}

fn escape_json(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

/// Atomically write the status document to `path` (small JSON; never contains body/draft
/// content or unredacted secrets).
pub fn write_status_file(path: &Path, document: &StatusDocument) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(format!(".tmp.{}", std::process::id()));
    let tmp_path = std::path::PathBuf::from(tmp);
    fs::write(&tmp_path, document.to_json())?;
    fs::rename(&tmp_path, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_and_status_redact_secret_text() {
        let mut state = DiagnosticsState::default();
        state.push(
            DiagLevel::Error,
            "Authorization: Bearer SECRET-TOKEN-123\nbody=SECRET-BODY",
        );
        state.record_crash(
            "-----BEGIN PRIVATE KEY-----\nSECRET-KEY-MATERIAL\n-----END PRIVATE KEY-----",
        );
        let rendered = state.render("token=SECRET-QUERY\n[Peer]\nPrivateKey = SECRET-PEER-KEY");
        for secret in [
            "SECRET-TOKEN-123",
            "SECRET-BODY",
            "SECRET-KEY-MATERIAL",
            "SECRET-QUERY",
            "SECRET-PEER-KEY",
        ] {
            assert!(!rendered.contains(secret), "leaked {secret}\n{rendered}");
        }
        assert!(rendered.contains("diagnostics (redacted)"));
    }

    #[test]
    fn latency_summary_computes_percentiles_and_bounds_samples() {
        let mut stats = LatencyStats::default();
        for i in 1..=1000u64 {
            stats.record_frame(
                Some(i as f64),
                Some(i as f64 / 2.0),
                Some(Duration::from_micros(i * 100)),
            );
        }
        let input = stats.input_to_frame();
        assert_eq!(input.samples, MAX_LATENCY_SAMPLES as u64);
        assert!(input.p50_ms > 40.0 && input.p95_ms > 80.0 && input.max_ms >= 100.0);
        let update = stats.update();
        assert_eq!(update.samples, MAX_LATENCY_SAMPLES as u64);
        assert!(update.max_ms >= 1000.0);
    }
}
