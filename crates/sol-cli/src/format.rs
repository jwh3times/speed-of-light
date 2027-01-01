//! Human-readable output. Every command also has `--json` for scripts.

use sol_core::device::{Capabilities, DeviceInfo, Telemetry};
use sol_core::tuner::{ApplyReport, Outcome};
use sol_ipc::{
    BackendState, BackendStatus, DeviceStatus, FanModeView, NextStartupProfile, PolicyCaps,
    StartupProfileStatus,
};
use std::fmt::Display;

fn opt<T: Display>(v: Option<T>) -> String {
    v.map_or_else(|| "n/a".into(), |v| v.to_string())
}

/// What the service did with its startup profile at this start.
pub fn startup_profile_line(s: &StartupProfileStatus) -> String {
    let what = match s {
        StartupProfileStatus::None => "none".to_string(),
        StartupProfileStatus::Pending { name } => format!("{name}, waiting for a GPU"),
        StartupProfileStatus::Applied { name, all_applied: true } => format!("{name}, applied"),
        StartupProfileStatus::Applied { name, all_applied: false } => {
            format!("{name}, applied IN PART: not every item took (the service log has each)")
        }
        StartupProfileStatus::Skipped { name, reason, .. } => format!("{name}, SKIPPED: {reason}"),
        StartupProfileStatus::Rejected { reason, .. } => format!("REJECTED: {reason}"),
    };
    format!("startup profile: {what}")
}

/// What the installed service applies at its next start, when that changed since this start: a
/// startup profile set or cleared while it runs (#106).
pub fn next_startup_profile_line(
    this: &StartupProfileStatus,
    next: Option<&NextStartupProfile>,
) -> Option<String> {
    let what = match next.filter(|n| n.changed_since(this))? {
        NextStartupProfile::None => "none (cleared since this start)".to_string(),
        NextStartupProfile::Set { name } => format!("{name} (set since this start)"),
        NextStartupProfile::Rejected { reason, .. } => format!("REJECTED: {reason}"),
    };
    Some(format!("at the next start: {what}"))
}

pub fn policy_summary(policy: &sol_ipc::StatusPolicy) -> String {
    use sol_ipc::{PolicyOrigin, UnverifiedRule};
    let p = &policy.write_policy;
    let origin = match p.origin {
        PolicyOrigin::Defaults => "defaults",
        PolicyOrigin::Installed => "installed",
        PolicyOrigin::Console => "console",
        PolicyOrigin::Rejected => "rejected",
    };
    let overrides = if p.overrides.is_empty() { "none" } else { "allow_unverified" };
    let rule = match p.unverified {
        UnverifiedRule::RequiresOptIn => "requires opt-in",
        UnverifiedRule::AllowedByDefault => "allowed by default",
        UnverifiedRule::Blocked => "blocked",
    };
    let mut summary = format!("write policy: {origin}, overrides: {overrides}, unverified: {rule}\n");
    if let Some(caps) = policy.policy_caps {
        summary += &policy_caps_line(&caps);
    } else if let Some(r) = &p.rejection {
        summary += &format!(
            "policy caps: unavailable\nTuning blocked because {}. \
            Use `sol reset` or `sol fan auto` for recovery. Ask an administrator to correct \
            the service config and reinstall with `sol-service install --config <file>`.",
            r.reason
        );
    }
    summary
}

/// The policy caps in force, each or "uncapped", or "none" when nothing is capped.
pub fn policy_caps_line(c: &PolicyCaps) -> String {
    if *c == PolicyCaps::default() {
        return "policy caps: none".into();
    }
    fn cap<T>(v: Option<T>, show: impl Fn(T) -> String) -> String {
        v.map_or_else(|| "uncapped".into(), show)
    }
    let offset = |m| format!("±{m} MHz");
    format!(
        "policy caps: power {}, core offset {}, memory offset {}",
        cap(c.max_power_percent, |p| format!("{p}%")),
        cap(c.max_core_offset_mhz, offset),
        cap(c.max_memory_offset_mhz, offset),
    )
}

/// What the service is waiting for, or why it has no GPU. `None` when there is nothing to say.
pub fn backends_line(backends: &[BackendStatus], no_devices: bool) -> Option<String> {
    let waiting: Vec<_> = backends.iter().filter(|b| b.status == BackendState::NotReady).collect();
    if !waiting.is_empty() && no_devices {
        let what: Vec<_> = waiting.iter().map(|b| format!("{} ({})", b.backend, b.detail)).collect();
        return Some(format!("waiting for the GPU driver: {}", what.join(", ")));
    }
    if no_devices {
        let what: Vec<_> =
            backends.iter().map(|b| format!("{} {}: {}", b.backend, b.status, b.detail)).collect();
        return Some(format!("no controllable GPU found. {}", what.join("; ")));
    }
    None
}

pub fn telemetry_line(name: &str, t: &Telemetry) -> String {
    let fans = if t.fans.is_empty() {
        "fans n/a".to_string()
    } else {
        let f = &t.fans[0];
        format!("fans {} {}", opt(f.duty), opt(f.rpm))
    };
    let limiters = if t.limiters.is_empty() {
        "-".to_string()
    } else {
        t.limiters.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")
    };
    format!(
        "{name} | {} | core {} mem {} | {} / {} | gpu {} | {fans} | limit: {limiters}",
        opt(t.gpu_temp),
        opt(t.core_clock),
        opt(t.memory_clock),
        opt(t.power_draw),
        opt(t.power_limit),
        opt(t.gpu_utilization),
    )
}

pub fn device_block(info: &DeviceInfo, caps: Option<&Capabilities>) -> String {
    let mut s = format!(
        "{}  [{}]\n  vendor {}  arch {}  driver {}  vbios {}\n",
        info.name,
        info.id,
        info.vendor,
        opt(info.architecture.as_deref()),
        opt(info.driver_version.as_deref()),
        opt(info.vbios_version.as_deref()),
    );
    if let Some(c) = caps {
        s += &match &c.power_limit {
            Some(p) => format!("  power limit  {}..={} (default {})\n", p.min, p.max, p.default),
            None => "  power limit  not adjustable\n".into(),
        };
        for (label, o) in [("core offset ", &c.core_offset), ("mem offset  ", &c.memory_offset)] {
            s += &match o {
                Some(o) => format!("  {label} {}..={}\n", o.min, o.max),
                None => format!("  {label} not adjustable\n"),
            };
        }
        s += &match &c.fans {
            Some(f) => format!("  fans         {} (duty {}..={})\n", f.count, f.min_duty, f.max_duty),
            None => "  fans         not controllable\n".into(),
        };
        s += &format!("  slowdown {}  shutdown {}\n", opt(c.slowdown_temp), opt(c.shutdown_temp));
    }
    s
}

pub fn status_block(d: &DeviceStatus) -> String {
    let mut s = device_block(&d.info, d.capabilities.as_ref());
    let fan = match &d.fan_mode {
        FanModeView::Firmware => "firmware".to_string(),
        FanModeView::Fixed { duty } => format!("fixed {duty}"),
        FanModeView::Curve { last_duty } => format!("curve (now {})", opt(*last_duty)),
    };
    s += &format!("  profile {}  fan mode {fan}\n", opt(d.active_profile.as_deref()));
    match (&d.telemetry, &d.telemetry_error) {
        (_, Some(e)) => s += &format!("  telemetry error: {e}\n"),
        (Some(t), None) => s += &format!("  {}\n", telemetry_line("now", t)),
        (None, None) => s += "  no telemetry yet\n",
    }
    for n in &d.notices {
        s += &format!("  ! {n}\n");
    }
    s
}

pub fn report(r: &ApplyReport) -> String {
    let mut s = format!("{} <- {}\n", r.device, r.profile);
    for item in &r.items {
        let line = match &item.outcome {
            Outcome::Applied => format!("  ok          {}", item.item),
            Outcome::NotEnforced { expected, actual } => {
                format!(
                    "  NOT ENFORCED {}: driver accepted it but reads back {actual} (wanted {expected})",
                    item.item
                )
            }
            Outcome::Rejected { reason } => format!("  rejected    {}: {reason}", item.item),
            Outcome::Blocked { reason, .. } => format!("  blocked     {}: {reason}", item.item),
            Outcome::Failed { error } => format!("  FAILED      {}: {error}", item.item),
        };
        s += &line;
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use sol_ipc::{RejectCause, SkipCause};

    #[test]
    fn the_startup_profile_line_says_what_happened_to_it() {
        for (state, line) in [
            (StartupProfileStatus::None, "startup profile: none"),
            (StartupProfileStatus::Pending { name: "oc".into() }, "startup profile: oc, waiting for a GPU"),
            (
                StartupProfileStatus::Applied { name: "oc".into(), all_applied: true },
                "startup profile: oc, applied",
            ),
            (
                StartupProfileStatus::Applied { name: "oc".into(), all_applied: false },
                "startup profile: oc, applied IN PART: not every item took (the service log has each)",
            ),
            (
                StartupProfileStatus::Skipped {
                    name: "oc".into(),
                    cause: SkipCause::CrashGuard,
                    reason: "crash guard tripped".into(),
                },
                "startup profile: oc, SKIPPED: crash guard tripped",
            ),
            (
                StartupProfileStatus::Rejected {
                    cause: RejectCause::Unreadable,
                    reason: "can't read it".into(),
                },
                "startup profile: REJECTED: can't read it",
            ),
        ] {
            assert_eq!(startup_profile_line(&state), line);
        }
    }

    #[test]
    fn the_next_start_line_shows_only_a_change_since_this_start() {
        let none = StartupProfileStatus::None;
        let applied = StartupProfileStatus::Applied { name: "every".into(), all_applied: true };
        let set = NextStartupProfile::Set { name: "every".into() };
        let rejected = NextStartupProfile::Rejected {
            cause: RejectCause::Untrusted,
            reason: "Users can write it".into(),
        };
        for (this, next, line) in [
            (&none, Some(&set), Some("at the next start: every (set since this start)")),
            (
                &applied,
                Some(&NextStartupProfile::None),
                Some("at the next start: none (cleared since this start)"),
            ),
            (&none, Some(&rejected), Some("at the next start: REJECTED: Users can write it")),
            (&applied, Some(&set), None),
            (&none, Some(&NextStartupProfile::None), None),
            (&none, None, None),
        ] {
            assert_eq!(next_startup_profile_line(this, next).as_deref(), line, "{this:?} then {next:?}");
        }
    }

    #[test]
    fn the_policy_caps_line_shows_each_cap_or_that_there_are_none() {
        assert_eq!(policy_caps_line(&PolicyCaps::default()), "policy caps: none");
        let caps = PolicyCaps {
            max_power_percent: Some(95.0),
            max_core_offset_mhz: None,
            max_memory_offset_mhz: Some(400),
        };
        assert_eq!(
            policy_caps_line(&caps),
            "policy caps: power 95%, core offset uncapped, memory offset ±400 MHz"
        );
        // Any one cap alone is still shown: none of them is the one "none" depends on.
        let none = PolicyCaps::default();
        for (one_cap, line) in [
            (
                PolicyCaps { max_power_percent: Some(90.0), ..none },
                "policy caps: power 90%, core offset uncapped, memory offset uncapped",
            ),
            (
                PolicyCaps { max_core_offset_mhz: Some(100), ..none },
                "policy caps: power uncapped, core offset ±100 MHz, memory offset uncapped",
            ),
            (
                PolicyCaps { max_memory_offset_mhz: Some(400), ..none },
                "policy caps: power uncapped, core offset uncapped, memory offset ±400 MHz",
            ),
        ] {
            assert_eq!(policy_caps_line(&one_cap), line);
        }
    }
}
