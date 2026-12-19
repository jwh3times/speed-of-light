//! A recording file is untrusted input: `Recording::from_json` checks it before anything reads it.
#![allow(clippy::unwrap_used)]
use sol_core::{
    Backend, BackendError, Capabilities, ClockDomain, DeviceError, DeviceId, DeviceInfo, DeviceResult,
    GpuDevice, MhzOffset, Milliwatts, Percent, Telemetry, TuningState, Vendor,
    recording::{Origin, Recording, SEGMENT_LIMIT, Stop, TimedCapture},
    sim::{SimBackend, SimConfig, SimulatedGpu},
};

/// A finished one-segment `sol record` document from simulated GPUs, `samples` polls long.
fn capture(gpus: Vec<SimulatedGpu>, samples: usize) -> String {
    capture_from("simulated", Box::new(SimBackend::new(gpus)), samples)
}

fn capture_from(label: &'static str, backend: Box<dyn Backend>, samples: usize) -> String {
    let mut capture = TimedCapture::default();
    capture.open(label, || Ok(backend));
    let mut out = Vec::new();
    let mut left = samples;
    let stop = capture
        .write_segment(&mut out, SEGMENT_LIMIT, || {
            let due = left > 0;
            left = left.saturating_sub(1);
            due
        })
        .unwrap();
    assert_eq!(stop, Stop::Complete);
    String::from_utf8(out).unwrap()
}

fn sim(n: usize) -> Vec<SimulatedGpu> {
    (0..n).map(|i| SimulatedGpu::with_id(SimConfig::default(), &format!("sim:{i}"))).collect()
}

/// An NVIDIA card as the hardware backend would present it, read from a simulated GPU.
#[derive(Debug)]
struct Nvidia {
    info: DeviceInfo,
    gpu: SimulatedGpu,
}

impl GpuDevice for Nvidia {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }
    fn capabilities(&self) -> DeviceResult<Capabilities> {
        self.gpu.capabilities()
    }
    fn telemetry(&self) -> DeviceResult<Telemetry> {
        self.gpu.telemetry()
    }
    fn tuning_state(&self) -> DeviceResult<TuningState> {
        self.gpu.tuning_state()
    }
    fn set_power_limit(&mut self, _: Milliwatts) -> DeviceResult<()> {
        Err(DeviceError::NotSupported)
    }
    fn set_clock_offset(&mut self, _: ClockDomain, _: MhzOffset) -> DeviceResult<()> {
        Err(DeviceError::NotSupported)
    }
    fn set_fan_duty(&mut self, _: Percent) -> DeviceResult<()> {
        Err(DeviceError::NotSupported)
    }
    fn set_fans_auto(&mut self) -> DeviceResult<()> {
        Err(DeviceError::NotSupported)
    }
}

#[derive(Debug)]
struct Nvml;

impl Backend for Nvml {
    fn name(&self) -> &'static str {
        "nvidia-nvml"
    }
    fn devices(&mut self) -> Result<Vec<Box<dyn GpuDevice>>, BackendError> {
        let info = DeviceInfo {
            id: DeviceId("nvml:GPU-12345678-aaaa-bbbb-cccc-1234567890ab".into()),
            vendor: Vendor::Nvidia,
            name: "NVIDIA GeForce RTX 3080 Ti".into(),
            architecture: Some("Ampere".into()),
            driver_version: Some("621.47".into()),
            vbios_version: Some("94.02.42.00.a1".into()),
            pci_bus_id: Some("00000000:01:00.0".into()),
        };
        Ok(vec![Box::new(Nvidia { info, gpu: SimulatedGpu::new(SimConfig::default()) })])
    }
}

#[test]
fn a_hardware_recording_validates_as_hardware() {
    let text = capture_from("nvidia-nvml", Box::new(Nvml), 2);
    assert!(!text.contains("12345678") && !text.contains("01:00"), "{text}");
    let summary = Recording::from_json(text.as_bytes()).unwrap().summary();
    assert_eq!(summary.origin, Origin::Hardware);
    assert_eq!(summary.gpus[0].vendor, Vendor::Nvidia);
    assert_eq!(summary.gpus[0].name, "NVIDIA GeForce RTX 3080 Ti");
    assert_eq!(summary.gpus[0].driver_version.as_deref(), Some("621.47"));
}

#[test]
fn a_finished_simulated_capture_validates_and_summarises() {
    let text = capture(sim(2), 3);
    let summary = Recording::from_json(text.as_bytes()).unwrap().summary();
    assert_eq!(summary.schema, 1);
    assert_eq!(summary.stop, Stop::Complete);
    assert_eq!(summary.origin, Origin::Simulated);
    assert_eq!(summary.samples, 3);
    assert_eq!(summary.backends.len(), 1);
    assert_eq!(summary.backends[0].name, "simulated");
    assert_eq!(summary.backends[0].discovery, Some(Ok(2)));
    assert_eq!(summary.gpus.len(), 2);
    for gpu in &summary.gpus {
        assert_eq!(gpu.vendor, Vendor::Simulated);
        assert!(gpu.id.starts_with("gpu:"));
        assert_eq!(gpu.capabilities, Ok(()));
        for read in &gpu.reads {
            assert_eq!((read.ok, read.failures.len()), (3, 0), "{}", read.operation);
        }
    }
    assert_ne!(summary.gpus[0].id, summary.gpus[1].id);
}

fn problems(text: &str) -> Vec<String> {
    Recording::from_json(text.as_bytes()).unwrap_err().problems
}

fn mentions(problems: &[String], needle: &str) -> bool {
    problems.iter().any(|p| p.contains(needle))
}

#[test]
fn a_changed_value_breaks_the_checksum_but_reformatting_does_not() {
    let text = capture(sim(1), 2);
    let tampered = text.replacen("\"power_limit\": 320000", "\"power_limit\": 330000", 1);
    assert_ne!(tampered, text);
    let found = problems(&tampered);
    assert!(mentions(&found, "SHA-256"), "{found:?}");

    let reindented = text.replace("  ", "\t").replace('\n', "\r\n");
    Recording::from_json(reindented.as_bytes()).unwrap();
    let compact: serde_json::Value = serde_json::from_str(&text).unwrap();
    Recording::from_json(compact.to_string().as_bytes()).unwrap();

    let malformed = text.replacen("\"sha256\": \"", "\"sha256\": \"x", 1);
    let found = problems(&malformed);
    assert!(mentions(&found, "isn't a SHA-256 checksum"), "{found:?}");
    let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    let sha = doc["sha256"].as_str().unwrap();
    // One digit too many, then the right length with a letter past `f`, then uppercase.
    for wrong in [format!("{sha}0"), format!("g{}", &sha[1..]), sha.to_uppercase()] {
        let found = problems(&text.replacen(sha, &wrong, 1));
        assert!(mentions(&found, "isn't a SHA-256 checksum"), "{wrong}: {found:?}");
    }
}

#[test]
fn oversized_input_is_refused_before_it_is_parsed() {
    // Not even JSON: the size alone decides.
    let found = problems(&" ".repeat(SEGMENT_LIMIT + 1));
    assert_eq!(found.len(), 1);
    assert!(mentions(&found, "32 MiB"), "{found:?}");
    // Whitespace up to the limit is still read.
    let text = capture(sim(1), 1);
    let padded = format!("{text}{}", " ".repeat(SEGMENT_LIMIT - text.len()));
    Recording::from_json(padded.as_bytes()).unwrap();
}

#[test]
fn an_unsupported_schema_or_another_document_is_named_as_such() {
    let text = capture(sim(1), 1);
    let future = text.replacen("\"recording_schema\": 1", "\"recording_schema\": 2", 1);
    let found = problems(&future);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(mentions(&found, "unsupported recording schema 2"), "{found:?}");

    let report = r#"{"schema": 1, "devices": []}"#;
    let found = problems(report);
    assert!(mentions(&found, "recording_schema"), "{found:?}");

    let found = problems("{\"recording_schema\": 1, \"backends\": [");
    assert!(mentions(&found, "line 1"), "{found:?}");

    for not_an_object in ["", "  \n", "[{\"recording_schema\": 1}]", "\"recording_schema\""] {
        let found = problems(not_an_object);
        assert_eq!(found, ["the file isn't a JSON object, so it isn't a recording `sol record` wrote"]);
    }
    // Whitespace before the object is still an object.
    Recording::from_json(format!("\r\n  {text}").as_bytes()).unwrap();
}

#[test]
fn a_recording_from_before_checksums_says_to_record_again() {
    let text = capture(sim(1), 1);
    let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    doc.as_object_mut().unwrap().remove("sha256");
    let found = problems(&serde_json::to_string_pretty(&doc).unwrap());
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(mentions(&found, "no `sha256` checksum, so sol v0.15 or v0.16 wrote it"), "{found:?}");
    assert!(mentions(&found, "record it again"), "{found:?}");
}

#[test]
fn a_file_with_no_backends_or_an_absolute_clock_is_refused() {
    let text = capture(sim(1), 1);
    let found = edited(&text, |doc| {
        doc["backends"] = serde_json::json!([]);
        doc["samples"] = serde_json::json!([]);
    });
    assert!(mentions(&found, "lists no backends"), "{found:?}");

    // A wall-clock time in nanoseconds since 1970, where capture starts its own clock at zero.
    let found = edited(&text, |doc| {
        let shift = 1_766_000_000_000_000_000u64;
        for path in [&["initialization"][..], &["discovery"]] {
            let call = path.iter().fold(&mut doc["backends"][0], |v, k| &mut v[*k]);
            call["start_ns"] = (call["start_ns"].as_u64().unwrap() + shift).into();
        }
    });
    assert!(mentions(&found, "the first call starts"), "{found:?}");
    assert!(mentions(&found, "an absolute time"), "{found:?}");

    // Moving the whole timeline, so calls stay in order: up to a minute in is still capture's own
    // clock, and a second more is not.
    let starting_at = |first_ns: u64| {
        edited(&text, |doc| {
            let delta = first_ns - doc["backends"][0]["initialization"]["start_ns"].as_u64().unwrap();
            shift_starts(doc, delta);
        })
    };
    let found = starting_at(60_000_000_000);
    assert_eq!(found.len(), 1, "only the checksum: {found:?}");
    let found = starting_at(61_000_000_000);
    assert!(mentions(&found, "the first call starts 61 s after capture began"), "{found:?}");
}

fn shift_starts(value: &mut serde_json::Value, delta: u64) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                match v.as_u64() {
                    Some(start) if key == "start_ns" => *v = (start + delta).into(),
                    _ => shift_starts(v, delta),
                }
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(|v| shift_starts(v, delta)),
        _ => {}
    }
}

/// Edit a recording as JSON. The checksum no longer matches, so expect that problem too.
fn edited(text: &str, edit: impl FnOnce(&mut serde_json::Value)) -> Vec<String> {
    let mut doc: serde_json::Value = serde_json::from_str(text).unwrap();
    edit(&mut doc);
    let found = problems(&doc.to_string());
    assert!(mentions(&found, "SHA-256"), "{found:?}");
    found
}

#[test]
fn every_sample_reads_each_discovered_gpu_once() {
    let text = capture(sim(2), 3);
    let found = edited(&text, |doc| doc["samples"][1][0]["id"] = "gpu:00000000000000ff".into());
    assert!(mentions(&found, "sample 2 names a GPU that no backend discovered"), "{found:?}");
    assert!(mentions(&found, "sample 2 has no reading for GPU 1"), "{found:?}");

    let found = edited(&text, |doc| {
        let first = doc["samples"][2][0].clone();
        doc["samples"][2][1] = first;
    });
    assert!(mentions(&found, "sample 3 reads GPU 1 more than once"), "{found:?}");
    assert!(mentions(&found, "sample 3 has no reading for GPU 2"), "{found:?}");

    let found = edited(&text, |doc| {
        let id = doc["backends"][0]["devices"][0]["info"]["value"]["id"].clone();
        doc["backends"][0]["devices"][1]["info"]["value"]["id"] = id;
    });
    assert!(mentions(&found, "GPU 2 has the same identifier as GPU 1"), "{found:?}");

    let found = edited(&text, |doc| doc["backends"][0]["discovery"]["value"]["Ok"] = 3.into());
    assert!(mentions(&found, "simulated discovered 3 GPUs but lists 2"), "{found:?}");

    let found = edited(&text, |doc| doc["backends"][0]["discovery"] = serde_json::Value::Null);
    assert!(mentions(&found, "simulated started but has no discovery"), "{found:?}");

    let found = edited(&text, |doc| {
        doc["backends"][0]["discovery"]["value"] = serde_json::json!({"Err": "not_ready"})
    });
    assert!(mentions(&found, "simulated discovered nothing but lists 2 GPUs"), "{found:?}");

    let found = edited(&text, |doc| {
        doc["backends"][0]["initialization"]["value"] = serde_json::json!({"Err": "init"})
    });
    assert!(mentions(&found, "simulated failed to start but has a discovery"), "{found:?}");

    let found = edited(&text, |doc| {
        let backend = &mut doc["backends"][0];
        backend["initialization"]["value"] = serde_json::json!({"Err": "init"});
        backend["discovery"] = serde_json::Value::Null;
    });
    assert!(mentions(&found, "simulated discovered nothing but lists 2 GPUs"), "{found:?}");
}

#[test]
fn calls_follow_one_another_in_the_order_they_were_written() {
    let text = capture(sim(1), 2);
    let found = edited(&text, |doc| {
        let earlier = doc["samples"][0][0]["fan_targets"]["start_ns"].clone();
        doc["samples"][1][0]["telemetry"]["start_ns"] = earlier;
    });
    assert!(mentions(&found, "sample 2, GPU 1 telemetry starts before the previous call ended"), "{found:?}");

    let found = edited(&text, |doc| {
        doc["backends"][0]["devices"][0]["capabilities"]["duration_ns"] = u64::MAX.into()
    });
    assert!(
        mentions(&found, "GPU 1 capabilities ends past the largest time a recording can hold"),
        "{found:?}"
    );
}

#[test]
fn identifying_text_is_refused_without_being_repeated() {
    let text = capture(sim(1), 1);
    let host = "DESKTOP-JDOE";
    for (field, value, problem) in [
        ("id", "GPU-12345678-aaaa-bbbb-cccc-1234567890ab", "GPU 1's identifier isn't a recording pseudonym"),
        ("id", "gpu:0123456789abcdef0", "GPU 1's identifier isn't a recording pseudonym"),
        ("id", "gpu:0123456789abcdeg", "GPU 1's identifier isn't a recording pseudonym"),
        ("name", "Simulated GPU at C:/Users/DESKTOP-JDOE", "GPU 1's name isn't a model name"),
        ("architecture", "DESKTOP-JDOE", "GPU 1's architecture isn't one sol knows"),
        ("driver_version", "DESKTOP-JDOE", "GPU 1's driver version isn't a version number"),
        ("vbios_version", "DESKTOP-JDOE", "GPU 1's VBIOS version isn't a version number"),
    ] {
        let found =
            edited(&text, |doc| doc["backends"][0]["devices"][0]["info"]["value"][field] = value.into());
        assert!(mentions(&found, problem), "{field}: {found:?}");
        assert!(!found.iter().any(|p| p.contains(host) || p.contains("GPU-1234")), "{found:?}");
    }
    let found = edited(&text, |doc| doc["backends"][0]["name"] = host.into());
    assert!(mentions(&found, "backend 1 isn't one `sol record` writes"), "{found:?}");
    assert!(!found.iter().any(|p| p.contains(host)), "{found:?}");

    // Redaction's own placeholder is fine anywhere.
    let found = edited(&text, |doc| {
        let info = &mut doc["backends"][0]["devices"][0]["info"]["value"];
        for field in ["name", "architecture", "driver_version", "vbios_version"] {
            info[field] = "redacted".into();
        }
    });
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn simulated_and_hardware_observations_are_never_mixed() {
    let text = capture(sim(1), 1);
    let found = edited(&text, |doc| doc["backends"][0]["name"] = "nvidia-nvml".into());
    assert!(mentions(&found, "GPU 1 is simulated but nvidia-nvml is a hardware backend"), "{found:?}");
    let found =
        edited(&text, |doc| doc["backends"][0]["devices"][0]["info"]["value"]["vendor"] = "nvidia".into());
    assert!(mentions(&found, "GPU 1 isn't simulated but simulated is the simulator"), "{found:?}");
    let found = edited(&text, |doc| {
        let mut hardware = doc["backends"][0].clone();
        hardware["name"] = "nvidia-nvml".into();
        hardware["discovery"]["value"]["Ok"] = 0.into();
        hardware["devices"] = serde_json::json!([]);
        doc["backends"].as_array_mut().unwrap().insert(0, hardware);
    });
    assert!(mentions(&found, "the file mixes the simulator with hardware backends"), "{found:?}");
}

#[test]
fn unusual_readings_and_failed_reads_are_kept_and_counted() {
    let frozen = SimConfig { ambient: -40.0, ..Default::default() };
    let gpus =
        vec![SimulatedGpu::with_id(frozen, "sim:0"), SimulatedGpu::with_id(SimConfig::default(), "sim:1")];
    gpus[1].with_faults(|f| f.device_lost = true);
    let text = capture(gpus, 2);
    let recording = Recording::from_json(text.as_bytes()).unwrap();
    let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["samples"][0][0]["telemetry"]["value"]["Ok"]["gpu_temp"], -40.0);

    let summary = recording.summary();
    assert_eq!(summary.gpus[1].capabilities, Err("lost"));
    for read in &summary.gpus[1].reads {
        assert_eq!((read.ok, read.failures.as_slice()), (0, &[("lost", 2)][..]), "{}", read.operation);
    }
    assert!(summary.gpus[0].reads.iter().all(|r| r.ok == 2));
    assert!(summary.polls.is_some());
    assert!(summary.span > std::time::Duration::ZERO);
}

#[test]
fn a_badly_damaged_file_lists_a_bounded_number_of_problems() {
    let text = capture(sim(1), 30);
    let found = edited(&text, |doc| {
        for frame in doc["samples"].as_array_mut().unwrap() {
            frame[0]["id"] = "gpu:00000000000000ff".into();
        }
    });
    assert_eq!(found.len(), 21, "{found:?}");
    assert_eq!(found[20], "and 41 more problems");

    // Exactly as many as are listed: the checksum, two for each of 9 samples, and the vendor.
    let found = edited(&text, |doc| {
        for frame in doc["samples"].as_array_mut().unwrap().iter_mut().take(9) {
            frame[0]["id"] = "gpu:00000000000000ff".into();
        }
        doc["backends"][0]["devices"][0]["info"]["value"]["vendor"] = "nvidia".into();
    });
    assert_eq!(found.len(), 20, "{found:?}");
    assert!(!mentions(&found, "more problems"), "{found:?}");
}

const PRIVATE: &str = "C:\\\\Users\\\\jdoe\\\\DESKTOP-JDOE";

#[test]
fn structure_errors_say_where_without_repeating_the_file() {
    let text = capture(sim(1), 1);
    for (what, tampered) in [
        ("unknown field", text.replacen("\"pstate\"", &format!("\"{PRIVATE}\": 1, \"pstate\""), 1)),
        ("invalid type", text.replacen("\"pstate\": 8", &format!("\"pstate\": \"{PRIVATE}\""), 1)),
        ("unknown variant", text.replacen("\"idle\"", &format!("\"{PRIVATE}\""), 1)),
    ] {
        assert_ne!(tampered, text, "{what}");
        let found = problems(&tampered);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("line "), "{found:?}");
        assert!(found[0].contains(what), "{found:?}");
        assert!(found[0].contains("expected"), "{found:?}");
        assert!(!found[0].contains("jdoe"), "{found:?}");
    }
    let found = problems(&text.replacen("\"name\": \"Simulated GPU\",", "", 1));
    assert!(mentions(&found, "missing field `name`"), "{found:?}");
}
