use serde::{Deserialize, Serialize};
use sol_core::crashguard::Sentinel;
use sol_core::device::{Capabilities, DeviceId, DeviceInfo, Telemetry};
use sol_core::profile::{FanSetting, Profile};
use sol_core::tuner::{ApplyReport, SafetyPolicy};
use sol_core::units::Percent;

/// 2: `status` carries `backends`, so a client can tell "waiting for the driver" from "no GPU".
/// 3: `status` carries `startup_profile` and `policy_caps`, so a client never reads the
/// service's files to learn either.
/// 4: a `blocked` item carries a `cause` (`unverified` or `broken`), so a client can offer its
/// opt-in for the one and never for the other without reading the reason's words.
/// 5: `status` carries `next_startup_profile`, so a startup profile set or cleared while the
/// service runs shows before its next start (#106).
/// 6: status carries write_policy. Rejection makes the entire policy_caps object null.
pub const PROTOCOL_VERSION: u32 = 6;

/// What the service did with its startup profile at this start. On the wire it is an object
/// tagged by `state`, e.g. `{"state":"applied","name":"quiet","all_applied":true}`. It says
/// what happened when the service started, and stays so until the next start: clearing the
/// crash guard doesn't apply a skipped profile again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum StartupProfileStatus {
    /// No startup profile is set.
    None,
    /// Set, but no GPU has been found to apply it to yet.
    Pending { name: String },
    /// Applied to the GPUs it targets. `all_applied` is false when it reached no GPU, or when
    /// any item was refused (a policy cap, a driver not in the compatibility matrix) or failed;
    /// the service log has every item's outcome.
    Applied { name: String, all_applied: bool },
    /// Read and trusted, but not applied at this start, for `cause`; `reason` says it in words.
    Skipped { name: String, cause: SkipCause, reason: String },
    /// Not used, for `cause`. It may never have been parsed, so it has no name; `reason` names
    /// the file and the problem.
    Rejected { cause: RejectCause, reason: String },
}

/// What the installed service will apply at its next start: its stored copy of the startup
/// profile, as it reads now. It differs from [`StartupProfileStatus`] once an administrator
/// sets or clears the startup profile while the service runs. On the wire it is an object tagged
/// by `state`, e.g. `{"state":"set","name":"quiet"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum NextStartupProfile {
    /// None is stored: the GPUs start at stock.
    None,
    /// Stored and trusted: the service applies it, unless the crash guard or a rejected service
    /// config stops it then.
    Set { name: String },
    /// Stored, but it won't be used, for `cause`; `reason` names the file and the problem.
    Rejected { cause: RejectCause, reason: String },
}

impl NextStartupProfile {
    /// Whether the next start differs from what this start loaded: a startup profile set, changed
    /// or cleared since. A copy of the same name stored again doesn't count, nor a file rejected
    /// then and now.
    pub fn changed_since(&self, this_start: &StartupProfileStatus) -> bool {
        use StartupProfileStatus as This;
        match (self, this_start) {
            (NextStartupProfile::None, This::None)
            | (NextStartupProfile::Rejected { .. }, This::Rejected { .. }) => false,
            (
                NextStartupProfile::Set { name },
                This::Pending { name: then }
                | This::Applied { name: then, .. }
                | This::Skipped { name: then, .. },
            ) => name != then,
            _ => true,
        }
    }
}

/// Why a trusted startup profile was not applied at this start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipCause {
    /// The crash guard tripped: a profile didn't survive its stability window last time.
    /// `status`'s `guard` names it.
    CrashGuard,
    /// The service config was rejected, so every write but a return to stock is blocked
    /// (ADR 0003).
    WritesBlocked,
    /// The service found no controllable GPU and stopped looking.
    NoGpu,
}

/// Why the startup profile or service config was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectCause {
    /// A non-administrator could change it, or who can change it couldn't be checked.
    Untrusted,
    /// The file couldn't be read.
    Unreadable,
    /// Not a valid profile or config.
    Invalid,
}

impl RejectCause {
    /// Safe text shared by status, skipped startup profiles and tuning refusals.
    pub fn config_reason(self) -> &'static str {
        match self {
            Self::Untrusted => "the file could not be trusted",
            Self::Unreadable => "the file could not be read",
            Self::Invalid => "the settings are invalid",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyOrigin {
    Defaults,
    Installed,
    Console,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyOverride {
    AllowUnverified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnverifiedRule {
    AllowedByDefault,
    RequiresOptIn,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigRejection {
    #[serde(deserialize_with = "wire_name")]
    pub cause: RejectCause,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WritePolicy {
    #[serde(deserialize_with = "wire_name")]
    pub origin: PolicyOrigin,
    #[serde(deserialize_with = "override_names")]
    pub overrides: Vec<PolicyOverride>,
    #[serde(deserialize_with = "wire_name")]
    pub unverified: UnverifiedRule,
    #[serde(default, deserialize_with = "present_rejection", skip_serializing_if = "Option::is_none")]
    pub rejection: Option<ConfigRejection>,
}

// Accept only JSON strings for these names. Serde enums also accept tagged objects.
fn wire_name<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    T::deserialize(serde::de::value::StringDeserializer::new(String::deserialize(d)?))
}

fn override_names<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<PolicyOverride>, D::Error> {
    #[derive(Deserialize)]
    struct Name(#[serde(deserialize_with = "wire_name")] PolicyOverride);
    Ok(Vec::<Name>::deserialize(d)?.into_iter().map(|n| n.0).collect())
}

fn present_rejection<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<ConfigRejection>, D::Error> {
    named_fields(d).map(Some)
}

// Serde also accepts a struct as a positional array. Policy requires named fields,
// including nullable limits. Forward null only to types that accept it.
fn named_fields<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    nullable_object(d)?.ok_or_else(|| serde::de::Error::custom("expected a policy object"))
}

fn nullable_object<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    use serde::de::{self, value};
    struct Object<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> de::Visitor<'de> for Object<T> {
        type Value = Option<T>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("named policy fields")
        }
        fn visit_map<M: de::MapAccess<'de>>(self, map: M) -> Result<Option<T>, M::Error> {
            T::deserialize(value::MapAccessDeserializer::new(map)).map(Some)
        }
        fn visit_unit<E: de::Error>(self) -> Result<Option<T>, E> {
            Ok(None)
        }
    }
    d.deserialize_any(Object(std::marker::PhantomData))
}

/// Both sibling fields travel together, independently of device discovery.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusPolicy {
    #[serde(deserialize_with = "nullable_object")]
    pub policy_caps: Option<PolicyCaps>,
    #[serde(deserialize_with = "named_fields")]
    pub write_policy: Box<WritePolicy>,
}

impl StatusPolicy {
    pub const INVALID: &'static str = "invalid write policy in service status";

    pub fn tuning_caps(policy: Option<&Self>) -> Result<PolicyCaps, &'static str> {
        let p = policy.ok_or(Self::INVALID)?;
        match &p.write_policy.rejection {
            Some(r) => Err(r.cause.config_reason()),
            None => p.policy_caps.ok_or(Self::INVALID),
        }
    }

    fn consistent(&self) -> bool {
        use PolicyOrigin::*;
        use UnverifiedRule::*;
        let p = &self.write_policy;
        match (p.origin, self.policy_caps, p.rejection.as_ref()) {
            (Rejected, None, Some(r)) => {
                p.unverified == Blocked && p.overrides.is_empty() && r.reason == r.cause.config_reason()
            }
            (Defaults | Installed | Console, Some(caps), None) => {
                let flags_ok = matches!(
                    (p.origin, p.overrides.as_slice(), p.unverified),
                    (Defaults | Console, [PolicyOverride::AllowUnverified], AllowedByDefault)
                        | (Installed | Console, [], AllowedByDefault)
                        | (_, [], RequiresOptIn)
                );
                flags_ok
                    && (p.origin != Defaults || caps == PolicyCaps::default())
                    && caps.max_power_percent.is_none_or(SafetyPolicy::valid_power_cap)
                    && caps.max_core_offset_mhz.is_none_or(SafetyPolicy::valid_offset_cap)
                    && caps.max_memory_offset_mhz.is_none_or(SafetyPolicy::valid_offset_cap)
            }
            _ => false,
        }
    }
}

// Deserialize only the flattened policy fields here. A bad policy cannot erase
// usable telemetry or turn a missing field into permission to tune.
fn decode_policy<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<StatusPolicy>, D::Error> {
    Ok(StatusPolicy::deserialize(d).ok().filter(StatusPolicy::consistent))
}

/// The policy caps in force: the service config's limits on every write, whoever asks. Each is
/// `null` when uncapped (the driver's own range applies).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyCaps {
    /// The highest power limit, as a percentage of the card's default.
    #[serde(deserialize_with = "Option::deserialize")]
    pub max_power_percent: Option<f32>,
    /// The largest core clock offset either way, in MHz.
    #[serde(deserialize_with = "Option::deserialize")]
    pub max_core_offset_mhz: Option<i32>,
    /// The largest memory clock offset either way, in MHz.
    #[serde(deserialize_with = "Option::deserialize")]
    pub max_memory_offset_mhz: Option<i32>,
}

impl From<&SafetyPolicy> for PolicyCaps {
    fn from(p: &SafetyPolicy) -> Self {
        PolicyCaps {
            max_power_percent: p.max_power_percent,
            max_core_offset_mhz: p.max_core_offset_mhz,
            max_memory_offset_mhz: p.max_memory_offset_mhz,
        }
    }
}

/// What opening one vendor backend found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendState {
    Ok,
    /// The vendor's runtime isn't installed.
    NotPresent,
    /// The runtime is installed but not usable yet (the driver is still loading). Retried.
    NotReady,
    /// The runtime is installed but this backend can't use it (not implemented).
    Unavailable,
    Error,
}

impl std::fmt::Display for BackendState {
    /// The wire name, e.g. `not_ready`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            BackendState::Ok => "ok",
            BackendState::NotPresent => "not_present",
            BackendState::NotReady => "not_ready",
            BackendState::Unavailable => "unavailable",
            BackendState::Error => "error",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendStatus {
    pub backend: String,
    pub status: BackendState,
    pub detail: String,
    pub devices: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Hello {
        protocol: u32,
    },
    Status,
    ApplyProfile {
        profile: Profile,
        #[serde(default)]
        allow_unverified: bool,
    },
    /// Return devices to stock: default power limit, zero offsets, firmware fans.
    Reset {
        device: Option<DeviceId>,
    },
    SetFan {
        device: Option<DeviceId>,
        setting: FanSetting,
        #[serde(default)]
        allow_unverified: bool,
    },
    GuardStatus,
    GuardClear,
}

impl Request {
    /// Reset and handing fans to firmware are recovery operations.
    pub fn tunes(&self) -> bool {
        match self {
            Self::ApplyProfile { .. } => true,
            Self::SetFan { setting, .. } => *setting != FanSetting::Auto,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Hello {
        protocol: u32,
        service_version: String,
    },
    Status {
        devices: Vec<DeviceStatus>,
        /// The crash guard, when it tripped: the profile that didn't survive its stability window.
        guard: Option<Sentinel>,
        /// What opening each vendor backend found.
        backends: Vec<BackendStatus>,
        /// What the service did with its startup profile at this start.
        startup_profile: StartupProfileStatus,
        /// What the installed service will apply at its next start. `null` in a console session,
        /// whose next start uses whatever file its command line names.
        next_startup_profile: Option<NextStartupProfile>,
        /// None marks an invalid policy. Monitoring data can still be used.
        #[serde(flatten, deserialize_with = "decode_policy")]
        policy: Option<StatusPolicy>,
    },
    Applied {
        reports: Vec<ApplyReport>,
    },
    Guard {
        tripped: Option<Sentinel>,
    },
    Ok {
        message: String,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum FanModeView {
    Firmware,
    Fixed { duty: Percent },
    Curve { last_duty: Option<Percent> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceStatus {
    pub info: DeviceInfo,
    pub capabilities: Option<Capabilities>,
    pub telemetry: Option<Telemetry>,
    pub telemetry_error: Option<String>,
    pub fan_mode: FanModeView,
    pub active_profile: Option<String>,
    /// Things the service did on its own, newest last (e.g. "fans returned to firmware").
    pub notices: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use sol_core::compat::Feature;
    use sol_core::tuner::{BlockCause, ItemReport, Outcome};

    #[test]
    fn requests_round_trip_as_tagged_json() {
        let profile = Profile::from_toml(
            "schema = 1\nname = \"p\"\n[fan]\nmode = \"curve\"\npoints = [[40, 30], [80, 100]]\n",
        )
        .unwrap();
        let reqs = vec![
            Request::Hello { protocol: PROTOCOL_VERSION },
            Request::Status,
            Request::ApplyProfile { profile, allow_unverified: true },
            Request::Reset { device: Some(DeviceId("sim:0".into())) },
            Request::SetFan {
                device: None,
                setting: FanSetting::Fixed { duty: Percent::new(40.0).unwrap() },
                allow_unverified: false,
            },
            Request::GuardClear,
        ];
        for r in reqs {
            let json = serde_json::to_string(&r).unwrap();
            assert!(!json.contains('\n'));
            assert_eq!(serde_json::from_str::<Request>(&json).unwrap(), r, "{json}");
        }
    }

    #[test]
    fn backend_states_print_as_their_wire_names() {
        for state in [
            BackendState::Ok,
            BackendState::NotPresent,
            BackendState::NotReady,
            BackendState::Unavailable,
            BackendState::Error,
        ] {
            let wire = serde_json::to_string(&state).unwrap();
            assert_eq!(format!("\"{state}\""), wire);
        }
        assert_eq!(BackendState::NotReady.to_string(), "not_ready");
    }

    #[test]
    fn wire_format_is_stable() {
        let json = serde_json::to_string(&Request::Reset { device: None }).unwrap();
        assert_eq!(json, r#"{"type":"reset","device":null}"#);
        let r: Request =
            serde_json::from_str(r#"{"type":"apply_profile","profile":{"schema":1,"name":"x"}}"#).unwrap();
        assert!(matches!(r, Request::ApplyProfile { allow_unverified: false, .. }));

        assert_eq!(PROTOCOL_VERSION, 6, "protocol 6 requires the effective write policy");
        let applied = Response::Applied {
            reports: vec![ApplyReport {
                device: DeviceId("sim:0".into()),
                profile: "oc".into(),
                items: vec![ItemReport {
                    item: "core offset +100 MHz".into(),
                    feature: Feature::ClockOffset,
                    outcome: Outcome::Blocked {
                        cause: BlockCause::Unverified,
                        reason: "not verified".into(),
                    },
                }],
            }],
        };
        assert_eq!(
            serde_json::to_string(&applied).unwrap(),
            r#"{"type":"applied","reports":[{"device":"sim:0","profile":"oc","items":[{"item":"core offset +100 MHz","feature":"clock_offset","outcome":{"outcome":"blocked","cause":"unverified","reason":"not verified"}}]}]}"#
        );
        for (cause, wire) in [(BlockCause::Unverified, "unverified"), (BlockCause::Broken, "broken")] {
            assert_eq!(serde_json::to_string(&cause).unwrap(), format!("\"{wire}\""));
        }
        let status = Response::Status {
            devices: Vec::new(),
            guard: None,
            backends: vec![BackendStatus {
                backend: "nvidia-nvml".into(),
                status: BackendState::NotReady,
                detail: "NVIDIA driver is not loaded".into(),
                devices: 0,
            }],
            startup_profile: StartupProfileStatus::Pending { name: "quiet".into() },
            next_startup_profile: Some(NextStartupProfile::None),
            policy: Some(StatusPolicy {
                policy_caps: Some(PolicyCaps {
                    max_power_percent: Some(90.0),
                    max_core_offset_mhz: None,
                    max_memory_offset_mhz: Some(500),
                }),
                write_policy: Box::new(WritePolicy {
                    origin: PolicyOrigin::Console,
                    overrides: vec![PolicyOverride::AllowUnverified],
                    unverified: UnverifiedRule::AllowedByDefault,
                    rejection: None,
                }),
            }),
        };
        assert_eq!(
            serde_json::to_string(&status).unwrap(),
            r#"{"type":"status","devices":[],"guard":null,"backends":[{"backend":"nvidia-nvml","status":"not_ready","detail":"NVIDIA driver is not loaded","devices":0}],"startup_profile":{"state":"pending","name":"quiet"},"next_startup_profile":{"state":"none"},"policy_caps":{"max_power_percent":90.0,"max_core_offset_mhz":null,"max_memory_offset_mhz":500},"write_policy":{"origin":"console","overrides":["allow_unverified"],"unverified":"allowed_by_default"}}"#
        );
    }

    #[test]
    fn invalid_policy_never_grants_tuning_or_hides_monitoring() {
        use serde_json::json;
        let valid = json!({
            "type":"status","devices":[],"guard":null,
            "backends":[{"backend":"test","status":"ok","detail":"ready","devices":0}],
            "startup_profile":{"state":"none"},"next_startup_profile":null,
            "policy_caps":{"max_power_percent":null,"max_core_offset_mhz":0,"max_memory_offset_mhz":null},
            "write_policy":{"origin":"installed","overrides":[],"unverified":"requires_opt_in"}
        });
        let decode = |value: &serde_json::Value| {
            let Response::Status { policy, backends, .. } = serde_json::from_value(value.clone()).unwrap()
            else {
                panic!()
            };
            assert_eq!(backends[0].detail, "ready");
            policy
        };
        assert_eq!(decode(&valid).unwrap().policy_caps.unwrap().max_core_offset_mhz, Some(0));
        for (parent, fields) in [
            ("", &["policy_caps", "write_policy"][..]),
            ("/policy_caps", &["max_power_percent", "max_core_offset_mhz", "max_memory_offset_mhz"][..]),
            ("/write_policy", &["origin", "overrides", "unverified"][..]),
        ] {
            for field in fields {
                let mut bad = valid.clone();
                bad.pointer_mut(parent).unwrap().as_object_mut().unwrap().remove(*field);
                assert_eq!(decode(&bad), None, "{bad}");
            }
        }
        for (path, value) in [
            ("/policy_caps", json!(null)),
            ("/policy_caps", json!([null, 0, null])),
            ("/write_policy", json!(["installed", [], "requires_opt_in"])),
            ("/policy_caps/max_power_percent", json!(0)),
            ("/policy_caps/max_core_offset_mhz", json!(-1)),
            ("/policy_caps/max_memory_offset_mhz", json!(-2)),
            ("/write_policy", json!("bad")),
            ("/write_policy/origin", json!("unknown")),
            ("/write_policy/origin", json!({"installed":null})),
            ("/write_policy/unverified", json!({"requires_opt_in":null})),
            ("/write_policy/origin", json!("defaults")),
            ("/write_policy/origin", json!("rejected")),
            ("/write_policy/unverified", json!("blocked")),
            ("/write_policy/overrides", json!(["allow_unverified"])),
        ] {
            let mut bad = valid.clone();
            *bad.pointer_mut(path).unwrap() = value;
            assert_eq!(decode(&bad), None, "{bad}");
        }
        let mut allowed = valid.clone();
        allowed["write_policy"]["unverified"] = json!("allowed_by_default");
        assert!(decode(&allowed).is_some());
        allowed["write_policy"]["overrides"] = json!(["allow_unverified"]);
        assert_eq!(decode(&allowed), None);
        allowed["write_policy"]["origin"] = json!("console");
        assert!(decode(&allowed).is_some());
        allowed["write_policy"]["overrides"] = json!([{"allow_unverified":null}]);
        assert_eq!(decode(&allowed), None);
        allowed["write_policy"]["overrides"] = json!(["allow_unverified", "allow_unverified"]);
        assert_eq!(decode(&allowed), None);
        allowed["write_policy"]["origin"] = json!("defaults");
        allowed["policy_caps"]["max_core_offset_mhz"] = json!(null);
        allowed["write_policy"]["overrides"] = json!([]);
        assert_eq!(decode(&allowed), None);
        allowed["write_policy"]["overrides"] = json!(["allow_unverified"]);
        assert!(decode(&allowed).is_some());
        let mut rejected = valid.clone();
        rejected["policy_caps"] = json!(null);
        rejected["write_policy"] = json!({"origin":"rejected","overrides":[],"unverified":"blocked",
            "rejection":{"cause":"invalid","reason":"the settings are invalid"}});
        let status: Response = serde_json::from_value(rejected.clone()).unwrap();
        assert_eq!(serde_json::to_value(status).unwrap(), rejected);
        assert!(decode(&rejected).unwrap().policy_caps.is_none());
        for (path, value) in [
            ("/policy_caps", valid["policy_caps"].clone()),
            ("/write_policy/rejection", json!(null)),
            ("/write_policy/rejection/cause", json!({"invalid":null})),
            ("/write_policy/rejection", json!(["invalid", "the settings are invalid"])),
            ("/write_policy/rejection/reason", json!("private.toml")),
            ("/write_policy/unverified", json!("allowed_by_default")),
            ("/write_policy/overrides", json!(["allow_unverified"])),
        ] {
            let mut bad = rejected.clone();
            *bad.pointer_mut(path).unwrap() = value;
            assert_eq!(decode(&bad), None, "{bad}");
        }
        let mut healthy = valid;
        healthy["write_policy"]["rejection"] = rejected["write_policy"]["rejection"].clone();
        assert_eq!(decode(&healthy), None);
        healthy["write_policy"]["rejection"] = json!(null);
        assert_eq!(decode(&healthy), None);
    }

    #[test]
    fn every_next_startup_profile_state_has_a_pinned_wire_form() {
        for (state, json) in [
            (Some(NextStartupProfile::None), r#"{"state":"none"}"#),
            (Some(NextStartupProfile::Set { name: "oc".into() }), r#"{"state":"set","name":"oc"}"#),
            (
                Some(NextStartupProfile::Rejected {
                    cause: RejectCause::Untrusted,
                    reason: "Users can write it".into(),
                }),
                r#"{"state":"rejected","cause":"untrusted","reason":"Users can write it"}"#,
            ),
            (None, "null"),
        ] {
            assert_eq!(serde_json::to_string(&state).unwrap(), json);
            assert_eq!(serde_json::from_str::<Option<NextStartupProfile>>(json).unwrap(), state);
        }
    }

    #[test]
    fn the_next_start_has_changed_only_when_another_startup_profile_or_none_is_stored() {
        let set = |name: &str| NextStartupProfile::Set { name: name.into() };
        let rejected = NextStartupProfile::Rejected { cause: RejectCause::Invalid, reason: "bad".into() };
        let applied = StartupProfileStatus::Applied { name: "oc".into(), all_applied: true };
        let skipped = StartupProfileStatus::Skipped {
            name: "oc".into(),
            cause: SkipCause::CrashGuard,
            reason: "crash guard tripped".into(),
        };
        let this_rejected =
            StartupProfileStatus::Rejected { cause: RejectCause::Untrusted, reason: "x".into() };
        for (next, this, changed) in [
            (NextStartupProfile::None, StartupProfileStatus::None, false),
            (set("oc"), applied.clone(), false),
            (set("oc"), skipped.clone(), false),
            (set("oc"), StartupProfileStatus::Pending { name: "oc".into() }, false),
            (rejected.clone(), this_rejected.clone(), false),
            (set("every"), StartupProfileStatus::None, true),
            (set("every"), applied.clone(), true),
            (set("every"), this_rejected, true),
            (NextStartupProfile::None, applied.clone(), true),
            (NextStartupProfile::None, skipped, true),
            (rejected, applied, true),
        ] {
            assert_eq!(next.changed_since(&this), changed, "{next:?} after {this:?}");
        }
    }

    #[test]
    fn every_startup_profile_state_has_a_pinned_wire_form() {
        for (state, json) in [
            (StartupProfileStatus::None, r#"{"state":"none"}"#),
            (StartupProfileStatus::Pending { name: "oc".into() }, r#"{"state":"pending","name":"oc"}"#),
            (
                StartupProfileStatus::Applied { name: "oc".into(), all_applied: true },
                r#"{"state":"applied","name":"oc","all_applied":true}"#,
            ),
            (
                StartupProfileStatus::Applied { name: "oc".into(), all_applied: false },
                r#"{"state":"applied","name":"oc","all_applied":false}"#,
            ),
            (
                StartupProfileStatus::Skipped {
                    name: "oc".into(),
                    cause: SkipCause::CrashGuard,
                    reason: "crash guard tripped".into(),
                },
                r#"{"state":"skipped","name":"oc","cause":"crash_guard","reason":"crash guard tripped"}"#,
            ),
            (
                StartupProfileStatus::Rejected {
                    cause: RejectCause::Unreadable,
                    reason: "can't read it".into(),
                },
                r#"{"state":"rejected","cause":"unreadable","reason":"can't read it"}"#,
            ),
        ] {
            assert_eq!(serde_json::to_string(&state).unwrap(), json);
            assert_eq!(serde_json::from_str::<StartupProfileStatus>(json).unwrap(), state);
        }
        for (cause, wire) in [
            (SkipCause::CrashGuard, "crash_guard"),
            (SkipCause::WritesBlocked, "writes_blocked"),
            (SkipCause::NoGpu, "no_gpu"),
        ] {
            assert_eq!(serde_json::to_string(&cause).unwrap(), format!("\"{wire}\""));
        }
        for (cause, wire) in [
            (RejectCause::Untrusted, "untrusted"),
            (RejectCause::Unreadable, "unreadable"),
            (RejectCause::Invalid, "invalid"),
        ] {
            assert_eq!(serde_json::to_string(&cause).unwrap(), format!("\"{wire}\""));
        }
        let uncapped = PolicyCaps::default();
        assert_eq!(
            serde_json::to_string(&uncapped).unwrap(),
            r#"{"max_power_percent":null,"max_core_offset_mhz":null,"max_memory_offset_mhz":null}"#
        );
    }
}
