//! `RuneUi` adapter boundary: owns `App`/`AppSpec`/`Runtime`, event-loop hooks, headless
//! tooling and the frame-encoded telemetry wiring. No core/engine type depends on Rune.

use crate::app::{AppState, LatencyStatsSnapshot, SnapshotState};
use crate::components;
use crate::lifecycle;
use rune::{App, AppSpec};

pub struct RuneUi;

impl RuneUi {
    pub fn app_spec() -> AppSpec<AppState> {
        AppSpec {
            setup: Some(lifecycle::setup),
            poll: Some(lifecycle::poll),
            on_key: Some(lifecycle::on_key),
            ..AppSpec::new(
                "ProxyBot Rune Shell",
                (920.0, 720.0),
                AppState::default,
                components::view,
            )
        }
    }

    pub fn build_app() -> App<AppState> {
        Self::build_app_with_state(AppState::default())
    }

    pub fn build_app_with_state(state: AppState) -> App<AppState> {
        let latency = state.latency.clone();
        App::new(Self::app_spec())
            .with_state(state)
            .settle_ready(std::time::Duration::from_secs(8), |state: &AppState| {
                matches!(
                    state.snapshot,
                    SnapshotState::Ready(_) | SnapshotState::Error(_)
                )
            })
            .cpu_first(rune::CpuFirst::Auto)
            .on_quit(lifecycle::quit_cleanup)
            .on_close(lifecycle::quit_cleanup)
            .on_frame_encoded(move |encoded| {
                LatencyStatsSnapshot::record_frame(
                    &latency,
                    encoded.update_ms(),
                    encoded.encode_ms(),
                    encoded.input_to_frame(),
                    Some(encoded.at()),
                );
            })
    }

    #[cfg(test)]
    pub fn headless_with_state(state: AppState) -> rune::Runtime<AppState> {
        Self::build_app_with_state(state)
            .headless_runtime((920.0, 720.0), rune::Env::new(false, 1.0))
    }

    pub fn run_native() -> Result<(), String> {
        Self::build_app().try_run()
    }
}
