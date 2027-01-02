//! App rules (#19, ADR 0007): the user's own pairings of an application with the profile to apply
//! while it runs, kept in `app-rules.toml` beside the profile folder, and what the GUI shows about
//! them. The switching itself is in [`crate::core`]: it sends the same requests a click would.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The rules file's schema. A file with another one is refused, never guessed at.
pub const RULES_SCHEMA: u32 = 1;
/// The rules file's name, beside the profile folder.
pub const RULES_FILE: &str = "app-rules.toml";

/// Everything in `app-rules.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppRules {
    pub schema: u32,
    /// *Automatic switching*: on unless the user turned it off.
    #[serde(default = "on")]
    pub switching: bool,
    #[serde(default, rename = "rule", skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<AppRule>,
}

fn on() -> bool {
    true
}

/// One app rule: an executable's file name and the name of the profile it applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppRule {
    pub app: String,
    pub profile: String,
}

impl Default for AppRules {
    fn default() -> Self {
        AppRules { schema: RULES_SCHEMA, switching: true, rules: Vec::new() }
    }
}

impl AppRules {
    /// Read the rules strictly: unknown keys, another schema, a path for an application, an empty
    /// name or two rules for one executable are all refused.
    pub fn parse(text: &str) -> Result<Self, String> {
        let rules: AppRules = toml::from_str(text).map_err(|e| e.to_string())?;
        rules.validate()?;
        Ok(rules)
    }

    pub fn to_toml(&self) -> Result<String, String> {
        self.validate()?;
        toml::to_string(self).map_err(|e| e.to_string())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema != RULES_SCHEMA {
            return Err(format!("it has schema {}, and this GUI reads schema {RULES_SCHEMA}", self.schema));
        }
        for (i, r) in self.rules.iter().enumerate() {
            app_name(&r.app)?;
            if r.profile.trim().is_empty() {
                return Err(format!("the rule for {} names no profile", r.app));
            }
            if self.rules[..i].iter().any(|o| same_app(&o.app, &r.app)) {
                return Err(format!("{} has more than one rule: an application gets one profile", r.app));
            }
        }
        Ok(())
    }

    /// The rule for the executable `exe`, ignoring case.
    pub fn rule_for(&self, exe: &str) -> Option<&AppRule> {
        self.rules.iter().find(|r| same_app(&r.app, exe))
    }
}

/// Whether two executable names are the same application: file names compare ignoring case, as
/// Windows does.
pub(crate) fn same_app(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// `app` as a rule names it: an executable's file name, never a path.
pub(crate) fn app_name(app: &str) -> Result<&str, String> {
    let app = app.trim();
    if app.is_empty() {
        return Err("Name the application's executable, such as game.exe.".into());
    }
    if app.contains(['/', '\\', ':']) {
        return Err(format!(
            "{app} is a path: a rule names only the executable's file name, such as game.exe."
        ));
    }
    Ok(app)
}

/// Where the rules are kept.
#[derive(Debug, Clone)]
pub(crate) struct RulesFile {
    path: PathBuf,
}

impl RulesFile {
    pub fn new(path: PathBuf) -> Self {
        RulesFile { path }
    }

    /// The rules as saved. No file yet means no rules, with switching on.
    pub fn load(&self) -> Result<AppRules, String> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => AppRules::parse(&text).map_err(|e| format!("{RULES_FILE} can't be read: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(AppRules::default()),
            Err(e) => Err(format!("{RULES_FILE} can't be read: {e}")),
        }
    }

    pub fn save(&self, rules: &AppRules) -> Result<(), String> {
        let text = rules.to_toml().map_err(|e| format!("Can't save {RULES_FILE}: {e}"))?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Can't make {}: {e}", dir.display()))?;
        }
        std::fs::write(&self.path, text).map_err(|e| format!("Can't save {RULES_FILE}: {e}"))
    }
}

/// The Profiles tab's *App rules* section.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppsView {
    /// *Automatic switching*.
    pub switching: bool,
    pub rules: Vec<AppRuleView>,
    /// Why the rules can't be read, when they can't: switching stays off, and nothing is saved
    /// over the file until it is fixed.
    pub problem: Option<String>,
    /// What switching is doing now, as the status line and the tray tooltip say it.
    pub line: Option<String>,
}

/// Before anything is read: no rules, switching on, as with no file.
impl Default for AppsView {
    fn default() -> Self {
        AppsView { switching: true, rules: Vec::new(), problem: None, line: None }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppRuleView {
    pub app: String,
    pub profile: String,
    /// No profile of that name is in the profile folder, so the rule can't switch.
    pub missing: bool,
    /// The rule's application holds the current switch.
    pub active: bool,
}

/// What was in effect, before the first switch, on the GPUs the switch reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Before {
    /// No profile: the GPUs were at stock, or set by something that isn't a profile.
    Stock,
    Profile(String),
    /// The GPUs had different profiles, so there is no one profile to go back to.
    Mixed,
}

impl Before {
    /// From the profile the service reported as active on each GPU the switch reaches.
    pub fn of(active: &[Option<String>]) -> Before {
        match active.split_first() {
            None => Before::Stock,
            Some((first, rest)) if rest.iter().all(|a| a == first) => {
                first.clone().map_or(Before::Stock, Before::Profile)
            }
            Some(_) => Before::Mixed,
        }
    }

    fn label(&self) -> &str {
        match self {
            Before::Stock => "stock",
            Before::Profile(name) => name,
            Before::Mixed => "mixed profiles",
        }
    }
}

/// The switch in effect: an application's profile, applied by the GUI.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Switch {
    /// The application as its rule names it.
    pub app: String,
    /// The profile's name, as the service reports it active.
    pub profile: String,
    pub before: Before,
    /// The GPUs the apply reached.
    pub devices: Vec<sol_core::device::DeviceId>,
    /// Some of it was refused, by a policy cap or an unverified driver.
    pub partial: bool,
}

fn still_active(
    ids: &[sol_core::device::DeviceId],
    profile: &str,
    devices: &[sol_ipc::DeviceStatus],
) -> bool {
    ids.iter()
        .all(|id| devices.iter().any(|d| d.info.id == *id && d.active_profile.as_deref() == Some(profile)))
}

impl Switch {
    pub fn still_active(&self, devices: &[sol_ipc::DeviceStatus]) -> bool {
        still_active(&self.devices, &self.profile, devices)
    }

    fn line(&self) -> String {
        let partly = if self.partial { " (partly applied)" } else { "" };
        format!("{} → {}: {}{partly}", self.before.label(), self.app, self.profile)
    }
}

/// Evidence for detecting a manual change after a pause. There is no restoration
/// here, even if the same application is still running.
#[derive(Debug)]
struct Observation {
    rule: AppRule,
    devices: Vec<sol_core::device::DeviceId>,
    connection: u64,
}

/// What switching remembers between checks.
#[derive(Debug, Default)]
pub(crate) struct Switcher {
    /// The matched applications running, by their rule's name in lower case, oldest launch first.
    running: Vec<String>,
    /// Applications present when a write lost its reply. A reconnect, unlike a
    /// fresh launch, cannot authorize another attempt.
    uncertain: Vec<String>,
    observed: Option<Observation>,
    pub switch: Option<Switch>,
    /// A change by hand ended the last switch: nothing switches again until another matched
    /// application starts, every one of them has exited, or the GUI reconnects.
    quiet: bool,
    /// The connection the change by hand was seen on. Across a new one, the GUI checks from
    /// scratch: a change seen across a reconnect never counts as one by hand.
    quiet_on: u64,
    /// Quitting switched back: nothing switches again before the GUI exits.
    pub ended: bool,
    /// Why switching isn't happening now: worked out again at every check.
    pub paused: Option<String>,
    /// The last thing worth telling about a switch that isn't in effect any more.
    pub message: Option<String>,
}

impl Switcher {
    /// Note which applications with rules run now, in the order they were first seen.
    pub fn observe(&mut self, rules: &AppRules, exes: &[String]) {
        self.uncertain.retain(|app| exes.iter().any(|exe| same_app(app, exe)));
        let mut now: Vec<String> = Vec::new();
        for exe in exes {
            if let Some(r) = rules.rule_for(exe) {
                let key = r.app.to_lowercase();
                if !now.contains(&key) {
                    now.push(key);
                }
            }
        }
        self.running.retain(|a| now.contains(a));
        let mut launched = false;
        for a in now {
            if !self.running.contains(&a) {
                self.running.push(a);
                launched = true;
            }
        }
        if launched || self.running.is_empty() {
            self.quiet = false;
        }
        if !rules.switching || self.observed.as_ref().is_some_and(|o| self.wanted(rules) != Some(&o.rule)) {
            self.observed = None;
        }
    }

    pub fn interrupt(&mut self, connection: u64) {
        if let Some(s) = self.switch.take() {
            self.observed = Some(Observation {
                rule: AppRule { app: s.app, profile: s.profile },
                devices: s.devices,
                connection,
            });
        }
    }

    /// Only the interrupted launch can already be satisfied. A new launch
    /// uses the saved file even if a startup profile has the same name.
    pub fn reconciled(&mut self, connection: u64, devices: &[sol_ipc::DeviceStatus]) -> bool {
        let Some(o) = &mut self.observed else { return false };
        if still_active(&o.devices, &o.rule.profile, devices) {
            o.connection = connection;
            return true;
        }
        let manual = o.connection == connection;
        self.observed = None;
        if manual {
            self.step_aside("the profile was changed by hand", connection);
        }
        manual
    }

    pub fn lost_reply(&mut self) {
        self.observed = None;
        self.switch = None;
        if !self.running.is_empty() {
            self.uncertain.clone_from(&self.running);
        }
    }

    /// A new connection: a change by hand seen on an earlier one no longer stands.
    pub fn connected(&mut self, connection: u64) {
        if self.quiet_on != connection {
            self.quiet = false;
        }
    }

    /// The rule that should hold the switch now: the most recent launch's, unless a change by
    /// hand is standing.
    pub fn wanted<'r>(&self, rules: &'r AppRules) -> Option<&'r AppRule> {
        if self.quiet || !self.uncertain.is_empty() {
            return None;
        }
        self.running.iter().rev().find_map(|a| rules.rule_for(a))
    }

    /// A change by hand ends the switch, and the application's exit then changes nothing.
    pub fn step_aside(&mut self, how: &str, connection: u64) {
        // A paused switch has already discarded its restoration. A manual reset
        // during the pause still takes precedence over the running application.
        let app = self.switch.take().map(|s| s.app).or_else(|| self.running.last().cloned());
        if let Some(app) = app {
            self.quiet = true;
            self.quiet_on = connection;
            self.message =
                Some(format!("Automatic switching stepped aside: {how}, so it stays when {app} exits."));
        }
    }

    /// What the status line and the tray tooltip say about switching. A message beside a switch
    /// is newer than it (a rule that couldn't take over), so it comes first.
    pub fn line(&self) -> Option<String> {
        if let Some(p) = &self.paused {
            return Some(p.clone());
        }
        if !self.uncertain.is_empty() {
            return Some("Automatic switching is paused because the write outcome is unknown. Close the matched applications before switching again.".into());
        }
        match (&self.message, &self.switch) {
            (Some(m), Some(s)) => Some(format!("{m} (still in effect: {})", s.line())),
            (None, Some(s)) => Some(s.line()),
            (m, None) => m.clone(),
        }
    }

    pub fn holds(&self, app: &str) -> bool {
        self.switch.as_ref().is_some_and(|s| same_app(&s.app, app))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const TWO_RULES: &str = r#"schema = 1
switching = false

[[rule]]
app = "Cyberpunk2077.exe"
profile = "gaming"

[[rule]]
app = "bench.exe"
profile = "quiet"
"#;

    #[test]
    fn rules_read_with_their_switching_setting_and_match_an_executable_ignoring_case() {
        let rules = AppRules::parse(TWO_RULES).unwrap();
        assert!(!rules.switching);
        assert_eq!(rules.rule_for("CYBERPUNK2077.EXE").unwrap().profile, "gaming");
        assert_eq!(rules.rule_for("bench.exe").unwrap().profile, "quiet");
        assert_eq!(rules.rule_for("notepad.exe"), None);
    }

    #[test]
    fn switching_is_on_and_there_are_no_rules_unless_the_file_says_otherwise() {
        let rules = AppRules::parse("schema = 1\n").unwrap();
        assert!(rules.switching);
        assert!(rules.rules.is_empty());
    }

    #[test]
    fn an_unknown_key_another_schema_a_path_or_a_missing_profile_is_refused() {
        for (text, says) in [
            ("schema = 1\nswitchng = true\n", "unknown field"),
            ("schema = 2\n", "schema 2"),
            ("schema = 1\n[[rule]]\napp = 'C:\\Games\\game.exe'\nprofile = 'gaming'\n", "is a path"),
            ("schema = 1\n[[rule]]\napp = 'game.exe'\nprofile = ' '\n", "names no profile"),
            ("schema = 1\n[[rule]]\napp = 'game.exe'\nprofile = 'gaming'\ncolour = 'red'\n", "unknown field"),
        ] {
            let why = AppRules::parse(text).unwrap_err();
            assert!(why.contains(says), "{text:?}: {why}");
        }
    }

    #[test]
    fn an_application_gets_one_rule_whatever_the_case_of_its_name() {
        let text = "schema = 1\n[[rule]]\napp = 'Game.exe'\nprofile = 'a'\n[[rule]]\napp = 'GAME.EXE'\nprofile = 'b'\n";
        assert!(AppRules::parse(text).unwrap_err().contains("more than one rule"));
        let mut rules = AppRules::parse("schema = 1\n[[rule]]\napp = 'Game.exe'\nprofile = 'a'\n").unwrap();
        rules.rules.push(AppRule { app: "game.EXE".into(), profile: "b".into() });
        assert!(rules.to_toml().unwrap_err().contains("more than one rule"));
    }

    #[test]
    fn saved_rules_read_back_the_same_and_no_file_means_none_with_switching_on() {
        let dir = tempfile::tempdir().unwrap();
        let file = RulesFile::new(dir.path().join("nested").join(RULES_FILE));
        assert_eq!(file.load().unwrap(), AppRules::default());
        let rules = AppRules::parse(TWO_RULES).unwrap();
        file.save(&rules).unwrap();
        assert_eq!(file.load().unwrap(), rules);
    }

    #[test]
    fn a_file_that_doesnt_parse_is_named_with_the_reason() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(RULES_FILE);
        std::fs::write(&path, "schema = 1\n[[rule]\n").unwrap();
        let why = RulesFile::new(path).load().unwrap_err();
        assert!(why.starts_with("app-rules.toml can't be read: "), "{why}");
    }
}
