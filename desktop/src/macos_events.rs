//! Production host-recovery event sources (MIN-97 T3).
//!
//! The privileged helper/background service must react to real OS lifecycle
//! events (sleep/wake, network path changes, LAN address changes) and to the
//! helper process exiting or being re-registered, independently from the
//! gateway health reported over the app bridge. This module provides:
//!
//! * [`HostRecoveryEvent`] — typed raw observations.
//! * [`HostRecoveryEventSource`] — injectable adapter. The production source
//!   runs its system observers off the UI thread and never blocks it; tests
//!   inject a channel-backed fake.
//! * [`HelperHealthAdapter`] / [`HelperPresenceMonitor`] — independent helper
//!   reachability + SMAppService registration sampling with edge detection.
//! * [`HostRecoveryCoordinator`] — debounce/merge + single-flight controller.
//! * [`PlatformHostRecoverySource`] — real NSWorkspace and
//!   SystemConfiguration observers on macOS, an inert stub elsewhere.
//!
//! This module only produces raw events. Recovery execution stays in
//! `AppState::apply_host_service_event` and the fail-closed
//! `HostServiceExecutor`, so a failed/uncertain recovery is still reported
//! honestly instead of being turned into an optimistic success here.

use crate::host_service::{
    HostServiceEvent, HostSystem, NetworkChange, RealHostSystem, RecoveryTrigger,
};
#[cfg(target_os = "macos")]
use std::sync::Arc;
#[cfg(target_os = "macos")]
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

/// Maximum number of raw events drained from a source per UI poll. A burst
/// larger than this stays queued for the next poll and is then merged by the
/// coordinator, so a noisy source cannot monopolize a frame.
const MAX_DRAIN_PER_POLL: usize = 64;

/// Periodic helper reachability/registration sample interval for the
/// production observer thread.
const HELPER_SAMPLE_INTERVAL: Duration = Duration::from_secs(2);

/// Periodic network snapshot interval in the production observer thread. The
/// SystemConfiguration notification source wakes the run loop earlier when a
/// network key changes; this cadence is the fallback for address changes on
/// keys the notification set does not cover.
const NETWORK_SAMPLE_INTERVAL: Duration = Duration::from_millis(500);

// ---------------------------------------------------------------------------
// Typed events
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostRecoveryEvent {
    /// NSWorkspace didWake notification (or an equivalent system wake signal).
    SystemWake,
    /// Wi-Fi/wired path switch (or the active primary interface changed).
    NetworkChanged(NetworkChange),
    /// A previously reachable helper could no longer be reached.
    HelperExited,
    /// The helper became reachable/registered again after an absence.
    HelperRegistered,
}

impl HostRecoveryEvent {
    /// Stable internal label for diagnostics only (never user-facing copy).
    pub fn label(self) -> &'static str {
        match self {
            Self::SystemWake => "system-wake",
            Self::NetworkChanged(NetworkChange::WifiWiredSwitch) => "network-path-switch",
            Self::NetworkChanged(NetworkChange::LanIpChanged) => "lan-ip-change",
            Self::HelperExited => "helper-exited",
            Self::HelperRegistered => "helper-registered",
        }
    }

    /// Merge priority: a burst containing several causes yields one recovery
    /// for the strongest cause. A helper exit must never be hidden by a wake
    /// or network event because its recovery path requires a verified helper
    /// restart (fail-closed).
    fn priority(self) -> u8 {
        match self {
            Self::HelperExited => 4,
            Self::SystemWake => 3,
            Self::NetworkChanged(NetworkChange::WifiWiredSwitch) => 2,
            Self::NetworkChanged(NetworkChange::LanIpChanged) => 1,
            Self::HelperRegistered => 0,
        }
    }

    /// Existing host-service event consumed by `App::apply_host_service_event`.
    /// `HelperRegistered` has no state-machine event: it triggers a verified
    /// probe refresh instead of synthesizing a success.
    pub fn host_service_event(self) -> Option<HostServiceEvent> {
        match self {
            Self::SystemWake => Some(HostServiceEvent::SystemWake),
            Self::NetworkChanged(change) => Some(HostServiceEvent::NetworkChanged(change)),
            Self::HelperExited => Some(HostServiceEvent::HelperCrashed),
            Self::HelperRegistered => None,
        }
    }

    /// Recovery trigger recorded by the existing fail-closed executor path.
    pub fn recovery_trigger(self) -> Option<RecoveryTrigger> {
        match self {
            Self::SystemWake => Some(RecoveryTrigger::SystemWake),
            Self::NetworkChanged(change) => Some(RecoveryTrigger::NetworkChanged(change)),
            Self::HelperExited => Some(RecoveryTrigger::HelperCrashed),
            Self::HelperRegistered => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Injectable source + channel-backed fake
// ---------------------------------------------------------------------------

/// Adapter boundary for raw recovery events. Implementations must never block
/// the UI thread in [`drain_events`](HostRecoveryEventSource::drain_events).
pub trait HostRecoveryEventSource {
    fn drain_events(&mut self) -> Vec<HostRecoveryEvent>;
}

/// Channel-backed source used by the production observer threads and by tests
/// injecting fake events. Draining is bounded per poll.
pub struct ChannelRecoveryEventSource {
    receiver: Receiver<HostRecoveryEvent>,
    sender: Sender<HostRecoveryEvent>,
}

impl ChannelRecoveryEventSource {
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        Self { receiver, sender }
    }

    /// A clone for an observer thread (or a test) to publish raw events.
    pub fn sender(&self) -> Sender<HostRecoveryEvent> {
        self.sender.clone()
    }
}

impl Default for ChannelRecoveryEventSource {
    fn default() -> Self {
        Self::new()
    }
}

impl HostRecoveryEventSource for ChannelRecoveryEventSource {
    fn drain_events(&mut self) -> Vec<HostRecoveryEvent> {
        let mut events = Vec::new();
        while events.len() < MAX_DRAIN_PER_POLL {
            match self.receiver.try_recv() {
                Ok(event) => events.push(event),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        events
    }
}

// ---------------------------------------------------------------------------
// Independent helper presence observation (injectable adapter)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperHealthSample {
    /// The authenticated helper IPC answered a status query.
    pub reachable: bool,
    /// SMAppService reports the daemon registration as enabled.
    pub registered: bool,
    /// Opaque identity of the helper process that answered this sample. Used
    /// to detect a launchd crash/restart that happened entirely between two
    /// "reachable" samples.
    pub instance_id: Option<String>,
}

/// Injectable helper-health adapter. The production adapter uses the existing
/// `HostSystem` probe (authenticated IPC) plus SMAppService registration; it
/// does not consult `GatewayStatus`, so a helper crash is observed even when
/// the gateway status stays stale.
pub trait HelperHealthAdapter {
    fn sample(&mut self) -> HelperHealthSample;
}

/// Production adapter over the existing `HostSystem` boundary.
pub struct HostSystemHealthAdapter<'a> {
    host: &'a dyn HostSystem,
}

impl<'a> HostSystemHealthAdapter<'a> {
    pub fn new(host: &'a dyn HostSystem) -> Self {
        Self { host }
    }
}

impl HelperHealthAdapter for HostSystemHealthAdapter<'_> {
    fn sample(&mut self) -> HelperHealthSample {
        let (reachable, instance_id) = match self.host.helper_probe() {
            Ok(status) => (true, status.helper_instance_id),
            Err(_) => (false, None),
        };
        let registered = matches!(
            self.host.service_registration(),
            Ok(registration) if registration.is_enabled()
        );
        HelperHealthSample {
            reachable,
            registered,
            instance_id,
        }
    }
}

/// Edge detector translating sampled helper health into events. The first
/// sample only establishes the baseline (startup must not look like a crash),
/// every subsequent transition emits at most one event per edge, and repeated
/// samples of the same state emit nothing.
#[derive(Debug, Default)]
pub struct HelperPresenceMonitor {
    last: Option<HelperHealthSample>,
}

impl HelperPresenceMonitor {
    pub fn new() -> Self {
        Self { last: None }
    }

    pub fn observe(&mut self, sample: HelperHealthSample) -> Vec<HostRecoveryEvent> {
        let Some(previous) = self.last.take() else {
            self.last = Some(sample);
            return Vec::new();
        };
        let mut events = Vec::new();
        let identity_changed = previous.reachable
            && sample.reachable
            && previous.instance_id != sample.instance_id
            && (previous.instance_id.is_some() || sample.instance_id.is_some());
        if identity_changed {
            // The old helper instance exited and launchd already brought up a
            // new one between two samples. Both are reachable, but the
            // identity change is an observed crash/restart edge.
            events.push(HostRecoveryEvent::HelperExited);
            if sample.registered || previous.registered {
                events.push(HostRecoveryEvent::HelperRegistered);
            }
        } else if previous.reachable && !sample.reachable {
            events.push(HostRecoveryEvent::HelperExited);
        } else if !previous.reachable && sample.reachable {
            // A helper that comes back (launchd restart) or a registration that
            // becomes enabled again is an observed re-registration edge. A
            // helper that merely becomes reachable without ever being
            // registered is not treated as a registered daemon.
            if sample.registered || previous.registered {
                events.push(HostRecoveryEvent::HelperRegistered);
            }
        } else if !previous.registered && sample.registered && sample.reachable {
            events.push(HostRecoveryEvent::HelperRegistered);
        }
        self.last = Some(sample);
        events
    }

    /// Sample through an injected adapter and return edge-triggered events.
    pub fn sample(&mut self, adapter: &mut dyn HelperHealthAdapter) -> Vec<HostRecoveryEvent> {
        self.observe(adapter.sample())
    }
}

// ---------------------------------------------------------------------------
// Network snapshot classification (platform-independent, unit-testable)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkPathKind {
    Wifi,
    Wired,
    #[default]
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetworkSnapshot {
    /// Active primary interface BSD name (SystemConfiguration PrimaryInterface).
    pub primary_interface: Option<String>,
    pub primary_kind: NetworkPathKind,
    /// Sorted, unique non-loopback IPv4 addresses as `"ifname=address"`.
    pub lan_ipv4: Vec<String>,
}

/// Classify the difference between two consecutive snapshots. A baseline
/// snapshot is never compared (callers store the first sample without
/// emitting). The active path change maps to `WifiWiredSwitch` (the existing
/// state-machine variant for any Wi-Fi/wired/primary path change), and any
/// LAN address set change maps to `LanIpChanged`; a single burst may contain
/// both and is merged by the coordinator.
pub fn diff_network_snapshots(
    previous: &NetworkSnapshot,
    current: &NetworkSnapshot,
) -> Vec<HostRecoveryEvent> {
    let mut events = Vec::new();
    let path_changed = previous.primary_interface != current.primary_interface
        || previous.primary_kind != current.primary_kind;
    if path_changed && (previous.primary_interface.is_some() || current.primary_interface.is_some())
    {
        events.push(HostRecoveryEvent::NetworkChanged(
            NetworkChange::WifiWiredSwitch,
        ));
    }
    if previous.lan_ipv4 != current.lan_ipv4 {
        events.push(HostRecoveryEvent::NetworkChanged(
            NetworkChange::LanIpChanged,
        ));
    }
    events
}

// ---------------------------------------------------------------------------
// Debounce / merge / single-flight coordinator
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct HostRecoveryCoordinator {
    debounce: Duration,
    max_wait: Duration,
    pending: Option<HostRecoveryEvent>,
    pending_first_at: Option<Instant>,
    pending_last_at: Option<Instant>,
    in_flight: bool,
    dispatched: u64,
    merged: u64,
}

impl HostRecoveryCoordinator {
    /// Quiet period after the last raw event before a recovery is dispatched.
    pub const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(400);

    pub fn new(debounce: Duration) -> Self {
        Self {
            max_wait: debounce.saturating_mul(4).max(debounce),
            debounce,
            pending: None,
            pending_first_at: None,
            pending_last_at: None,
            in_flight: false,
            dispatched: 0,
            merged: 0,
        }
    }

    /// Cap how long a continuous event storm can postpone recovery.
    pub fn with_max_wait(mut self, max_wait: Duration) -> Self {
        self.max_wait = max_wait.max(self.debounce);
        self
    }

    /// Feed one raw event observed at `now`. A burst within the debounce
    /// window collapses to the highest-priority cause; duplicates are counted
    /// as merged and do not create extra recoveries.
    pub fn ingest(&mut self, event: HostRecoveryEvent, now: Instant) {
        match self.pending {
            None => {
                self.pending = Some(event);
                self.pending_first_at = Some(now);
                self.pending_last_at = Some(now);
            }
            Some(current) => {
                self.merged = self.merged.saturating_add(1);
                if event.priority() > current.priority() {
                    self.pending = Some(event);
                }
                self.pending_last_at = Some(now);
            }
        }
    }

    pub fn ingest_all(
        &mut self,
        events: impl IntoIterator<Item = HostRecoveryEvent>,
        now: Instant,
    ) {
        for event in events {
            self.ingest(event, now);
        }
    }

    /// Return the merged event once the debounce quiet period (or the max-wait
    /// cap) elapsed. While a previous recovery is in flight nothing is
    /// returned, so overlapping triggers can never start concurrent recovery.
    pub fn take_due(&mut self, now: Instant) -> Option<HostRecoveryEvent> {
        if self.in_flight {
            return None;
        }
        let event = self.pending?;
        let last = self.pending_last_at?;
        let first = self.pending_first_at?;
        let quiet = now.saturating_duration_since(last) >= self.debounce;
        let capped = now.saturating_duration_since(first) >= self.max_wait;
        if !quiet && !capped {
            return None;
        }
        self.pending = None;
        self.pending_first_at = None;
        self.pending_last_at = None;
        self.in_flight = true;
        self.dispatched = self.dispatched.saturating_add(1);
        Some(event)
    }

    /// Mark the dispatched recovery as finished and allow the next event.
    pub fn finish(&mut self) {
        self.in_flight = false;
    }

    pub fn in_flight(&self) -> bool {
        self.in_flight
    }

    pub fn pending(&self) -> Option<HostRecoveryEvent> {
        self.pending
    }

    pub fn dispatch_count(&self) -> u64 {
        self.dispatched
    }

    pub fn merged_count(&self) -> u64 {
        self.merged
    }
}

// ---------------------------------------------------------------------------
// Runtime bundle stored on AppState
// ---------------------------------------------------------------------------

pub struct HostRecoveryRuntime {
    pub(crate) source: Box<dyn HostRecoveryEventSource>,
    pub(crate) coordinator: HostRecoveryCoordinator,
}

impl HostRecoveryRuntime {
    pub fn new(source: Box<dyn HostRecoveryEventSource>, debounce: Duration) -> Self {
        Self {
            source,
            coordinator: HostRecoveryCoordinator::new(debounce),
        }
    }
}

impl std::fmt::Debug for HostRecoveryRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostRecoveryRuntime")
            .field("coordinator", &self.coordinator)
            .finish_non_exhaustive()
    }
}

// ---------------------------------------------------------------------------
// Production platform source
// ---------------------------------------------------------------------------

/// Real platform recovery source. On macOS it registers an NSWorkspace
/// sleep/wake observer and runs SCDynamicStore/network + helper-health
/// observer threads forwarding raw events through a channel. On other
/// platforms it is an inert stub so the crate still compiles.
pub struct PlatformHostRecoverySource {
    events: ChannelRecoveryEventSource,
    #[cfg(target_os = "macos")]
    stop: Arc<AtomicBool>,
    #[cfg(target_os = "macos")]
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl PlatformHostRecoverySource {
    pub fn start(host: RealHostSystem) -> Self {
        #[cfg(target_os = "macos")]
        {
            macos::start(host)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = host;
            Self {
                events: ChannelRecoveryEventSource::new(),
            }
        }
    }
}

impl HostRecoveryEventSource for PlatformHostRecoverySource {
    fn drain_events(&mut self) -> Vec<HostRecoveryEvent> {
        self.events.drain_events()
    }
}

impl Drop for PlatformHostRecoverySource {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        {
            self.stop.store(true, std::sync::atomic::Ordering::Release);
            // Observer threads are detached on drop: the helper probe may be
            // blocked up to its IPC timeout, and UI teardown must not hang.
            self.threads.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{AppConfig, AppState};
    use crate::bridge::{BridgeConfig, MockEngineBackend};
    use crate::host_service::{
        HostServiceController, HostServiceState, HostUserStatus, ResidualCheck, ResidualItem,
        ResidualReport, ResidualStatus, ServiceFacts, default_bundled_versions,
    };
    use crate::navigation::NavRoute;
    use proxybot_engine::gateway::helper_service::HELPER_PROTOCOL_VERSION;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    // ---------- fake helper-health adapter ----------

    struct ScriptedHealthAdapter {
        samples: Arc<Mutex<VecDeque<HelperHealthSample>>>,
    }

    impl ScriptedHealthAdapter {
        fn new(samples: &[HelperHealthSample]) -> Self {
            Self {
                samples: Arc::new(Mutex::new(samples.iter().cloned().collect())),
            }
        }

        fn remaining(&self) -> usize {
            self.samples.lock().unwrap().len()
        }
    }

    impl HelperHealthAdapter for ScriptedHealthAdapter {
        fn sample(&mut self) -> HelperHealthSample {
            self.samples
                .lock()
                .unwrap()
                .pop_front()
                .expect("scripted helper sample available")
        }
    }

    fn healthy() -> HelperHealthSample {
        HelperHealthSample {
            reachable: true,
            registered: true,
            instance_id: Some("helper-instance-a".into()),
        }
    }

    fn crashed() -> HelperHealthSample {
        HelperHealthSample {
            reachable: false,
            registered: true,
            instance_id: None,
        }
    }

    // ---------- App/fake-source fixtures ----------

    fn test_config(label: &str) -> AppConfig {
        let data_dir = std::env::temp_dir().join(format!(
            "proxybot-desktop-recovery-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&data_dir);
        let _ = std::fs::create_dir_all(&data_dir);
        AppConfig {
            bridge: BridgeConfig::default()
                .with_heartbeat_ms(0)
                .with_refresh_delay_ms(250)
                .with_reconnect_delay_ms(250),
            data_dir,
            proxy_port: 0,
            transparent_port: 0,
            web_port: 0,
            ca_port: 0,
            bind_lan: false,
            auto_exit_ms: None,
            status_file: None,
            initial_route: NavRoute::Home,
            traffic_page_limit: 200,
        }
    }

    fn running_facts() -> ServiceFacts {
        let bundled = default_bundled_versions();
        ServiceFacts {
            platform_supported: true,
            installed: true,
            loaded: true,
            helper_reachable: true,
            gateway_running: true,
            installed_protocol_version: Some(HELPER_PROTOCOL_VERSION),
            installed_helper_version: Some(bundled.helper_version.clone()),
            installed_runtime_version: Some(bundled.runtime_version.clone()),
            bundled_helper_version: bundled.helper_version,
            bundled_runtime_version: bundled.runtime_version,
            residual: ResidualReport::clean(),
        }
    }

    fn set_running(state: &mut AppState) {
        state.host_service = HostServiceController::new();
        let transition = state
            .host_service
            .apply(HostServiceEvent::Probe(running_facts()));
        assert_eq!(transition.to, HostServiceState::Running);
    }

    fn recovery_test_state(label: &str) -> AppState {
        let mut state = AppState::with_backend(test_config(label), MockEngineBackend::new(0));
        set_running(&mut state);
        state
    }

    fn install_fake_source(state: &mut AppState) -> Sender<HostRecoveryEvent> {
        let source = ChannelRecoveryEventSource::new();
        let sender = source.sender();
        state.set_recovery_event_source(Box::new(source));
        sender
    }

    // ---------- coordinator ----------

    #[test]
    fn coordinator_debounces_duplicates_into_one_recovery() {
        let base = Instant::now();
        let debounce = Duration::from_millis(400);
        let mut coordinator = HostRecoveryCoordinator::new(debounce);
        for offset in [0, 100, 200] {
            coordinator.ingest(
                HostRecoveryEvent::SystemWake,
                base + Duration::from_millis(offset),
            );
        }
        // Last event at +200ms: not due before the quiet window elapses.
        assert!(
            coordinator
                .take_due(base + Duration::from_millis(599))
                .is_none()
        );
        assert_eq!(coordinator.pending(), Some(HostRecoveryEvent::SystemWake));
        assert_eq!(coordinator.dispatch_count(), 0);
        assert_eq!(coordinator.merged_count(), 2);

        let due = coordinator
            .take_due(base + Duration::from_millis(600))
            .expect("debounced wake is due");
        assert_eq!(due, HostRecoveryEvent::SystemWake);
        assert_eq!(coordinator.dispatch_count(), 1);
        assert!(coordinator.in_flight());
        assert!(coordinator.pending().is_none());

        // No duplicate recovery while the previous one is in flight.
        coordinator.ingest(
            HostRecoveryEvent::SystemWake,
            base + Duration::from_millis(650),
        );
        assert!(
            coordinator
                .take_due(base + Duration::from_secs(10))
                .is_none()
        );
        coordinator.finish();
        assert!(!coordinator.in_flight());
        assert_eq!(
            coordinator.take_due(base + Duration::from_secs(10)),
            Some(HostRecoveryEvent::SystemWake)
        );
        assert_eq!(coordinator.dispatch_count(), 2);
    }

    #[test]
    fn coordinator_merges_burst_to_strongest_cause() {
        let base = Instant::now();
        let mut coordinator = HostRecoveryCoordinator::new(Duration::from_millis(400));
        coordinator.ingest(
            HostRecoveryEvent::NetworkChanged(NetworkChange::LanIpChanged),
            base,
        );
        coordinator.ingest(
            HostRecoveryEvent::NetworkChanged(NetworkChange::WifiWiredSwitch),
            base + Duration::from_millis(50),
        );
        coordinator.ingest(
            HostRecoveryEvent::SystemWake,
            base + Duration::from_millis(100),
        );
        coordinator.ingest(
            HostRecoveryEvent::HelperExited,
            base + Duration::from_millis(150),
        );
        assert!(
            coordinator
                .take_due(base + Duration::from_millis(500))
                .is_none()
        );
        let due = coordinator
            .take_due(base + Duration::from_millis(550))
            .expect("merged burst is due");
        assert_eq!(due, HostRecoveryEvent::HelperExited);
        assert_eq!(coordinator.dispatch_count(), 1);
        assert_eq!(coordinator.merged_count(), 3);
        assert_eq!(due.recovery_trigger(), Some(RecoveryTrigger::HelperCrashed));
    }

    #[test]
    fn coordinator_max_wait_caps_a_continuous_event_storm() {
        let base = Instant::now();
        let mut coordinator = HostRecoveryCoordinator::new(Duration::from_millis(100))
            .with_max_wait(Duration::from_millis(250));
        for step in 0..10 {
            coordinator.ingest(
                HostRecoveryEvent::SystemWake,
                base + Duration::from_millis(step * 50),
            );
        }
        let due = coordinator
            .take_due(base + Duration::from_millis(450))
            .expect("max wait cap dispatches even during a storm");
        assert_eq!(due, HostRecoveryEvent::SystemWake);
        assert_eq!(coordinator.dispatch_count(), 1);
        assert_eq!(coordinator.merged_count(), 9);
    }

    // ---------- helper presence adapter/monitor ----------

    #[test]
    fn helper_presence_monitor_edge_detects_crash_and_reregistration() {
        let unregistered = HelperHealthSample {
            reachable: true,
            registered: false,
            instance_id: Some("helper-instance-a".into()),
        };
        let samples = [
            healthy(),
            healthy(),
            crashed(),
            crashed(),
            healthy(),
            healthy(),
            unregistered,
            healthy(),
        ];
        let mut adapter = ScriptedHealthAdapter::new(&samples);
        let mut monitor = HelperPresenceMonitor::new();
        assert!(monitor.sample(&mut adapter).is_empty(), "baseline");
        assert!(monitor.sample(&mut adapter).is_empty(), "steady state");
        assert_eq!(
            monitor.sample(&mut adapter),
            vec![HostRecoveryEvent::HelperExited]
        );
        assert!(monitor.sample(&mut adapter).is_empty(), "no repeat crash");
        assert_eq!(
            monitor.sample(&mut adapter),
            vec![HostRecoveryEvent::HelperRegistered]
        );
        assert!(monitor.sample(&mut adapter).is_empty());
        assert!(
            monitor.sample(&mut adapter).is_empty(),
            "losing registration is not a crash"
        );
        assert_eq!(
            monitor.sample(&mut adapter),
            vec![HostRecoveryEvent::HelperRegistered]
        );
        assert_eq!(adapter.remaining(), 0);
    }

    #[test]
    fn helper_presence_baseline_is_not_reported_as_crash_or_registration() {
        let samples = [crashed(), crashed(), healthy()];
        let mut adapter = ScriptedHealthAdapter::new(&samples);
        let mut monitor = HelperPresenceMonitor::new();
        assert!(monitor.sample(&mut adapter).is_empty());
        assert!(monitor.sample(&mut adapter).is_empty());
        assert_eq!(
            monitor.sample(&mut adapter),
            vec![HostRecoveryEvent::HelperRegistered]
        );
    }

    #[test]
    fn helper_presence_identity_change_between_reachable_samples_detects_restart() {
        let old_helper = HelperHealthSample {
            reachable: true,
            registered: true,
            instance_id: Some("pid-100-start-1".into()),
        };
        let new_helper = HelperHealthSample {
            reachable: true,
            registered: true,
            instance_id: Some("pid-200-start-2".into()),
        };
        let mut adapter = ScriptedHealthAdapter::new(&[old_helper, new_helper.clone(), new_helper]);
        let mut monitor = HelperPresenceMonitor::new();
        assert!(monitor.sample(&mut adapter).is_empty(), "baseline old pid");
        assert_eq!(
            monitor.sample(&mut adapter),
            vec![
                HostRecoveryEvent::HelperExited,
                HostRecoveryEvent::HelperRegistered
            ],
            "both samples can be reachable while the helper instance identity changed"
        );
        assert!(
            monitor.sample(&mut adapter).is_empty(),
            "steady state of the new instance emits nothing"
        );
    }

    // ---------- network snapshot classification ----------

    fn snapshot(interface: Option<&str>, kind: NetworkPathKind, lan: &[&str]) -> NetworkSnapshot {
        NetworkSnapshot {
            primary_interface: interface.map(str::to_string),
            primary_kind: kind,
            lan_ipv4: lan.iter().map(|value| value.to_string()).collect(),
        }
    }

    #[test]
    fn network_snapshot_diff_classifies_path_switch_and_lan_ip_change() {
        let wifi = snapshot(Some("en0"), NetworkPathKind::Wifi, &["en0=192.168.1.10"]);
        let wifi_new_ip = snapshot(Some("en0"), NetworkPathKind::Wifi, &["en0=192.168.1.20"]);
        let wired = snapshot(Some("en1"), NetworkPathKind::Wired, &["en1=10.0.0.5"]);
        let disconnected = snapshot(None, NetworkPathKind::Other, &[]);

        assert!(diff_network_snapshots(&wifi, &wifi).is_empty());
        assert_eq!(
            diff_network_snapshots(&wifi, &wifi_new_ip),
            vec![HostRecoveryEvent::NetworkChanged(
                NetworkChange::LanIpChanged
            )]
        );
        assert_eq!(
            diff_network_snapshots(&wifi_new_ip, &wired),
            vec![
                HostRecoveryEvent::NetworkChanged(NetworkChange::WifiWiredSwitch),
                HostRecoveryEvent::NetworkChanged(NetworkChange::LanIpChanged),
            ]
        );
        assert_eq!(
            diff_network_snapshots(&wired, &disconnected),
            vec![
                HostRecoveryEvent::NetworkChanged(NetworkChange::WifiWiredSwitch),
                HostRecoveryEvent::NetworkChanged(NetworkChange::LanIpChanged),
            ]
        );
    }

    #[test]
    fn recovery_events_map_to_existing_host_service_events() {
        assert_eq!(
            HostRecoveryEvent::SystemWake.host_service_event(),
            Some(HostServiceEvent::SystemWake)
        );
        assert_eq!(
            HostRecoveryEvent::NetworkChanged(NetworkChange::WifiWiredSwitch).host_service_event(),
            Some(HostServiceEvent::NetworkChanged(
                NetworkChange::WifiWiredSwitch
            ))
        );
        assert_eq!(
            HostRecoveryEvent::NetworkChanged(NetworkChange::LanIpChanged).host_service_event(),
            Some(HostServiceEvent::NetworkChanged(
                NetworkChange::LanIpChanged
            ))
        );
        assert_eq!(
            HostRecoveryEvent::HelperExited.host_service_event(),
            Some(HostServiceEvent::HelperCrashed)
        );
        assert_eq!(
            HostRecoveryEvent::HelperRegistered.host_service_event(),
            None
        );
    }

    #[test]
    fn observed_wake_with_residual_report_ends_repair_needed_not_running() {
        let base = Instant::now();
        let mut coordinator = HostRecoveryCoordinator::new(Duration::from_millis(50));
        coordinator.ingest(HostRecoveryEvent::SystemWake, base);
        let event = coordinator
            .take_due(base + Duration::from_millis(60))
            .expect("wake due");
        let mut controller = HostServiceController::new();
        assert_eq!(
            controller
                .apply(HostServiceEvent::Probe(running_facts()))
                .to,
            HostServiceState::Running
        );
        let mapped = event.host_service_event().expect("recovery event");
        let transition = controller.apply(mapped);
        assert_eq!(transition.to, HostServiceState::Recovering);
        assert_eq!(
            transition.action,
            crate::host_service::HostServiceAction::ReconcileNetwork
        );
        let residual = ResidualReport::from_checks(vec![ResidualCheck {
            item: ResidualItem::PfAnchorRules,
            status: ResidualStatus::Present,
            detail: "pf anchor rules still loaded".into(),
        }]);
        let failed = controller.apply(HostServiceEvent::RecoveryCompleted {
            gateway_running: true,
            residual,
        });
        assert_eq!(failed.to, HostServiceState::RepairNeeded);
        assert_eq!(failed.view.status, HostUserStatus::Degraded);
    }

    // ---------- AppState fake-event integration ----------

    #[test]
    fn app_dispatches_each_debounced_fake_event_as_exactly_one_recovery() {
        let mut state = recovery_test_state("app-events");
        let sender = install_fake_source(&mut state);
        let debounce = HostRecoveryCoordinator::DEFAULT_DEBOUNCE;
        let mut now = Instant::now();
        let cases = [
            (HostRecoveryEvent::SystemWake, RecoveryTrigger::SystemWake),
            (
                HostRecoveryEvent::NetworkChanged(NetworkChange::WifiWiredSwitch),
                RecoveryTrigger::NetworkChanged(NetworkChange::WifiWiredSwitch),
            ),
            (
                HostRecoveryEvent::NetworkChanged(NetworkChange::LanIpChanged),
                RecoveryTrigger::NetworkChanged(NetworkChange::LanIpChanged),
            ),
            (
                HostRecoveryEvent::HelperExited,
                RecoveryTrigger::HelperCrashed,
            ),
        ];
        for (event, expected) in cases {
            set_running(&mut state);
            let before = state.recovery_dispatch_log.len();
            for _ in 0..4 {
                sender.send(event).expect("fake source send");
            }
            assert!(!state.poll_host_recovery_events_at(now));
            assert_eq!(state.recovery_dispatch_log.len(), before);
            now += debounce + Duration::from_millis(1);
            assert!(state.poll_host_recovery_events_at(now));
            assert_eq!(state.recovery_dispatch_log.len(), before + 1);
            assert_eq!(state.recovery_dispatch_log.last(), Some(&expected));
            // The state machine moved to Recovering; duplicate/polling does not
            // dispatch a second recovery.
            assert_eq!(state.host_service.state(), HostServiceState::Recovering);
            assert!(!state.poll_host_recovery_events_at(now));
            assert!(!state.poll_host_recovery_events_at(now + debounce));
            assert_eq!(state.recovery_dispatch_log.len(), before + 1);
        }
        let runtime = state.recovery_events.as_ref().expect("runtime installed");
        assert_eq!(runtime.coordinator.dispatch_count(), 4);
        assert!(runtime.coordinator.merged_count() >= 12);
    }

    #[test]
    fn app_helper_registration_refreshes_without_synthesizing_recovery() {
        let mut state = recovery_test_state("app-registered");
        let sender = install_fake_source(&mut state);
        let debounce = HostRecoveryCoordinator::DEFAULT_DEBOUNCE;
        let now = Instant::now();
        sender
            .send(HostRecoveryEvent::HelperRegistered)
            .expect("fake source send");
        sender
            .send(HostRecoveryEvent::HelperRegistered)
            .expect("fake source send");
        assert!(!state.poll_host_recovery_events_at(now));
        assert!(state.poll_host_recovery_events_at(now + debounce + Duration::from_millis(1)));
        assert_eq!(state.recovery_refresh_count, 1);
        assert!(state.recovery_dispatch_log.is_empty());
        assert_eq!(state.host_service.state(), HostServiceState::Running);
    }

    #[test]
    fn fake_helper_health_adapter_crash_flows_to_one_app_recovery() {
        let mut state = recovery_test_state("adapter-crash");
        let sender = install_fake_source(&mut state);
        let samples = [healthy(), healthy(), crashed(), crashed()];
        let mut adapter = ScriptedHealthAdapter::new(&samples);
        let mut monitor = HelperPresenceMonitor::new();
        let now = Instant::now();
        for _ in 0..samples.len() {
            for event in monitor.sample(&mut adapter) {
                sender.send(event).expect("fake source send");
            }
        }
        assert!(!state.poll_host_recovery_events_at(now));
        assert!(state.poll_host_recovery_events_at(
            now + HostRecoveryCoordinator::DEFAULT_DEBOUNCE + Duration::from_millis(1)
        ));
        assert_eq!(
            state.recovery_dispatch_log,
            vec![RecoveryTrigger::HelperCrashed]
        );
        assert_eq!(state.host_service.state(), HostServiceState::Recovering);
    }

    #[test]
    fn app_without_injected_source_is_inert() {
        let mut state = recovery_test_state("app-inert");
        assert!(!state.has_recovery_event_source());
        assert!(!state.poll_host_recovery_events_at(Instant::now()));
        assert!(state.recovery_dispatch_log.is_empty());
    }

    #[test]
    fn lifecycle_poll_consumes_fake_source_and_dispatches_after_debounce() {
        use crate::rune_ui::RuneUi;
        // Keep host_service out of Running so the mock backend's gateway status
        // cannot add an unrelated unclean-shutdown recovery to this test.
        let mut state =
            AppState::with_backend(test_config("lifecycle-poll"), MockEngineBackend::new(0));
        let sender = install_fake_source(&mut state);
        let mut runtime = RuneUi::headless_with_state(state);
        // First frame runs setup (bridge start); the injected fake source is
        // preserved because production installation is compiled out in tests.
        runtime.frame(1.0 / 60.0);
        sender
            .send(HostRecoveryEvent::SystemWake)
            .expect("fake source send");
        runtime.frame(1.0 / 60.0);
        std::thread::sleep(HostRecoveryCoordinator::DEFAULT_DEBOUNCE + Duration::from_millis(40));
        runtime.frame(1.0 / 60.0);
        assert_eq!(
            runtime.state.recovery_dispatch_log,
            vec![RecoveryTrigger::SystemWake]
        );
        assert_eq!(
            runtime.state.recovery_dispatch_log.len(),
            1,
            "a single wake burst dispatches exactly one recovery"
        );
    }
}

// ---------------------------------------------------------------------------
// macOS implementation (NSWorkspace + SystemConfiguration + getifaddrs)
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
mod macos {
    use super::{
        ChannelRecoveryEventSource, HelperPresenceMonitor, HostRecoveryEvent,
        HostSystemHealthAdapter, NetworkPathKind, NetworkSnapshot, PlatformHostRecoverySource,
        diff_network_snapshots,
    };
    use crate::host_service::RealHostSystem;
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::net::Ipv4Addr;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex, Once, OnceLock};
    use std::thread;
    use std::time::Duration;

    type Obj = *mut c_void;
    type CFStringRef = *const c_void;
    type CFArrayRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFTypeRef = *const c_void;
    type SCDynamicStoreRef = *const c_void;
    type CFRunLoopRef = *const c_void;
    type CFRunLoopSourceRef = *const c_void;

    const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const AF_INET: u8 = 2;
    const IFF_UP: u32 = 0x1;
    const IFF_LOOPBACK: u32 = 0x8;

    #[repr(C)]
    struct CFArrayCallBacks {
        version: isize,
        retain: *const c_void,
        release: *const c_void,
        copy_description: *const c_void,
        equal: *const c_void,
        hash: *const c_void,
    }

    #[repr(C)]
    struct SCDynamicStoreContext {
        version: isize,
        info: *mut c_void,
        retain: *const c_void,
        release: *const c_void,
        copy_description: *const c_void,
    }

    type SCDynamicStoreCallBack = unsafe extern "C" fn(SCDynamicStoreRef, CFArrayRef, *mut c_void);

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(
            allocator: *const c_void,
            cstr: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFStringGetCString(
            string: CFStringRef,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
        fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> u8;
        fn CFDictionaryGetValue(dictionary: CFDictionaryRef, key: *const c_void) -> *const c_void;
        fn CFArrayGetCount(array: CFArrayRef) -> isize;
        fn CFArrayGetValueAtIndex(array: CFArrayRef, index: isize) -> *const c_void;
        fn CFArrayCreate(
            allocator: *const c_void,
            values: *const *const c_void,
            num_values: isize,
            callbacks: *const CFArrayCallBacks,
        ) -> CFArrayRef;
        fn CFRelease(cf: *const c_void);
        static kCFTypeArrayCallBacks: CFArrayCallBacks;
        static kCFRunLoopDefaultMode: CFStringRef;
        fn CFRunLoopGetCurrent() -> CFRunLoopRef;
        fn CFRunLoopAddSource(
            run_loop: CFRunLoopRef,
            source: CFRunLoopSourceRef,
            mode: CFStringRef,
        );
        fn CFRunLoopRunInMode(
            mode: CFStringRef,
            seconds: f64,
            return_after_source_handled: u8,
        ) -> i32;
    }

    #[link(name = "SystemConfiguration", kind = "framework")]
    unsafe extern "C" {
        fn SCDynamicStoreCreate(
            allocator: *const c_void,
            name: CFStringRef,
            callout: SCDynamicStoreCallBack,
            context: *mut SCDynamicStoreContext,
        ) -> SCDynamicStoreRef;
        fn SCDynamicStoreSetNotificationKeys(
            store: SCDynamicStoreRef,
            keys: CFArrayRef,
            patterns: CFArrayRef,
        ) -> u8;
        fn SCDynamicStoreCreateRunLoopSource(
            allocator: *const c_void,
            store: SCDynamicStoreRef,
            order: isize,
        ) -> CFRunLoopSourceRef;
        fn SCDynamicStoreCopyValue(store: SCDynamicStoreRef, key: CFStringRef) -> CFTypeRef;
        fn SCNetworkInterfaceCopyAll() -> CFArrayRef;
        fn SCNetworkInterfaceGetBSDName(interface: CFTypeRef) -> CFStringRef;
        fn SCNetworkInterfaceGetInterfaceType(interface: CFTypeRef) -> CFStringRef;
        static kSCNetworkInterfaceTypeIEEE80211: CFStringRef;
        static kSCNetworkInterfaceTypeEthernet: CFStringRef;
    }

    #[repr(C)]
    struct SockAddr {
        sa_len: u8,
        sa_family: u8,
        sa_data: [u8; 14],
    }

    #[repr(C)]
    struct SockAddrIn {
        sin_len: u8,
        sin_family: u8,
        sin_port: u16,
        sin_addr: [u8; 4],
        sin_zero: [u8; 8],
    }

    #[repr(C)]
    struct IfAddrs {
        ifa_next: *mut IfAddrs,
        ifa_name: *mut c_char,
        ifa_flags: u32,
        ifa_addr: *mut SockAddr,
        ifa_netmask: *mut SockAddr,
        ifa_dstaddr: *mut SockAddr,
        ifa_data: *mut c_void,
    }

    unsafe extern "C" {
        fn getifaddrs(ifap: *mut *mut IfAddrs) -> c_int;
        fn freeifaddrs(ifa: *mut IfAddrs);
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Obj;
        fn sel_registerName(name: *const c_char) -> Obj;
        fn objc_msgSend();
        fn objc_allocateClassPair(superclass: Obj, name: *const c_char, extra: usize) -> Obj;
        fn class_addMethod(
            class: Obj,
            selector: Obj,
            imp: *const c_void,
            types: *const c_char,
        ) -> u8;
        fn objc_registerClassPair(class: Obj);
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        static NSWorkspaceDidWakeNotification: *const c_void;
    }

    type MsgSendObj0 = unsafe extern "C" fn(Obj, Obj) -> Obj;
    type MsgSendVoid4 = unsafe extern "C" fn(Obj, Obj, Obj, Obj, Obj, Obj);

    fn selector(name: &str) -> Obj {
        let c = CString::new(name).expect("static selector");
        unsafe { sel_registerName(c.as_ptr()) }
    }

    fn class(name: &str) -> Obj {
        let c = CString::new(name).expect("static class");
        unsafe { objc_getClass(c.as_ptr()) }
    }

    unsafe fn send_obj0(receiver: Obj, sel: Obj) -> Obj {
        let send: MsgSendObj0 = unsafe { std::mem::transmute(objc_msgSend as *const () as usize) };
        unsafe { send(receiver, sel) }
    }

    unsafe fn send_void4(receiver: Obj, sel: Obj, a: Obj, b: Obj, c: Obj) {
        let send: MsgSendVoid4 = unsafe { std::mem::transmute(objc_msgSend as *const () as usize) };
        unsafe { send(receiver, sel, a, b, c, ptr::null_mut()) };
    }

    /// Raw pointer-valued CFString from a Rust string; caller releases it.
    unsafe fn cf_string(text: &str) -> CFStringRef {
        let Ok(c) = CString::new(text) else {
            return ptr::null();
        };
        unsafe { CFStringCreateWithCString(ptr::null(), c.as_ptr(), CF_STRING_ENCODING_UTF8) }
    }

    unsafe fn cf_string_to_string(string: CFStringRef) -> Option<String> {
        if string.is_null() {
            return None;
        }
        let mut buffer: [c_char; 256] = [0; 256];
        let ok = unsafe {
            CFStringGetCString(
                string,
                buffer.as_mut_ptr(),
                buffer.len() as isize,
                CF_STRING_ENCODING_UTF8,
            )
        };
        if ok == 0 {
            return None;
        }
        let text = unsafe { CStr::from_ptr(buffer.as_ptr()) };
        text.to_str().ok().map(str::to_string)
    }

    unsafe fn primary_interface(store: SCDynamicStoreRef) -> Option<String> {
        if store.is_null() {
            return None;
        }
        let key = unsafe { cf_string("State:/Network/Global/IPv4") };
        if key.is_null() {
            return None;
        }
        let dictionary = unsafe { SCDynamicStoreCopyValue(store, key) };
        unsafe { CFRelease(key) };
        if dictionary.is_null() {
            return None;
        }
        let field = unsafe { cf_string("PrimaryInterface") };
        if field.is_null() {
            unsafe { CFRelease(dictionary) };
            return None;
        }
        let value =
            unsafe { CFDictionaryGetValue(dictionary as CFDictionaryRef, field) as CFTypeRef };
        let name = if value.is_null() {
            None
        } else {
            unsafe { cf_string_to_string(value as CFStringRef) }
        };
        unsafe {
            CFRelease(field);
            CFRelease(dictionary);
        }
        name
    }

    unsafe fn interface_kind(bsd_name: &str) -> NetworkPathKind {
        let all = unsafe { SCNetworkInterfaceCopyAll() };
        if all.is_null() {
            return NetworkPathKind::Other;
        }
        let target = unsafe { cf_string(bsd_name) };
        if target.is_null() {
            unsafe { CFRelease(all) };
            return NetworkPathKind::Other;
        }
        let mut kind = NetworkPathKind::Other;
        let count = unsafe { CFArrayGetCount(all) };
        for index in 0..count {
            let interface = unsafe { CFArrayGetValueAtIndex(all, index) };
            if interface.is_null() {
                continue;
            }
            let name = unsafe { SCNetworkInterfaceGetBSDName(interface) };
            if name.is_null() || unsafe { CFEqual(name, target) } == 0 {
                continue;
            }
            let interface_type = unsafe { SCNetworkInterfaceGetInterfaceType(interface) };
            if !interface_type.is_null() {
                let wifi = unsafe { kSCNetworkInterfaceTypeIEEE80211 };
                let ethernet = unsafe { kSCNetworkInterfaceTypeEthernet };
                if !wifi.is_null() && unsafe { CFEqual(interface_type, wifi) } != 0 {
                    kind = NetworkPathKind::Wifi;
                } else if !ethernet.is_null() && unsafe { CFEqual(interface_type, ethernet) } != 0 {
                    kind = NetworkPathKind::Wired;
                }
            }
            break;
        }
        unsafe {
            CFRelease(target);
            CFRelease(all);
        }
        kind
    }

    unsafe fn lan_ipv4_addresses() -> Vec<String> {
        let mut list: *mut IfAddrs = ptr::null_mut();
        if unsafe { getifaddrs(&mut list) } != 0 {
            return Vec::new();
        }
        let mut addresses = Vec::new();
        let mut cursor = list;
        while !cursor.is_null() {
            let ifa = unsafe { &*cursor };
            cursor = ifa.ifa_next;
            if ifa.ifa_addr.is_null() {
                continue;
            }
            let family = unsafe { (*ifa.ifa_addr).sa_family };
            if family != AF_INET {
                continue;
            }
            if ifa.ifa_flags & IFF_UP == 0 || ifa.ifa_flags & IFF_LOOPBACK != 0 {
                continue;
            }
            let addr = unsafe { &*(ifa.ifa_addr as *const SockAddrIn) };
            if addr.sin_addr == [0, 0, 0, 0] {
                continue;
            }
            let ip = Ipv4Addr::new(
                addr.sin_addr[0],
                addr.sin_addr[1],
                addr.sin_addr[2],
                addr.sin_addr[3],
            );
            let name = if ifa.ifa_name.is_null() {
                String::from("?")
            } else {
                unsafe { CStr::from_ptr(ifa.ifa_name) }
                    .to_string_lossy()
                    .into_owned()
            };
            addresses.push(format!("{name}={ip}"));
        }
        if !list.is_null() {
            unsafe { freeifaddrs(list) };
        }
        addresses.sort();
        addresses.dedup();
        addresses
    }

    unsafe fn snapshot(store: SCDynamicStoreRef) -> NetworkSnapshot {
        let primary = unsafe { primary_interface(store) };
        let kind = match &primary {
            Some(name) => unsafe { interface_kind(name) },
            None => NetworkPathKind::Other,
        };
        let lan_ipv4 = unsafe { lan_ipv4_addresses() };
        NetworkSnapshot {
            primary_interface: primary,
            primary_kind: kind,
            lan_ipv4,
        }
    }

    struct NetworkWatcher {
        sender: Sender<HostRecoveryEvent>,
        previous: Option<NetworkSnapshot>,
    }

    impl NetworkWatcher {
        fn poll(&mut self, store: SCDynamicStoreRef) {
            let current = unsafe { snapshot(store) };
            if let Some(previous) = &self.previous {
                for event in diff_network_snapshots(previous, &current) {
                    let _ = self.sender.send(event);
                }
            }
            self.previous = Some(current);
        }
    }

    /// SCDynamicStore notification callback. It only wakes the run loop; the
    /// observer thread then samples and diffs the actual network state, so no
    /// event is synthesized from the callback itself.
    unsafe extern "C" fn network_store_changed(
        _store: SCDynamicStoreRef,
        _changed_keys: CFArrayRef,
        _info: *mut c_void,
    ) {
    }

    fn cf_array(strings: &[&str]) -> CFArrayRef {
        let mut refs: Vec<CFStringRef> = Vec::with_capacity(strings.len());
        for text in strings {
            let value = unsafe { cf_string(text) };
            if !value.is_null() {
                refs.push(value);
            }
        }
        let array = unsafe {
            CFArrayCreate(
                ptr::null(),
                refs.as_ptr() as *const *const c_void,
                refs.len() as isize,
                &kCFTypeArrayCallBacks,
            )
        };
        for value in refs {
            unsafe { CFRelease(value) };
        }
        array
    }

    fn network_thread(sender: Sender<HostRecoveryEvent>, stop: Arc<AtomicBool>) {
        unsafe {
            let name = cf_string("ProxyBotHostRecovery");
            let mut context = SCDynamicStoreContext {
                version: 0,
                info: ptr::null_mut(),
                retain: ptr::null(),
                release: ptr::null(),
                copy_description: ptr::null(),
            };
            let store = if name.is_null() {
                ptr::null()
            } else {
                SCDynamicStoreCreate(ptr::null(), name, network_store_changed, &mut context)
            };
            if !name.is_null() {
                CFRelease(name);
            }
            let mut watcher = NetworkWatcher {
                sender,
                previous: None,
            };
            if !store.is_null() {
                let keys = cf_array(&[
                    "State:/Network/Global/IPv4",
                    "State:/Network/Global/PrimaryService",
                ]);
                let patterns = cf_array(&["State:/Network/Service/.*/IPv4"]);
                if !keys.is_null() && !patterns.is_null() {
                    let _ = SCDynamicStoreSetNotificationKeys(store, keys, patterns);
                }
                if !keys.is_null() {
                    CFRelease(keys);
                }
                if !patterns.is_null() {
                    CFRelease(patterns);
                }
                let source = SCDynamicStoreCreateRunLoopSource(ptr::null(), store, 0);
                if !source.is_null() {
                    let run_loop = CFRunLoopGetCurrent();
                    CFRunLoopAddSource(run_loop, source, kCFRunLoopDefaultMode);
                    CFRelease(source);
                }
            }
            watcher.poll(store);
            while !stop.load(Ordering::Acquire) {
                if store.is_null() {
                    thread::sleep(super::NETWORK_SAMPLE_INTERVAL);
                } else {
                    CFRunLoopRunInMode(
                        kCFRunLoopDefaultMode,
                        super::NETWORK_SAMPLE_INTERVAL.as_secs_f64(),
                        1,
                    );
                }
                watcher.poll(store);
            }
            if !store.is_null() {
                CFRelease(store);
            }
        }
    }

    fn helper_thread(
        host: RealHostSystem,
        sender: Sender<HostRecoveryEvent>,
        stop: Arc<AtomicBool>,
    ) {
        let mut adapter = HostSystemHealthAdapter::new(&host);
        let mut monitor = HelperPresenceMonitor::new();
        while !stop.load(Ordering::Acquire) {
            // Autorelease pool for the ObjC SMAppService/NSString objects
            // created by the probe on this non-main thread.
            let pool = unsafe { objc_autoreleasePoolPush() };
            let events = monitor.sample(&mut adapter);
            unsafe { objc_autoreleasePoolPop(pool) };
            for event in events {
                let _ = sender.send(event);
            }
            let mut waited = Duration::ZERO;
            while waited < super::HELPER_SAMPLE_INTERVAL && !stop.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(100));
                waited += Duration::from_millis(100);
            }
        }
    }

    static WAKE_SENDER: OnceLock<Mutex<Option<Sender<HostRecoveryEvent>>>> = OnceLock::new();
    static WAKE_OBSERVER_INSTALLED: Once = Once::new();
    static WAKE_OBSERVER: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn on_workspace_wake(_this: Obj, _cmd: Obj, _notification: Obj) {
        if let Some(cell) = WAKE_SENDER.get() {
            if let Ok(guard) = cell.lock() {
                if let Some(sender) = guard.as_ref() {
                    let _ = sender.send(HostRecoveryEvent::SystemWake);
                }
            }
        }
    }

    unsafe fn register_wake_observer() {
        let workspace_class = class("NSWorkspace");
        let nsobject_class = class("NSObject");
        if workspace_class.is_null() || nsobject_class.is_null() {
            return;
        }
        let observer_class = unsafe {
            objc_allocateClassPair(nsobject_class, c"PBHostRecoveryWakeObserver".as_ptr(), 0)
        };
        if observer_class.is_null() {
            return;
        }
        let wake_selector = selector("handleProxyBotWake:");
        let types = c"v@:@";
        let added = unsafe {
            class_addMethod(
                observer_class,
                wake_selector,
                on_workspace_wake as *const c_void,
                types.as_ptr(),
            )
        };
        if added == 0 {
            return;
        }
        unsafe { objc_registerClassPair(observer_class) };
        let observer = unsafe { send_obj0(observer_class, selector("alloc")) };
        if observer.is_null() {
            return;
        }
        let observer = unsafe { send_obj0(observer, selector("init")) };
        if observer.is_null() {
            return;
        }
        let workspace = unsafe { send_obj0(workspace_class, selector("sharedWorkspace")) };
        if workspace.is_null() {
            return;
        }
        let center = unsafe { send_obj0(workspace, selector("notificationCenter")) };
        if center.is_null() {
            return;
        }
        let wake_name = unsafe { NSWorkspaceDidWakeNotification };
        if wake_name.is_null() {
            return;
        }
        unsafe {
            send_void4(
                center,
                selector("addObserver:selector:name:object:"),
                observer,
                wake_selector,
                wake_name as Obj,
            )
        };
        WAKE_OBSERVER.store(observer as usize, Ordering::Release);
    }

    fn install_wake_observer(sender: Sender<HostRecoveryEvent>) -> bool {
        let cell = WAKE_SENDER.get_or_init(|| Mutex::new(None));
        if let Ok(mut guard) = cell.lock() {
            *guard = Some(sender);
        }
        WAKE_OBSERVER_INSTALLED.call_once(|| unsafe { register_wake_observer() });
        WAKE_OBSERVER.load(Ordering::Acquire) != 0
    }

    pub(super) fn start(host: RealHostSystem) -> PlatformHostRecoverySource {
        let events = ChannelRecoveryEventSource::new();
        let sender = events.sender();
        let stop = Arc::new(AtomicBool::new(false));
        // The caller is lifecycle::setup on the UI/main thread, where the
        // NSWorkspace notification center delivers its notifications.
        let _ = install_wake_observer(sender.clone());
        let mut threads = Vec::new();
        let network_sender = sender.clone();
        let network_stop = stop.clone();
        if let Ok(handle) = thread::Builder::new()
            .name("pb2-recovery-network".into())
            .spawn(move || network_thread(network_sender, network_stop))
        {
            threads.push(handle);
        }
        let helper_stop = stop.clone();
        if let Ok(handle) = thread::Builder::new()
            .name("pb2-recovery-helper".into())
            .spawn(move || helper_thread(host, sender, helper_stop))
        {
            threads.push(handle);
        }
        PlatformHostRecoverySource {
            events,
            stop,
            threads,
        }
    }
}
