//! Drive the real CLI against a private, scripted service. No hardware is opened.
#![allow(clippy::unwrap_used)]

use sol_core::compat::CompatMatrix;
use sol_core::sim::{SimConfig, SimulatedGpu};
use sol_ipc::framing::{Incoming, read_message, write_message};
use sol_ipc::{PROTOCOL_VERSION, Request, Response};
use sol_service::{Service, ServiceOptions};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::BufReader;
use tokio::net::windows::named_pipe::ServerOptions;
use tokio::time::timeout;

// Close on the first unscripted request. That also ends a successful watch after one sample.
async fn exchange(args: &[&str], replies: &[Response]) -> (Vec<Request>, Output) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let name =
        format!(r"\\.\pipe\sol-handshake-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let server = ServerOptions::new().first_pipe_instance(true).create(&name).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_sol"))
        .args(["--pipe", &name])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut requests = Vec::new();
    let result = timeout(Duration::from_secs(10), async {
        server.connect().await?;
        let mut pipe = BufReader::new(server);
        let mut replies = replies.iter();
        loop {
            let request = match read_message::<Request, _>(&mut pipe).await? {
                Incoming::Closed => break,
                Incoming::Malformed(reason) => return Err(std::io::Error::other(reason)),
                Incoming::Message(request) => request,
            };
            requests.push(request);
            let Some(reply) = replies.next() else { break };
            write_message(pipe.get_mut(), reply).await?;
        }
        drop(pipe);
        while child.try_wait()?.is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok(())
    })
    .await;
    if !matches!(result, Ok(Ok(()))) {
        let _ = child.kill();
    }
    let output = child.wait_with_output().unwrap();
    assert!(matches!(result, Ok(Ok(()))), "{args:?}: {result:?}, {requests:?}, {output:?}");
    (requests, output)
}

fn hello(protocol: u32) -> Response {
    Response::Hello { protocol, service_version: "test".into() }
}

fn simulated_status() -> Response {
    let dir = tempfile::tempdir().unwrap();
    let opts = ServiceOptions::from_config(dir.path().into(), Default::default(), None);
    let gpu = SimulatedGpu::new(SimConfig::default());
    let mut service = Service::with_devices(vec![Box::new(gpu)], opts, CompatMatrix::default());
    service.tick(Duration::from_secs(1));
    service.handle(Request::Status)
}

async fn check_refusals(command: &str) {
    for (reply, reason) in [
        (hello(PROTOCOL_VERSION - 1), "protocol mismatch"),
        (hello(PROTOCOL_VERSION + 1), "protocol mismatch"),
        (Response::Error { message: "protocol not supported".into() }, "protocol not supported"),
        (Response::Ok { message: "ok".into() }, "unexpected handshake reply"),
    ] {
        let (requests, output) = exchange(&[command], &[reply]).await;
        assert_eq!(requests, [Request::Hello { protocol: PROTOCOL_VERSION }], "{command}");
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains(reason) && error.contains("same release"), "{error}");
    }
}

#[tokio::test]
async fn one_shot_commands_require_a_matching_handshake_before_reading_or_writing() {
    check_refusals("status").await;
    check_refusals("reset").await;
    let replies = [hello(PROTOCOL_VERSION), simulated_status()];
    let (requests, output) = exchange(&["status", "--json"], &replies).await;
    assert_eq!(requests, [Request::Hello { protocol: PROTOCOL_VERSION }, Request::Status]);
    assert!(output.status.success() && output.stderr.is_empty(), "{output:?}");
    assert_eq!(serde_json::from_slice::<Response>(&output.stdout).unwrap(), replies[1]);
}

#[tokio::test]
async fn status_reports_policy_without_devices_and_rejection_is_success() {
    use sol_service::config::{ConfigOrigin, PolicyInputs};
    let dir = tempfile::tempdir().unwrap();
    for (origin, label) in [
        (ConfigOrigin::Defaults, "defaults"),
        (ConfigOrigin::Installed, "installed"),
        (ConfigOrigin::Console, "console"),
        (ConfigOrigin::Rejected(sol_ipc::RejectCause::Invalid), "rejected"),
    ] {
        let mut opts = ServiceOptions::from_config(dir.path().into(), Default::default(), None);
        let flag = origin == ConfigOrigin::Console;
        opts.policy_inputs = PolicyInputs { origin, allow_unverified_override: flag };
        opts.policy.allow_unverified = flag;
        if flag {
            opts.policy.max_core_offset_mhz = Some(0);
        }
        let mut svc = Service::with_devices(vec![], opts, CompatMatrix::default());
        let replies = [hello(PROTOCOL_VERSION), svc.handle(Request::Status)];
        let (requests, output) = exchange(&["status"], &replies).await;
        assert_eq!(requests, [Request::Hello { protocol: PROTOCOL_VERSION }, Request::Status]);
        assert!(output.status.success() && output.stderr.is_empty(), "{output:?}");
        let text = String::from_utf8(output.stdout).unwrap();
        let expected = match origin {
            ConfigOrigin::Rejected(_) => &[
                "blocked",
                "invalid",
                "policy caps: unavailable",
                "sol reset",
                "sol fan auto",
                "administrator",
                "sol-service install --config",
            ][..],
            ConfigOrigin::Console => &["allow_unverified", "allowed by default", "uncapped", "±0 MHz"][..],
            _ => &["requires opt-in", "overrides: none", "policy caps: none"][..],
        };
        assert!(text.contains(&format!("write policy: {label}")), "{text}");
        for word in expected {
            assert!(text.contains(word), "{text}");
        }
        let (_, json) = exchange(&["status", "--json"], &replies).await;
        assert!(json.status.success() && json.stderr.is_empty());
        let value: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
        assert_eq!(value["write_policy"]["origin"], label);
        assert_eq!(value, serde_json::to_value(&replies[1]).unwrap());
    }
}

#[tokio::test]
async fn invalid_policy_reports_failure_and_stops_tuning_but_watch_keeps_telemetry() {
    let mut status = simulated_status();
    let Response::Status { policy, devices, .. } = &mut status else { panic!() };
    *policy = None;
    let sample = serde_json::to_value(devices[0].telemetry.as_ref().unwrap()).unwrap();
    let replies = [hello(PROTOCOL_VERSION), status];
    let (_, human) = exchange(&["status"], &replies).await;
    assert_eq!(human.status.code(), Some(1));
    assert!(String::from_utf8(human.stderr).unwrap().contains("invalid write policy"));
    let text = String::from_utf8(human.stdout).unwrap();
    assert!(text.contains("now |") && !text.contains("policy caps: none"), "{text}");
    for args in [&["status", "--json"][..], &["fan", "fixed", "60"][..]] {
        let (requests, output) = exchange(args, &replies).await;
        assert_eq!(requests, [Request::Hello { protocol: PROTOCOL_VERSION }, Request::Status]);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8(output.stderr).unwrap().contains("invalid write policy"));
    }
    let mut watch = replies.to_vec();
    let mut empty = replies[1].clone();
    let Response::Status { devices, .. } = &mut empty else { panic!() };
    devices[0].telemetry = None;
    watch.push(empty);
    let (_, output) = exchange(&["watch", "--json", "--interval-ms", "100"], &watch).await;
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(), sample);
    assert_eq!(String::from_utf8(output.stderr).unwrap().matches("invalid write policy").count(), 1);
}

#[tokio::test]
async fn tuning_checks_status_and_recovery_does_not_need_permission() {
    let mut status = simulated_status();
    let ok = Response::Ok { message: "done".into() };
    let (requests, output) =
        exchange(&["fan", "fixed", "60"], &[hello(PROTOCOL_VERSION), status.clone(), ok.clone()]).await;
    assert!(output.status.success());
    assert!(matches!(
        &requests[..],
        [Request::Hello { protocol: PROTOCOL_VERSION }, Request::Status, Request::SetFan { .. }]
    ));
    let Response::Status { policy: Some(p), .. } = &mut status else { panic!() };
    p.policy_caps = None;
    p.write_policy.origin = sol_ipc::PolicyOrigin::Rejected;
    p.write_policy.unverified = sol_ipc::UnverifiedRule::Blocked;
    p.write_policy.rejection = Some(sol_ipc::ConfigRejection {
        cause: sol_ipc::RejectCause::Untrusted,
        reason: "the file could not be trusted".into(),
    });
    let (requests, output) = exchange(&["fan", "fixed", "60"], &[hello(PROTOCOL_VERSION), status]).await;
    assert_eq!(requests, [Request::Hello { protocol: PROTOCOL_VERSION }, Request::Status]);
    assert_eq!(output.status.code(), Some(1));
    let why = String::from_utf8(output.stderr).unwrap();
    assert!(why.contains("could not be trusted") && why.contains("sol fan auto"), "{why}");
    let (requests, output) = exchange(&["fan", "auto"], &[hello(PROTOCOL_VERSION), ok]).await;
    assert!(output.status.success());
    assert!(matches!(
        &requests[..],
        [
            Request::Hello { protocol: PROTOCOL_VERSION },
            Request::SetFan { setting: sol_core::profile::FanSetting::Auto, .. }
        ]
    ));
}

#[tokio::test]
async fn watch_requires_a_matching_handshake_then_streams_only_telemetry() {
    check_refusals("watch").await;
    let replies = [hello(PROTOCOL_VERSION), simulated_status()];
    let Response::Status { devices, .. } = &replies[1] else { unreachable!() };
    let sample = devices[0].telemetry.as_ref().unwrap();
    let (requests, output) = exchange(&["watch", "--json", "--interval-ms", "100"], &replies).await;
    assert_eq!(requests, [Request::Hello { protocol: PROTOCOL_VERSION }, Request::Status, Request::Status]);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
        serde_json::to_value(sample).unwrap()
    );
}
