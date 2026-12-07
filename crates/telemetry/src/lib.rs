//! Logging and Sentry: errors, crashes, traces, logs and metrics.
//!
//! Code records telemetry through `tracing`: spans become Sentry transactions and
//! spans, events become Sentry logs, and `error!` events also become Sentry issues.
//! Panics are reported as crashes. Metrics have no `tracing` API and go through
//! [`metrics`] instead.
//!
//! Hermit always prints its own log lines to stderr, filtered by `RUST_LOG`. It sends
//! telemetry to the first DSN it finds:
//!
//! 1. `SENTRY_DSN` in the environment at runtime (set but empty turns sending off);
//! 2. `HERMIT_SENTRY_DSN`, set in the environment when Hermit is compiled.
//!
//! Without either, nothing is sent. The user can also turn sending off in the
//! settings window, which takes effect at once through [`TelemetrySwitch`].
//!
//! Sent data must not identify the user: log file system paths through
//! [`private_path`].

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use anyhow::Context as _;
use sentry::integrations::tracing::{ErrorLayer, LogLayer, SpanLayer};
use sentry::protocol::{DebugImage, Event};
use sentry::transports::DefaultTransportFactory;
use sentry::types::Dsn;
use sentry::{
    ClientInitGuard, ClientOptions, Envelope, SessionMode, Transport, TransportFactory,
    TransportOptions,
};
use tracing::Level;
use tracing_subscriber::filter::{EnvFilter, Targets};
use tracing_subscriber::prelude::*;

/// Reported as the server name, in place of the host name Sentry would send.
const SERVICE_NAME: &str = "hermit";

/// The production DSN, baked in at compile time. Builds without it send nothing
/// unless `SENTRY_DSN` is set. A DSN only allows sending events, but it can be read
/// out of the binary: anyone can send to it.
const BUILT_IN_DSN: Option<&str> = option_env!("HERMIT_SENTRY_DSN");

/// How long quitting waits for the last events to go out.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

/// Stderr filter when `RUST_LOG` is unset.
const DEFAULT_LOG_FILTER: &str = "hermit=info";

/// What the targets of Hermit's own spans and events start with: the app is
/// the `hermit` crate, and every other crate of Hermit's is named `hermit_…`.
const OWN_TARGETS: &str = "hermit";

/// Keeps the Sentry client running; dropping it flushes and stops it.
#[must_use = "telemetry stops when this is dropped"]
pub struct Telemetry {
    client: Option<ClientInitGuard>,
    switch: TelemetrySwitch,
}

impl Telemetry {
    /// Turns sending on and off while Hermit runs.
    pub fn switch(&self) -> TelemetrySwitch {
        self.switch.clone()
    }

    /// Ends the session, sends pending telemetry and stops sending. Waits at most
    /// [`SHUTDOWN_TIMEOUT`]; later calls do nothing.
    pub fn shutdown(&mut self) {
        let Some(client) = self.client.take() else {
            return;
        };
        // The session lives on this thread's hub, not the one the thread below gets.
        sentry::end_session();

        // Sending is blocking HTTP: run it off this thread so an unreachable server
        // cannot stall quitting.
        let (done, finished) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("telemetry-shutdown".to_owned())
            .spawn(move || {
                drop(client);
                // The receiver is gone only when shutdown already timed out.
                done.send(()).ok();
            });
        match spawned {
            Ok(_) => {
                // A little longer than the client's own timeout, which it applies to
                // the queue and not to a request already in flight.
                if finished
                    .recv_timeout(SHUTDOWN_TIMEOUT + Duration::from_millis(500))
                    .is_err()
                {
                    tracing::warn!(
                        timeout_secs = SHUTDOWN_TIMEOUT.as_secs(),
                        "telemetry did not flush in time"
                    );
                }
            }
            Err(error) => tracing::warn!(%error, "could not flush telemetry"),
        }
    }
}

impl Drop for Telemetry {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Turns sending telemetry on and off. Telemetry is still recorded while off, but
/// none of it leaves the machine: the transport drops it.
#[derive(Clone, Debug)]
pub struct TelemetrySwitch {
    sending: Arc<AtomicBool>,
}

impl TelemetrySwitch {
    pub fn set(&self, sending: bool) {
        if self.sending.swap(sending, Ordering::Relaxed) != sending {
            if sending {
                tracing::info!("telemetry turned on");
            } else {
                tracing::info!("telemetry turned off");
            }
        }
    }
}

/// Installs the global `tracing` subscriber and, when a DSN is configured, the
/// Sentry client, sending only while `sending` (see [`TelemetrySwitch`]). Records
/// from the `log` crate (GPUI and other dependencies) are routed through `tracing`
/// too. `version` is Hermit's, which Sentry groups reports by.
///
/// # Panics
///
/// When a global `tracing` subscriber or `log` logger is already installed.
pub fn init(sending: bool, version: &str) -> Telemetry {
    let switch = TelemetrySwitch {
        sending: Arc::new(AtomicBool::new(sending)),
    };
    let env = |name: &str| std::env::var(name).ok();
    let dsn = resolve_dsn(env, BUILT_IN_DSN).map(|(dsn, source)| {
        dsn.parse::<Dsn>()
            .map(|dsn| (dsn, source))
            .with_context(|| format!("{source} is not a valid Sentry DSN"))
    });
    let client = match &dsn {
        Some(Ok((dsn, _))) => Some(sentry::init(client_options(dsn.clone(), &switch, version))),
        Some(Err(_)) | None => None,
    };

    let stderr_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_LOG_FILTER));
    let sentry_layer = client.as_ref().map(|_| {
        SpanLayer::new()
            .with_filter(own(export_level()))
            .and_then(LogLayer::new().with_filter(own(export_level())))
            .and_then(ErrorLayer::new().with_filter(own(Level::ERROR)))
    });
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(stderr_filter))
        .with(sentry_layer)
        .init();

    match dsn {
        Some(Ok((_, source))) if sending => {
            tracing::info!(dsn = %source, "sending telemetry to Sentry");
        }
        Some(Ok(_)) => tracing::info!("telemetry is off in the settings"),
        Some(Err(error)) => tracing::warn!("telemetry is off: {error:#}"),
        None => tracing::debug!("telemetry is off: no Sentry DSN"),
    }
    Telemetry { client, switch }
}

/// Formats `path` with the user's home directory replaced by `~`, so log lines
/// (which are sent) do not carry the user name.
pub fn private_path(path: &Path) -> PrivatePath<'_> {
    PrivatePath {
        path,
        home: std::env::home_dir(),
    }
}

/// A path that displays without the user's home directory; see [`private_path`].
pub struct PrivatePath<'a> {
    path: &'a Path,
    home: Option<PathBuf>,
}

impl fmt::Display for PrivatePath<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let relative = self
            .home
            .as_deref()
            .filter(|home| !home.as_os_str().is_empty())
            .and_then(|home| self.path.strip_prefix(home).ok());
        match relative {
            Some(relative) if relative.as_os_str().is_empty() => f.write_str("~"),
            Some(relative) => {
                write!(f, "~{}{}", std::path::MAIN_SEPARATOR, relative.display())
            }
            None => self.path.display().fmt(f),
        }
    }
}

/// Product metrics, sent to Sentry. `tracing` has no metrics API, so these are the
/// one kind of telemetry not recorded through it. They do nothing while telemetry is
/// off.
pub mod metrics {
    use std::time::Duration;

    use sentry::protocol::Unit;

    /// Attributes to filter and group a metric by. Keep them low-cardinality and free
    /// of anything that identifies the user.
    pub type Attributes<'a> = &'a [(&'static str, &'static str)];

    /// Counts one occurrence of `name`.
    pub fn count(name: &'static str, attributes: Attributes<'_>) {
        attributes
            .iter()
            .fold(
                sentry::metrics::counter(name, 1),
                |metric, &(key, value)| metric.attribute(key, value),
            )
            .capture();
    }

    /// Records how long something named `name` took.
    pub fn duration(name: &'static str, duration: Duration, attributes: Attributes<'_>) {
        let milliseconds = duration.as_secs_f64() * 1000.0;
        attributes
            .iter()
            .fold(
                sentry::metrics::distribution(name, milliseconds).unit(Unit::Millisecond),
                |metric, &(key, value)| metric.attribute(key, value),
            )
            .capture();
    }
}

/// Spans and log events at this level and above are sent.
fn export_level() -> Level {
    if cfg!(debug_assertions) {
        Level::DEBUG
    } else {
        Level::INFO
    }
}

/// The share of traces sent: all of them in debug builds, 10% in release builds.
/// Sampling is per trace, so a trace is sent whole or not at all. Errors, logs and
/// metrics are not sampled.
fn traces_sample_rate() -> f32 {
    if cfg!(debug_assertions) { 1.0 } else { 0.1 }
}

/// Hermit's own spans and events at `level` and above. Sending other crates' events
/// would also send the HTTP client's diagnostics about sending them.
fn own(level: Level) -> Targets {
    Targets::new().with_target(OWN_TARGETS, level)
}

/// Where the DSN came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DsnSource {
    Environment,
    BuiltIn,
}

impl fmt::Display for DsnSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Environment => "SENTRY_DSN",
            Self::BuiltIn => "the built-in DSN",
        })
    }
}

/// The DSN to send to, or `None` when telemetry is off.
fn resolve_dsn(
    env: impl Fn(&str) -> Option<String>,
    built_in: Option<&'static str>,
) -> Option<(String, DsnSource)> {
    match env("SENTRY_DSN") {
        // Set but empty turns sending off, even in a build with a built-in DSN.
        Some(dsn) => {
            let dsn = dsn.trim();
            (!dsn.is_empty()).then(|| (dsn.to_owned(), DsnSource::Environment))
        }
        None => built_in
            .map(str::trim)
            .filter(|dsn| !dsn.is_empty())
            .map(|dsn| (dsn.to_owned(), DsnSource::BuiltIn)),
    }
}

/// The environment defaults to `development` in debug builds, `nightly` in nightly
/// builds and `production` in other release builds; `SENTRY_ENVIRONMENT` overrides it.
fn client_options(dsn: Dsn, switch: &TelemetrySwitch, version: &str) -> ClientOptions {
    let sending = switch.sending.load(Ordering::Relaxed);
    let mut options = ClientOptions::new()
        .release(format!("hermit@{version}"))
        .server_name(SERVICE_NAME)
        .send_default_pii(false)
        // One session per run, for crash-free rates per release. A run that starts
        // with sending off has none, rather than one the server sees only part of.
        .auto_session_tracking(sending)
        .session_mode(SessionMode::Application)
        .traces_sample_rate(traces_sample_rate())
        .shutdown_timeout(SHUTDOWN_TIMEOUT)
        .before_send({
            let home = std::env::home_dir();
            move |event| Some(scrub_event(event, home.as_deref()))
        });
    options.dsn = Some(dsn);
    options.transport = Some(Arc::new(GatedTransportFactory {
        sending: switch.sending.clone(),
    }));
    if std::env::var_os("SENTRY_ENVIRONMENT").is_none() && is_nightly(version) {
        options.environment = Some("nightly".into());
    }
    options
}

/// Sentry's own transport, behind the [`TelemetrySwitch`]. Everything the client
/// sends goes through its transport, so this is the one place to stop it.
struct GatedTransportFactory {
    sending: Arc<AtomicBool>,
}

impl TransportFactory for GatedTransportFactory {
    fn create_transport_with_options(&self, options: TransportOptions) -> Arc<dyn Transport> {
        Arc::new(GatedTransport {
            inner: DefaultTransportFactory.create_transport_with_options(options),
            sending: self.sending.clone(),
        })
    }
}

struct GatedTransport {
    inner: Arc<dyn Transport>,
    sending: Arc<AtomicBool>,
}

impl Transport for GatedTransport {
    fn send_envelope(&self, envelope: Envelope) {
        if self.sending.load(Ordering::Relaxed) {
            self.inner.send_envelope(envelope);
        }
    }

    fn flush(&self, timeout: Duration) -> bool {
        self.inner.flush(timeout)
    }

    fn shutdown(&self, timeout: Duration) -> bool {
        self.inner.shutdown(timeout)
    }
}

/// Whether the version is a nightly's, like `1.2.4-nightly29853462`.
fn is_nightly(version: &str) -> bool {
    version.split_once('-').is_some_and(|(_, pre)| {
        pre.split('.').any(|part| {
            part.strip_prefix("nightly").is_some_and(|minutes| {
                !minutes.is_empty() && minutes.bytes().all(|b| b.is_ascii_digit())
            })
        })
    })
}

/// Removes the home directory from the paths of the loaded libraries that crash
/// reports list, which would carry the user name when Hermit is installed under it.
fn scrub_event(mut event: Event<'static>, home: Option<&Path>) -> Event<'static> {
    for image in &mut event.debug_meta.to_mut().images {
        if let DebugImage::Symbolic(image) = image {
            image.name = PrivatePath {
                path: Path::new(&image.name),
                home: home.map(Path::to_path_buf),
            }
            .to_string();
        }
    }
    event
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use sentry::{Envelope, Transport};

    use super::{DsnSource, GatedTransport, TelemetrySwitch, is_nightly, own, resolve_dsn};

    #[derive(Default)]
    struct CountingTransport {
        sent: AtomicUsize,
    }

    impl Transport for CountingTransport {
        fn send_envelope(&self, _: Envelope) {
            self.sent.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn hermits_own_events_are_those_of_its_crates() {
        let own = own(tracing::Level::INFO);
        let info = tracing::Level::INFO;
        // The app, and a crate of Hermit's.
        assert!(own.would_enable("hermit", &info));
        assert!(own.would_enable("hermit_search::catalog", &info));
        // The HTTP client that sends the events.
        assert!(!own.would_enable("ureq::run", &info));
        assert!(!own.would_enable("hermit", &tracing::Level::DEBUG));
    }

    #[test]
    fn the_switch_stops_and_resumes_sending() {
        let inner = Arc::new(CountingTransport::default());
        let switch = TelemetrySwitch {
            sending: Arc::new(AtomicBool::new(true)),
        };
        let transport = GatedTransport {
            inner: inner.clone(),
            sending: switch.sending.clone(),
        };

        transport.send_envelope(Envelope::new());
        switch.set(false);
        transport.send_envelope(Envelope::new());
        switch.set(true);
        transport.send_envelope(Envelope::new());

        assert_eq!(inner.sent.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn tells_nightlies_from_releases() {
        assert!(is_nightly("1.2.4-nightly29853462"));
        assert!(!is_nightly("1.2.4"));
        assert!(!is_nightly("1.3.0-rc.1"));
        assert!(!is_nightly("1.3.0-nightly"));
    }

    const DSN: &str = "https://key@o1.ingest.sentry.io/2";

    fn env_of<'a>(vars: &'a [(&str, &str)]) -> impl Fn(&str) -> Option<String> + 'a {
        |name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[test]
    fn runtime_dsn_overrides_built_in_dsn() {
        let env = [("SENTRY_DSN", " https://other@example.com/1 ")];
        assert_eq!(
            resolve_dsn(env_of(&env), Some(DSN)),
            Some((
                "https://other@example.com/1".to_owned(),
                DsnSource::Environment
            ))
        );
    }

    #[test]
    fn built_in_dsn_is_used_without_variable() {
        assert_eq!(
            resolve_dsn(env_of(&[]), Some(DSN)),
            Some((DSN.to_owned(), DsnSource::BuiltIn))
        );
    }

    #[test]
    fn empty_runtime_dsn_turns_telemetry_off() {
        let env = [("SENTRY_DSN", "  ")];
        assert_eq!(resolve_dsn(env_of(&env), Some(DSN)), None);
    }

    #[test]
    fn no_dsn_means_off() {
        assert_eq!(resolve_dsn(env_of(&[]), None), None);
        assert_eq!(resolve_dsn(env_of(&[]), Some("")), None);
    }

    /// Unix paths only: on Windows, the part after `~` is joined with `\`.
    #[cfg(unix)]
    mod paths {
        use std::path::{Path, PathBuf};

        use sentry::protocol::{DebugImage, DebugMeta, Event, SymbolicDebugImage};

        use super::super::{PrivatePath, scrub_event};

        #[test]
        fn crash_reports_hide_home_directory() {
            let image = |name: &str| {
                DebugImage::Symbolic(SymbolicDebugImage {
                    name: name.to_owned(),
                    arch: None,
                    image_addr: 0.into(),
                    image_size: 0,
                    image_vmaddr: 0.into(),
                    id: Default::default(),
                    code_id: None,
                    debug_file: None,
                })
            };
            let event = Event {
                debug_meta: std::borrow::Cow::Owned(DebugMeta {
                    images: vec![
                        image("/home/alice/.local/bin/hermit"),
                        image("/usr/lib/libc.so.6"),
                    ],
                    ..DebugMeta::default()
                }),
                ..Event::default()
            };

            let event = scrub_event(event, Some(Path::new("/home/alice")));
            let names: Vec<_> = event
                .debug_meta
                .images
                .iter()
                .filter_map(|image| match image {
                    DebugImage::Symbolic(image) => Some(image.name.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(names, ["~/.local/bin/hermit", "/usr/lib/libc.so.6"]);
        }

        fn private(path: &str, home: &str) -> String {
            PrivatePath {
                path: Path::new(path),
                home: Some(PathBuf::from(home)),
            }
            .to_string()
        }

        #[test]
        fn private_path_hides_home_directory() {
            assert_eq!(
                private("/home/alice/.local/share/applications", "/home/alice"),
                "~/.local/share/applications"
            );
            assert_eq!(private("/home/alice", "/home/alice"), "~");
        }

        #[test]
        fn private_path_keeps_paths_outside_home() {
            assert_eq!(
                private("/run/user/1000/hermit.lock", "/home/alice"),
                "/run/user/1000/hermit.lock"
            );
            assert_eq!(private("/home/alice2/x", "/home/alice"), "/home/alice2/x");
        }
    }
}
