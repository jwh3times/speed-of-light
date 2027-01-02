//! Shared human-readable status lines for the CLI and Dashboard.
use crate::{PolicyCaps, PolicyOrigin, StatusPolicy, UnverifiedRule};

impl StatusPolicy {
    /// The effective policy and caps. Clients supply their own recovery instructions.
    pub fn summary(&self) -> String {
        let p = &self.write_policy;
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
        if let Some(caps) = self.policy_caps {
            summary += &policy_caps_line(&caps);
        } else {
            summary += "policy caps: unavailable";
        }
        summary
    }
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
