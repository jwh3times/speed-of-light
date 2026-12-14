//! The GUI core: everything the tray client decides, with no window and no transport of its own.
//!
//! [`GuiCore`] owns the connection to the service (a `sol-ipc` [`Client`](sol_ipc::framing::Client)
//! over whatever stream a [`Connector`] opens), the 1 Hz `Status` poll and the latest snapshot,
//! and turns them into a [`View`] for the window and the tray. The Tauri commands in `main.rs` only
//! call it, and the frontend only presents what it returns: there are no rules in JavaScript
//! (ADR 0005). It is tested against the real `Service` on simulated GPUs over in-memory streams
//! (`tests/core.rs`), with a fake [`Platform`], the per-OS module, standing in for what differs
//! by OS (`tests/profiles.rs`).
//!
//! The GUI is a client like any other (ADR 0004): it reaches the service only through the
//! documented protocol, never runs a service of its own and never touches hardware. The one
//! exception is reading the installed startup profile's copy, so the app rules can go back to it
//! (ADR 0007).

mod apps;
mod connection;
mod core;
mod fans;
mod history;
mod manager;
#[cfg(windows)]
pub mod pipe;
mod platform;
mod results;
mod store;
mod tuning;
mod view;
#[cfg(windows)]
pub mod windows;

pub use apps::{AppRuleView, AppsView};
pub use connection::{Connector, Unreachable};
pub use core::GuiCore;
pub use fans::{
    Critical, CurveView, FanControl, FanModeChoice, FanTuningField, FixedDuty, Floor, Marker, ModeOption,
    PointView, TuningFieldView,
};
pub use history::{ChartView, History, HistoryView, SeriesView};
pub use manager::{
    AutostartView, Elevation, ElevationDone, ManagedProfile, ManagerView, NoticeKind, NoticeView, TrayProfile,
};
pub use platform::{NotRun, Platform};
pub use results::{DeviceResultView, ItemView, OutcomeKind, ResultView};
pub use store::ProfileFile;
pub use tuning::{
    AfterAnswer, Answer, Choice, DeviceChoice, DraftTab, DraftView, OffsetControl, PowerControl, PowerUnit,
    QuestionView, TuningView,
};
pub use view::{
    BackendView, DeviceView, GuardView, NOT_AVAILABLE, Reading, ServiceView, StartupProfileView,
    StartupState, View,
};

/// How often the GUI asks for `Status`: from start to quit, window open or not. It feeds the
/// dashboard and the tray tooltip; nothing is streamed.
pub const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

/// How often the GUI looks at which applications run, for the app rules (#19): a launch or an
/// exit is switched for within this long. A process snapshot needs no rights, unlike process-start
/// events (ADR 0007).
pub const APPS_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

/// Where a Blocked result points: the hardware-report guide, which is how a driver and card
/// combination gets verified in the compatibility matrix.
pub const HARDWARE_REPORT_URL: &str =
    "https://github.com/jwh3times/speed-of-light/issues/new?template=hardware-report.yml";

/// The GUI's version, the same as the release it shipped in.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
