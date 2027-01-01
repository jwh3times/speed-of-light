//! What an apply or a return to stock did, item by item, in plain language (GUI-3).

use serde::Serialize;
use sol_core::device::DeviceId;
use sol_core::profile::Profile;
use sol_core::tuner::{ApplyReport, BlockCause, ItemReport, Outcome};

/// The last apply or return to stock, as the service reported it.
#[derive(Debug, Clone)]
pub(crate) struct ApplyResult {
    /// Set when it is shown: see [`ResultView::number`].
    pub number: u64,
    pub what: What,
    pub devices: Vec<DeviceOutcome>,
    /// The service refused the whole request, in its words.
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) enum What {
    /// The profile exactly as it was sent: *Apply anyway* sends it again.
    Apply(Profile),
    FansAuto,
    Unknown,
    Reset,
}

#[derive(Debug, Clone)]
pub(crate) struct DeviceOutcome {
    pub label: String,
    pub report: ApplyReport,
}

impl DeviceOutcome {
    /// Whether *Apply anyway* is offered: an item was blocked only because it is unverified. Never
    /// for a return to stock, which the matrix never blocks.
    pub fn unverified(&self) -> Vec<&ItemReport> {
        self.report
            .items
            .iter()
            .filter(|i| matches!(i.outcome, Outcome::Blocked { cause: BlockCause::Unverified, .. }))
            .collect()
    }
}

impl ApplyResult {
    pub fn device(&self, id: &DeviceId) -> Option<&DeviceOutcome> {
        self.devices.iter().find(|d| d.report.device == *id)
    }

    pub fn all_applied(&self) -> bool {
        self.error.is_none()
            && !self.devices.is_empty()
            && self.devices.iter().all(|d| d.report.all_applied())
    }

    pub fn view(&self) -> ResultView {
        let all_applied = self.all_applied();
        let (title, summary) = match (&self.what, &self.error) {
            (What::Unknown, _) => (
                "Write outcome unknown".into(),
                "No reliable reply arrived. Check the current status before trying again.".into(),
            ),
            (What::FansAuto, Some(e)) => ("Fans not returned to firmware".into(), e.clone()),
            (What::FansAuto, None) if all_applied => {
                ("Fans returned to firmware".into(), "Power and clock settings are unchanged.".into())
            }
            (What::FansAuto, None) if self.devices.is_empty() => {
                ("Fans not returned to firmware".into(), "The service couldn't find the selected GPU.".into())
            }
            (What::FansAuto, None) => {
                ("Fan recovery incomplete".into(), "Check the fan result below.".into())
            }
            (What::Apply(p), Some(e)) => {
                (format!("\"{}\" wasn't applied", p.name), format!("The service refused it: {e}"))
            }
            (What::Reset, Some(e)) => {
                ("Not returned to stock".into(), format!("The service refused it: {e}"))
            }
            (What::Apply(p), None) if self.devices.is_empty() => (
                format!("\"{}\" wasn't applied", p.name),
                "It applies to no GPU the service manages, so nothing changed.".into(),
            ),
            (What::Reset, None) if self.devices.is_empty() => {
                ("Nothing to return to stock".into(), "The service manages no GPU it could reset.".into())
            }
            (What::Apply(p), None) if all_applied => {
                (format!("Applied \"{}\"", p.name), "Every item is in effect.".into())
            }
            (What::Apply(p), None) => (
                format!("Applied \"{}\" in part", p.name),
                "Not every item is in effect: each one below says why.".into(),
            ),
            (What::Reset, None) if all_applied => (
                "Returned to stock".into(),
                "Back to the default power limit, no clock offsets, and the fans under firmware control."
                    .into(),
            ),
            (What::Reset, None) => (
                "Returned to stock in part".into(),
                "Not every item went back to stock: each one below says why.".into(),
            ),
        };
        let offers = matches!(self.what, What::Apply(_));
        ResultView {
            number: self.number,
            title,
            summary,
            all_applied,
            devices: self
                .devices
                .iter()
                .map(|d| DeviceResultView {
                    device: d.report.device.to_string(),
                    label: d.label.clone(),
                    items: d.report.items.iter().map(ItemView::from_report).collect(),
                    apply_anyway: offers && !d.unverified().is_empty(),
                })
                .collect(),
        }
    }
}

/// An apply's or a return to stock's result.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResultView {
    /// Which result this is: each apply, *Apply anyway* and return to stock makes a new number,
    /// even when it reads the same as the last, so the window announces each one once.
    pub number: u64,
    pub title: String,
    pub summary: String,
    pub all_applied: bool,
    pub devices: Vec<DeviceResultView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeviceResultView {
    pub device: String,
    pub label: String,
    pub items: Vec<ItemView>,
    /// An item was blocked as unverified: offer *Apply anyway*, once, for this GPU.
    pub apply_anyway: bool,
}

/// The five outcomes of a write (SAF-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeKind {
    Applied,
    NotEnforced,
    Rejected,
    Blocked,
    Failed,
}

/// One item's outcome, explained.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ItemView {
    /// What was set, such as `core offset +100 MHz`.
    pub item: String,
    pub outcome: OutcomeKind,
    /// The outcome's name: Applied, Not enforced, Rejected, Blocked or Failed.
    pub label: String,
    /// What it means, in plain language.
    pub explanation: String,
    /// For Not enforced: the value set, and the one the driver reads back.
    pub wanted: Option<String>,
    pub reads_back: Option<String>,
    /// The service's own words, when it gave any.
    pub detail: Option<String>,
    /// For Blocked: point to the hardware-report guide, which is how a combination gets verified.
    pub hardware_report: bool,
}

impl ItemView {
    fn from_report(i: &ItemReport) -> Self {
        let item = i.item.clone();
        let plain = |outcome, label: &str, explanation: &str, detail: Option<&String>| ItemView {
            item: item.clone(),
            outcome,
            label: label.into(),
            explanation: explanation.into(),
            wanted: None,
            reads_back: None,
            detail: detail.cloned(),
            hardware_report: false,
        };
        match &i.outcome {
            Outcome::Applied => plain(
                OutcomeKind::Applied,
                "Applied",
                "In effect: the service set it, and the driver took it.",
                None,
            ),
            Outcome::NotEnforced { expected, actual } => ItemView {
                wanted: Some(expected.clone()),
                reads_back: Some(actual.clone()),
                ..plain(
                    OutcomeKind::NotEnforced,
                    "Not enforced",
                    "Not in effect: the driver accepted the value but reads back a different one, so the card isn't running what you asked for.",
                    None,
                )
            },
            Outcome::Rejected { reason } => plain(
                OutcomeKind::Rejected,
                "Rejected",
                "Not written: the service checked it and refused it before touching the card. The reason is below: a value outside the driver's range or your service config's caps, or a setting this card doesn't have.",
                Some(reason),
            ),
            // The service's reason is written for the command line (`--allow-unverified`): here,
            // the explanation and *Apply anyway* say it.
            Outcome::Blocked { cause: BlockCause::Unverified, .. } => ItemView {
                hardware_report: true,
                ..plain(
                    OutcomeKind::Blocked,
                    "Blocked",
                    "Not written: the compatibility matrix has no verified entry for this on your driver and card, so the service won't write it unless you say so. It's a safety check, not a fault. You can apply it anyway, once, and a hardware report gets it verified for everyone.",
                    None,
                )
            },
            Outcome::Blocked { cause: BlockCause::Broken, reason } => ItemView {
                hardware_report: true,
                ..plain(
                    OutcomeKind::Blocked,
                    "Blocked",
                    "Not written: the compatibility matrix lists this as known broken on your driver and card, so the service never writes it, and it can't be applied anyway. Return to stock still works.",
                    Some(reason),
                )
            },
            Outcome::Failed { error } => plain(
                OutcomeKind::Failed,
                "Failed",
                "Not in effect: the driver returned an error when the service wrote it.",
                Some(error),
            ),
        }
    }
}
