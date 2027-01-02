//! Recovery and write consent at the GUI's connection to the simulated service.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use sol_core::backend::GpuDevice;
use sol_core::compat::CompatMatrix;
use sol_core::device::ClockDomain;
use sol_core::profile::FanSetting;
use sol_core::tuner::SafetyPolicy;
use sol_core::units::{MhzOffset, Milliwatts, Percent};
use sol_gui::{Answer, Connector, GuiCore, Unreachable};
use sol_ipc::framing::{Handler, Incoming, read_message, write_message};
use sol_ipc::{RejectCause, Request};
use sol_service::Service;
use sol_service::config::ConfigOrigin;
use std::sync::{Arc, Mutex};
use tokio::io::{BufReader, DuplexStream};

mod common;
use common::*;

#[tokio::test]
async fn recovery_rejects_a_click_for_a_gpu_that_disappeared() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 2);
    let handle = running.handler();
    let removed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let gone = removed.clone();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let sent = writes.clone();
    let link = Duplex::to(Arc::new(move |req| {
        if !matches!(req, Request::Hello { .. } | Request::Status) {
            sent.lock().unwrap().push(req.clone());
        }
        let mut response = handle(req);
        if let sol_ipc::Response::Status { devices, .. } = &mut response
            && gone.load(std::sync::atomic::Ordering::SeqCst)
        {
            devices.truncate(1);
        }
        response
    }));
    let mut gui = GuiCore::new(link.clone(), dir.path().join("profiles"), Arc::new(FakePlatform::default()));
    gui.poll().await;
    gui.select_device("sim:1").unwrap();
    let displayed = gui.tuning().selected.unwrap();
    // Both GPUs are present, but the old picker value no longer matches.
    assert!(gui.return_fans("sim:0").await.is_err());
    link.take_down(Unreachable::Stopped);
    assert!(!gui.poll().await.controls_enabled);
    link.bring_up();
    // The previous selection persists, but there is no current device list yet.
    assert!(gui.return_fans(&displayed).await.is_err());
    assert!(writes.lock().unwrap().is_empty());
    removed.store(true, std::sync::atomic::Ordering::SeqCst);
    gui.poll().await;
    assert_eq!(gui.tuning().selected.as_deref(), Some("sim:0"));
    assert!(gui.return_fans(&displayed).await.is_err());
    assert!(gui.reset_displayed(&displayed).await.is_err());
    assert!(writes.lock().unwrap().is_empty());
    gui.reset_displayed("sim:0").await.unwrap();
    assert!(matches!(&writes.lock().unwrap()[..], [Request::Reset { device: Some(id) }] if id.0 == "sim:0"));
}

#[tokio::test]
async fn a_delayed_confirmation_cannot_authorize_a_new_tray_question() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 2);
    let folder = dir.path().join("profiles");
    std::fs::create_dir(&folder).unwrap();
    for name in ["first", "second"] {
        std::fs::write(
            folder.join(format!("{name}.toml")),
            format!("schema = 1\nname = \"{name}\"\n[power]\npercent = 80\n"),
        )
        .unwrap();
    }
    let (mut gui, link) = gui_with_profiles(&running, &folder);
    gui.poll().await;
    gui.apply_profile("first.toml").await.unwrap();
    let first = gui.tuning().question.unwrap();
    link.take_down(Unreachable::Stopped);
    tokio::task::yield_now().await;
    link.bring_up();
    gui.poll().await;
    assert!(gui.apply_from_tray("second.toml").await);
    let second = gui.tuning().question.unwrap();
    let before = running.gpus[0].tuning_state().unwrap();
    assert!(gui.answer_shown(first.number, Answer::Confirm).await.is_err());
    assert_eq!(running.gpus[0].tuning_state().unwrap(), before);
    assert_eq!(gui.tuning().question.unwrap(), second);
    gui.answer_shown(second.number, Answer::Confirm).await.unwrap();
    assert_ne!(running.gpus[0].tuning_state().unwrap(), before);
}

#[tokio::test]
async fn changed_policy_cancels_opt_in_and_invalid_policy_blocks_all_apply_paths() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::with_policy(dir.path(), 1, SafetyPolicy::default(), CompatMatrix::default());
    let handle = running.handler();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let sent = writes.clone();
    let state = Arc::new(Mutex::new(0));
    let phase = state.clone();
    let link = Duplex::to(Arc::new(move |req| {
        if req.tunes() {
            sent.lock().unwrap().push(req.clone());
        }
        let mut response = handle(req);
        if let sol_ipc::Response::Status { policy, .. } = &mut response {
            match *phase.lock().unwrap() {
                0 => {}
                1 => policy.as_mut().unwrap().write_policy.origin = sol_ipc::PolicyOrigin::Console,
                _ => *policy = None,
            }
        }
        response
    }));
    let mut gui = GuiCore::new(link, dir.path().join("profiles"), Arc::new(FakePlatform::default()));
    gui.poll().await;
    gui.new_draft("quiet").unwrap();
    gui.set_offset(ClockDomain::Core, Some(90)).unwrap();
    gui.save().unwrap();
    gui.apply().await.unwrap();
    gui.apply_anyway("sim:0").unwrap();
    gui.poll().await;
    assert!(gui.tuning().question.is_some());
    *state.lock().unwrap() = 1;
    gui.poll().await;
    assert!(gui.tuning().can_apply);
    assert!(gui.tuning().question.is_none());
    assert!(gui.answer(Answer::Confirm).await.is_err());
    gui.apply_anyway("sim:0").unwrap();
    *state.lock().unwrap() = 2;
    gui.poll().await;
    assert!(gui.tuning().question.is_none());
    assert!(gui.apply_anyway("sim:0").is_err());
    assert!(gui.apply().await.is_err());
    assert!(gui.apply_profile("quiet.toml").await.is_err());
    assert!(gui.apply_from_tray("quiet.toml").await);
    assert!(!gui.tuning().can_apply);
    assert_eq!(writes.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_restart_or_disconnect_drops_multi_gpu_consent_but_keeps_local_questions() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 2);
    let folder = dir.path().join("profiles");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("quiet.toml"), "schema = 1\nname = \"quiet\"\n[power]\npercent = 80\n")
        .unwrap();
    let (mut gui, link) = gui_with_profiles(&running, &folder);
    gui.poll().await;
    for restart in [true, false] {
        gui.apply_profile("quiet.toml").await.unwrap();
        gui.poll().await;
        assert!(gui.tuning().question.is_some());
        link.take_down(Unreachable::Stopped);
        tokio::task::yield_now().await;
        if restart {
            link.bring_up();
        }
        assert_eq!(gui.poll().await.controls_enabled, restart);
        assert!(gui.tuning().question.is_none());
        assert!(gui.answer(Answer::Confirm).await.is_err());
        link.bring_up();
        gui.poll().await;
    }
    gui.delete_profile("quiet.toml").unwrap();
    link.take_down(Unreachable::Stopped);
    gui.poll().await;
    assert_eq!(gui.tuning().question.unwrap().title, "Delete quiet.toml?");
}

/// The service handles each write, then the pipe breaks before it can reply.
struct LoseReplies {
    handle: Handler,
    received: Arc<Mutex<Vec<Request>>>,
}

impl Connector for LoseReplies {
    type Stream = DuplexStream;

    async fn connect(&self) -> Result<DuplexStream, Unreachable> {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let received = self.received.clone();
        let handle = self.handle.clone();
        tokio::spawn(async move {
            let mut stream = BufReader::new(server);
            while let Incoming::Message(req) = read_message::<Request, _>(&mut stream).await.unwrap() {
                let read = matches!(req, Request::Hello { .. } | Request::Status);
                received.lock().unwrap().push(req.clone());
                let reply = handle(req);
                if !read {
                    break;
                }
                write_message(stream.get_mut(), &reply).await.unwrap();
            }
        });
        Ok(client)
    }
}

#[tokio::test]
async fn a_lost_automatic_apply_is_not_replayed_even_if_status_shows_stock() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    let received = Arc::new(Mutex::new(Vec::new()));
    let link = LoseReplies { handle: running.handler(), received: received.clone() };
    let platform = Arc::new(FakePlatform::default());
    let mut gui = GuiCore::new(link, dir.path().join("profiles"), platform.clone());
    gui.poll().await;
    gui.new_draft("gaming").unwrap();
    gui.set_power(Some(90.0)).unwrap();
    gui.save().unwrap();
    gui.add_app_rule("game.exe", "gaming").await.unwrap();
    let writes = || {
        received
            .lock()
            .unwrap()
            .iter()
            .filter(|r| !matches!(r, Request::Hello { .. } | Request::Status))
            .count()
    };
    platform.launch("game.exe");
    gui.check_apps().await;
    assert_eq!(writes(), 1);
    assert_eq!(running.gpus[0].tuning_state().unwrap().power_limit, Some(Milliwatts(288_000)));
    assert_eq!(gui.tuning().result.unwrap().title, "Write outcome unknown");

    // A reset by a different client after the reply was lost cannot authorize a retry.
    running.handler()(Request::Reset { device: None });
    gui.poll().await;
    gui.check_apps().await;
    gui.check_apps().await;
    assert_eq!(writes(), 1);
    assert!(gui.tuning().manager.apps.line.unwrap().contains("unknown"));
    platform.exit("game.exe");
    gui.check_apps().await;
    assert_eq!(writes(), 1, "no restoration for an uncertain switch");
    platform.launch("game.exe");
    gui.check_apps().await;
    assert_eq!(writes(), 2, "a fresh launch can switch");
}

#[tokio::test]
async fn a_lost_write_reply_refreshes_status_without_repeating_the_write() {
    let dir = tempfile::tempdir().unwrap();
    let running = Running::new(dir.path(), 1);
    let received = Arc::new(Mutex::new(Vec::new()));
    let link = LoseReplies { handle: running.handler(), received: received.clone() };
    let mut gui = GuiCore::new(link, dir.path().join("profiles"), Arc::new(FakePlatform::default()));
    gui.poll().await;
    gui.new_draft("quiet").unwrap();
    gui.set_power(Some(90.0)).unwrap();
    for operation in ["reset", "apply", "fans", "clear"] {
        received.lock().unwrap().clear();
        let outcome = match operation {
            "reset" => gui.reset_all().await,
            "apply" => gui.apply().await,
            "fans" => gui.return_fans("sim:0").await,
            _ => gui.clear_guard().await.map(|_| ()),
        };
        let calls = received.lock().unwrap().clone();
        assert!(matches!(&calls[..], [_, Request::Hello { .. }, Request::Status]), "{calls:?}");
        assert!(matches!(
            (operation, &calls[0]),
            ("reset", Request::Reset { .. })
                | ("apply", Request::ApplyProfile { .. })
                | ("fans", Request::SetFan { .. })
                | ("clear", Request::GuardClear)
        ));
        assert!(outcome.unwrap_err().contains("unknown"));
        gui.poll().await;
        assert_eq!(gui.tuning().result.unwrap().title, "Write outcome unknown");
        assert_eq!(received.lock().unwrap().len(), 4);
    }
}

#[tokio::test]
async fn rejected_config_allows_selected_fans_and_separate_stock_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let mut opts = options(dir.path());
    opts.policy = SafetyPolicy::default();
    opts.policy_inputs = ConfigOrigin::Rejected(RejectCause::Invalid).into();
    let mut a = sim("sim:0");
    let mut b = sim("sim:1");
    let service =
        Service::with_devices(vec![Box::new(a.clone()), Box::new(b.clone())], opts, CompatMatrix::default());
    let stock = b.tuning_state().unwrap();
    a.set_fan_duty(Percent::clamped(70.0)).unwrap();
    b.set_fan_duty(Percent::clamped(70.0)).unwrap();
    b.set_power_limit(Milliwatts(250_000)).unwrap();
    b.set_clock_offset(ClockDomain::Core, MhzOffset(90)).unwrap();
    let tuned = b.tuning_state().unwrap();
    assert_ne!(stock.power_limit, tuned.power_limit);
    let writes = Arc::new(Mutex::new(Vec::new()));
    let sent = writes.clone();
    let service = Mutex::new(service);
    let link = Duplex::to(Arc::new(move |req| {
        if !matches!(req, Request::Hello { .. } | Request::Status) {
            sent.lock().unwrap().push(req.clone());
        }
        service.lock().unwrap().handle(req)
    }));
    let mut gui = GuiCore::new(link, dir.path().join("profiles"), Arc::new(FakePlatform::default()));
    assert!(gui.return_fans("sim:1").await.is_err());
    gui.poll().await;
    gui.select_device("sim:1").unwrap();
    gui.new_draft("quiet").unwrap();
    gui.return_fans("sim:1").await.unwrap();
    assert!(matches!(&writes.lock().unwrap()[..],
        [Request::SetFan { device: Some(id), setting: FanSetting::Auto, allow_unverified: false }] if id.0 == "sim:1"));
    assert!(b.fans_on_firmware() && !a.fans_on_firmware());
    assert_eq!(b.tuning_state().unwrap(), tuned);
    assert_eq!(gui.tuning().result.unwrap().title, "Fans returned to firmware");
    gui.reset_displayed("sim:1").await.unwrap();
    assert_eq!(b.tuning_state().unwrap(), stock);
    assert!(!a.fans_on_firmware());
    assert!(
        matches!(&writes.lock().unwrap()[..], [_, Request::Reset { device: Some(id) }] if id.0 == "sim:1")
    );
}
