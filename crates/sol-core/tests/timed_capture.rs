//! A backend can fail before discovery, during it, or on a later sample.
#![allow(clippy::unwrap_used)]
use sol_core::{
    Backend, BackendError, GpuDevice,
    recording::TimedCapture,
    sim::{SimBackend, SimConfig, SimulatedGpu},
};

#[derive(Debug)]
struct Unavailable;
impl Backend for Unavailable {
    fn name(&self) -> &'static str {
        "unavailable"
    }
    fn devices(&mut self) -> Result<Vec<Box<dyn GpuDevice>>, BackendError> {
        Err(BackendError::NotReady("private path".into()))
    }
}

#[test]
fn timed_capture_distinguishes_runtime_discovery_and_sensor_failures() {
    let gpu =
        SimulatedGpu::with_id(SimConfig { reports_fan_targets: false, ..Default::default() }, "sim:private");
    gpu.with_faults(|f| f.temp_sensor_fails = true);
    let mut capture = TimedCapture::default();
    capture.open("missing", || Err(BackendError::NotPresent("private host".into())));
    capture.open("unavailable", || Ok(Box::new(Unavailable)));
    capture.open("simulated", || Ok(Box::new(SimBackend::new(vec![gpu.clone()]))));
    let discovery = serde_json::to_value(capture.backends()).unwrap();
    assert!(!discovery.to_string().contains("private"));
    assert_eq!(discovery[0]["initialization"]["value"]["Err"], "not_present");
    assert!(discovery[0]["discovery"].is_null());
    assert_eq!(discovery[1]["discovery"]["value"]["Err"], "not_ready");
    let card = &discovery[2]["devices"][0];
    let before = serde_json::to_value(capture.sample()).unwrap()["readings"].take();
    assert_eq!(before[0]["id"], card["info"]["value"]["id"]);
    assert!(before[0]["telemetry"]["value"]["Ok"]["gpu_temp"].is_null());
    assert!(before[0]["telemetry"]["value"]["Ok"]["power_limit"].is_number());
    assert_eq!(before[0]["fan_targets"]["value"]["Err"], "not_supported");
    gpu.with_faults(|f| f.device_lost = true);
    let after = serde_json::to_value(capture.sample()).unwrap()["readings"].take();
    assert_eq!(after[0]["id"], before[0]["id"]);
    let mut end = 0;
    for call in [
        &discovery[0]["initialization"],
        &discovery[1]["initialization"],
        &discovery[1]["discovery"],
        &discovery[2]["initialization"],
        &discovery[2]["discovery"],
        &card["info"],
        &card["capabilities"],
        &before[0]["telemetry"],
        &before[0]["tuning_state"],
        &before[0]["fan_targets"],
    ] {
        let start = call["start_ns"].as_u64().unwrap();
        assert!(start >= end);
        end = start + call["duration_ns"].as_u64().unwrap();
    }
    for op in ["telemetry", "tuning_state", "fan_targets"] {
        assert_eq!(after[0][op]["value"]["Err"], "lost");
        assert!(after[0][op]["start_ns"].as_u64().unwrap() >= end);
    }
}
