//! The recording boundary, with no vendor runtime or hardware.
#![allow(clippy::unwrap_used)]

use sol_core::recording::Snapshot;
use sol_core::sim::{SimBackend, SimConfig, SimulatedGpu};
use sol_core::{
    Backend, BackendError, Capabilities, ClockDomain, DeviceError, DeviceId, DeviceInfo, DeviceResult,
    GpuDevice, MhzOffset, Milliwatts, Percent, Telemetry, TuningState, Vendor,
};
use std::sync::{Arc, Mutex};

#[test]
fn simulated_snapshot_replays_readings_and_missing_temperature() {
    let gpu = SimulatedGpu::new(SimConfig::default());
    gpu.set_load(0.75);
    gpu.with_faults(|f| f.temp_sensor_fails = true);
    let snapshot = Snapshot::capture(&mut SimBackend::new(vec![gpu.clone()])).unwrap();
    let json = snapshot.to_json().unwrap();
    assert!(json.contains("\n  \"recording_schema\": 1"));
    let mut replay = Snapshot::from_json(&json).unwrap();
    let devices = replay.devices().unwrap();
    assert_eq!(devices.len(), 1);
    let card = &devices[0];
    assert_eq!(card.info().vendor, Vendor::Simulated);
    assert_eq!(card.info().name, gpu.info().name);
    assert_eq!(card.capabilities(), gpu.capabilities());
    let observed = gpu.telemetry().unwrap();
    gpu.set_load(0.0);
    let sample = card.telemetry().unwrap();
    assert_eq!(sample.gpu_temp, None);
    assert_eq!(sample.gpu_utilization.unwrap().get(), 75.0);
    assert_eq!(sample, observed);
}

#[test]
fn snapshot_rejects_ambiguous_discovery_and_inconsistent_documents() {
    let gpu = SimulatedGpu::with_id(SimConfig::default(), "sim:0");
    for cards in [vec![], vec![gpu.clone(), gpu.clone()]] {
        assert!(Snapshot::capture(&mut SimBackend::new(cards)).is_err());
    }
    let mut snapshot = Snapshot::capture(&mut SimBackend::new(vec![gpu])).unwrap();
    let devices = snapshot.devices().unwrap();
    assert_eq!(devices[0].info().driver_version.as_deref(), Some("0.0"));
    let json = snapshot.to_json().unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(&json).unwrap();
    doc["discovery"]["value"] = 2.into();
    assert!(Snapshot::from_json(&doc.to_string()).is_err());
    assert!(
        Snapshot::from_json(&json.replace("\"recording_schema\": 1", "\"recording_schema\": 2")).is_err()
    );
}

#[derive(Debug, Clone, Default)]
struct Driver(Arc<Mutex<Vec<&'static str>>>);

impl Backend for Driver {
    fn name(&self) -> &'static str {
        "simulated"
    }
    fn devices(&mut self) -> Result<Vec<Box<dyn GpuDevice>>, BackendError> {
        self.0.lock().unwrap().push("devices");
        Ok(vec![Box::new(Card(
            self.0.clone(),
            DeviceInfo {
                id: DeviceId("sim:private-uuid".into()),
                vendor: Vendor::Simulated,
                name: "Model 42".into(),
                architecture: Some("Ampere".into()),
                driver_version: Some("621.47".into()),
                vbios_version: Some("94.02".into()),
                pci_bus_id: Some("0000:ab:00.0".into()),
            },
        ))])
    }
}

#[derive(Debug)]
struct Card(Arc<Mutex<Vec<&'static str>>>, DeviceInfo);
impl GpuDevice for Card {
    fn info(&self) -> &DeviceInfo {
        self.0.lock().unwrap().push("info");
        &self.1
    }
    fn capabilities(&self) -> DeviceResult<Capabilities> {
        self.0.lock().unwrap().push("capabilities");
        Err(DeviceError::InvalidValue("private-uuid".into()))
    }
    fn telemetry(&self) -> DeviceResult<Telemetry> {
        self.0.lock().unwrap().push("telemetry");
        Err(DeviceError::Other(r"C:\Users\private-user\private-host\log".into()))
    }
    fn tuning_state(&self) -> DeviceResult<TuningState> {
        panic!()
    }
    fn set_power_limit(&mut self, _: Milliwatts) -> DeviceResult<()> {
        panic!()
    }
    fn set_clock_offset(&mut self, _: ClockDomain, _: MhzOffset) -> DeviceResult<()> {
        panic!()
    }
    fn set_fan_duty(&mut self, _: Percent) -> DeviceResult<()> {
        panic!()
    }
    fn set_fans_auto(&mut self) -> DeviceResult<()> {
        panic!()
    }
}

#[test]
fn snapshot_reads_once_and_redacts_before_serializing() {
    let mut driver = Driver::default();
    let json = Snapshot::capture(&mut driver).unwrap().to_json().unwrap();
    assert_eq!(*driver.0.lock().unwrap(), ["devices", "info", "capabilities", "telemetry"]);
    assert!(!json.contains("private"));
    assert!(!json.contains("ab:00"));
    let doc: serde_json::Value = serde_json::from_str(&json).unwrap();
    let mut end = 0;
    for field in ["discovery", "info", "capabilities", "telemetry"] {
        let start = doc[field]["start_ns"].as_u64().unwrap();
        assert!(start >= end);
        end = start + doc[field]["duration_ns"].as_u64().unwrap();
    }
    let mut snapshot = Snapshot::from_json(&json).unwrap();
    let devices = snapshot.devices().unwrap();
    let card = &devices[0];
    let info = card.info();
    assert_eq!(info.pci_bus_id, None);
    assert_eq!(info.name, "Model 42");
    assert_eq!(info.architecture.as_deref(), Some("Ampere"));
    assert_eq!(info.driver_version.as_deref(), Some("621.47"));
    assert_eq!(info.vbios_version.as_deref(), Some("94.02"));
    assert!(matches!(card.capabilities(), Err(DeviceError::InvalidValue(_))));
    assert!(matches!(card.telemetry(), Err(DeviceError::Other(_))));
    assert_eq!(snapshot.devices().unwrap()[0].info().id, info.id);
    let mut second = Snapshot::capture(&mut driver).unwrap();
    assert_ne!(second.devices().unwrap()[0].info().id, info.id);
}

#[test]
fn metadata_cannot_smuggle_a_path_or_raw_identifier() {
    for name in [
        r"C:\Users\alice",
        "Model gpu-secret",
        "alice",
        "DESKTOP-ALICE",
        "20261216T084500Z",
        "Model /Users/alice",
    ] {
        let gpu =
            SimulatedGpu::with_id(SimConfig { name: name.into(), ..Default::default() }, "sim:gpu-secret");
        let json = Snapshot::capture(&mut SimBackend::new(vec![gpu])).unwrap().to_json().unwrap();
        let doc: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(doc["info"]["value"]["name"], "redacted", "{name}");
    }
    for name in ["NVIDIA RTX 6000 Ada Generation™", "Model A/B"] {
        let gpu = SimulatedGpu::new(SimConfig { name: name.into(), ..Default::default() });
        let snapshot = Snapshot::capture(&mut SimBackend::new(vec![gpu])).unwrap();
        assert!(snapshot.to_json().unwrap().contains(name));
    }
}

#[test]
fn schema_one_rejects_new_fields_inside_fan_readings_and_capabilities() {
    let gpu = SimulatedGpu::new(SimConfig::default());
    let json = Snapshot::capture(&mut SimBackend::new(vec![gpu])).unwrap().to_json().unwrap();
    for pointer in [
        "/telemetry/value/Ok/fans/0",
        "/capabilities/value/Ok/fans",
        "/capabilities/value/Ok/power_limit",
        "/capabilities/value/Ok/core_offset",
    ] {
        let mut doc: serde_json::Value = serde_json::from_str(&json).unwrap();
        doc.pointer_mut(pointer).unwrap()["extra"] = true.into();
        assert!(Snapshot::from_json(&doc.to_string()).is_err(), "{pointer}");
    }
}
