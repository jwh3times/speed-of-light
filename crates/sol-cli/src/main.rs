//! `sol`: command-line client.
//!
//! Most commands talk to `sol-service` over its named pipe. `probe`, `doctor`, `record`,
//! `recording` and `profile check` work without the service; `selftest` opens the hardware directly.

mod direct;
mod format;
mod record;
mod recording;
mod selftest;
mod signals;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use sol_core::DeviceId;
use sol_core::profile::{FanSetting, Profile};
use sol_core::units::Percent;
use sol_ipc::{PROTOCOL_VERSION, Request, Response, StatusPolicy};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Parser, Debug)]
#[command(name = "sol", version, about = "Speed of Light: GPU tuning, fan control and monitoring")]
struct Cli {
    /// Named pipe of the service.
    #[arg(long, global = true, default_value = sol_ipc::PIPE_NAME)]
    pipe: String,
    /// Machine-readable output.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// List backends and GPUs with capabilities and one telemetry sample (read-only, no service).
    Probe {
        #[arg(long, value_name = "N")]
        simulate: Option<u32>,
    },
    /// Write a hardware report for bug reports and the compatibility matrix (read-only).
    Doctor {
        #[arg(long, value_name = "N")]
        simulate: Option<u32>,
        #[arg(long, short)]
        out: Option<PathBuf>,
    },
    /// Record read-only GPU observations to a new JSON file (no service).
    Record(record::Options),
    /// Inspect or validate a recording file (read-only, no service).
    Recording {
        #[command(subcommand)]
        command: recording::Command,
    },
    /// Exercise each control on one GPU, verify it, and restore it. Needs --write and admin.
    Selftest {
        #[arg(long)]
        device: Option<String>,
        #[arg(long)]
        write: bool,
        #[arg(long)]
        ignore_conflicts: bool,
        #[arg(long, value_name = "N")]
        simulate: Option<u32>,
        /// Also record every call the selftest makes, redacted, to this new file for a hardware
        /// report. Needs --write: recording never changes a setting itself. Existing files are
        /// never replaced.
        #[arg(long, value_name = "PATH")]
        record: Option<std::path::PathBuf>,
    },
    /// Profile utilities.
    Profile {
        #[command(subcommand)]
        command: ProfileCommand,
    },
    /// Status of every GPU the service manages.
    Status,
    /// Live telemetry until Ctrl+C.
    Watch {
        #[arg(long, default_value_t = 1000)]
        interval_ms: u64,
    },
    /// Apply a profile file.
    Apply {
        file: PathBuf,
        #[arg(long)]
        allow_unverified: bool,
    },
    /// Return GPUs to stock settings.
    Reset {
        #[arg(long)]
        device: Option<String>,
    },
    /// Set fans to firmware control or a fixed duty.
    Fan {
        #[command(subcommand)]
        mode: FanCommand,
        #[arg(long, global = true)]
        device: Option<String>,
        #[arg(long, global = true)]
        allow_unverified: bool,
    },
    /// Inspect or clear the crash guard.
    Guard {
        #[command(subcommand)]
        command: Option<GuardCommand>,
    },
}

#[derive(Subcommand, Debug)]
enum ProfileCommand {
    /// Validate a profile without applying it.
    Check { file: PathBuf },
}

#[derive(Subcommand, Debug)]
enum FanCommand {
    Auto,
    Fixed { duty: f32 },
}

#[derive(Subcommand, Debug)]
enum GuardCommand {
    Status,
    Clear,
}

fn read_profile(path: &PathBuf) -> Result<Profile> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(Profile::from_toml(&text)?)
}

async fn connect(
    pipe: &str,
) -> Result<sol_ipc::framing::Client<tokio::net::windows::named_pipe::NamedPipeClient>> {
    let mut client = sol_ipc::pipe::connect(pipe).await.map_err(|e| open_error(pipe, e))?;
    let reason = match client.call(&Request::Hello { protocol: PROTOCOL_VERSION }).await? {
        Response::Hello { protocol, .. } if protocol == PROTOCOL_VERSION => return Ok(client),
        Response::Hello { protocol, .. } => {
            format!("protocol mismatch: sol speaks {PROTOCOL_VERSION}, the service speaks {protocol}")
        }
        Response::Error { message } => message,
        _ => "unexpected handshake reply".into(),
    };
    bail!("{reason}. Install sol and sol-service from the same release.")
}

/// The error for a pipe `sol` couldn't open, or refused.
fn open_error(pipe: &str, e: sol_ipc::pipe::OpenError) -> anyhow::Error {
    use sol_ipc::identity::PipeKind;
    use sol_ipc::pipe::OpenError;
    let e = match e {
        OpenError::Io(e) => e,
        // Something answers, so "can't reach the service" would be wrong: say what is.
        e @ OpenError::Unverified { .. } => return anyhow::Error::new(e),
        OpenError::Impostor(i) => return anyhow::Error::new(i),
    };
    // Only the default pipe is the installed service's; a custom one is a console session.
    let why = if PipeKind::of(pipe) == PipeKind::Default {
        format!("can't reach the service on {pipe}: {}", sol_service::winsvc::installed_state().explain())
    } else {
        format!("can't reach the service on {pipe}. Is `sol-service run --pipe {pipe}` running?")
    };
    unreachable_error(why, e)
}

/// The error for a pipe `sol` couldn't open. Not found means only that nothing serves the pipe,
/// which `why` already says; the raw "cannot find the file" error would read like a missing file,
/// so it is dropped. Any other error (access denied, pipe busy) stays as the cause, where it helps.
fn unreachable_error(why: String, e: std::io::Error) -> anyhow::Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        anyhow::anyhow!(why)
    } else {
        anyhow::Error::new(e).context(why)
    }
}

async fn call(pipe: &str, req: Request) -> Result<Response> {
    let mut client = connect(pipe).await?;
    if req.tunes() {
        let Response::Status { policy, .. } = client.call(&Request::Status).await? else {
            bail!("expected service status before tuning");
        };
        if let Err(reason) = StatusPolicy::tuning_caps(policy.as_ref()) {
            let message = policy.as_ref().map_or_else(|| reason.into(), format::policy_summary);
            return Ok(Response::Error { message });
        }
    }
    Ok(client.call(&req).await?)
}

fn print_response(resp: &Response, json: bool) -> Result<i32> {
    if json {
        if matches!(resp, Response::Status { policy: None, .. }) {
            bail!("{}", StatusPolicy::INVALID);
        }
        println!("{}", serde_json::to_string_pretty(resp)?);
    }
    let code = match resp {
        Response::Applied { reports } => {
            if !json {
                if reports.is_empty() {
                    println!("no device matched");
                }
                for r in reports {
                    print!("{}", format::report(r));
                }
            }
            if reports.iter().all(|r| r.all_applied()) && !reports.is_empty() { 0 } else { 2 }
        }
        Response::Status { devices, guard, backends, startup_profile, next_startup_profile, policy } => {
            if !json {
                println!("{}", format::startup_profile_line(startup_profile));
                if let Some(line) =
                    format::next_startup_profile_line(startup_profile, next_startup_profile.as_ref())
                {
                    println!("{line}");
                }
                if let Some(policy) = policy {
                    println!("{}\n", format::policy_summary(policy));
                }
                if let Some(line) = format::backends_line(backends, devices.is_empty()) {
                    println!("{line}\n");
                }
                if let Some(g) = guard {
                    println!(
                        "! crash guard tripped by profile {:?}. `sol guard clear` to reset.\n",
                        g.profile
                    );
                }
                for d in devices {
                    println!("{}", format::status_block(d));
                }
                if policy.is_none() {
                    bail!("{}", StatusPolicy::INVALID);
                }
            }
            0
        }
        Response::Guard { tripped } => {
            if !json {
                match tripped {
                    Some(g) => {
                        println!("tripped by profile {:?} (armed at unix {})", g.profile, g.armed_at_unix)
                    }
                    None => println!("clear"),
                }
            }
            0
        }
        Response::Ok { message } => {
            if !json {
                println!("{message}");
            }
            0
        }
        Response::Error { message } => {
            if !json {
                eprintln!("error: {message}");
            }
            1
        }
        Response::Hello { .. } => 0,
    };
    Ok(code)
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let json = cli.json;
    let req = match cli.command {
        Command::Probe { simulate } => return direct::probe(simulate, json),
        Command::Doctor { simulate, out } => return direct::doctor(simulate, out),
        Command::Record(options) => return record::run(options),
        Command::Recording { command } => return recording::run(command),
        Command::Selftest { device, write, ignore_conflicts, simulate, record } => {
            return selftest::selftest(simulate, device, write, ignore_conflicts, record, json);
        }
        Command::Profile { command: ProfileCommand::Check { file } } => {
            let p = read_profile(&file)?;
            println!("{}: ok ({})", file.display(), p.name);
            return Ok(());
        }
        Command::Watch { interval_ms } => {
            let mut client = connect(&cli.pipe).await?;
            let mut tick = tokio::time::interval(Duration::from_millis(interval_ms.max(100)));
            let mut warned = false;
            loop {
                tokio::select! {
                    _ = tick.tick() => {}
                    _ = tokio::signal::ctrl_c() => return Ok(()),
                }
                if let Response::Status { devices, policy, .. } = client.call(&Request::Status).await? {
                    if policy.is_none() && !warned {
                        eprintln!("{}", StatusPolicy::INVALID);
                    }
                    warned = policy.is_none();
                    for d in devices {
                        match &d.telemetry {
                            Some(t) if json => println!("{}", serde_json::to_string(t)?),
                            Some(t) => println!("{}", format::telemetry_line(&d.info.name, t)),
                            None if json => continue,
                            None => println!(
                                "{} | {}",
                                d.info.name,
                                d.telemetry_error.as_deref().unwrap_or("no data")
                            ),
                        }
                    }
                }
            }
        }
        Command::Status => Request::Status,
        Command::Apply { file, allow_unverified } => {
            Request::ApplyProfile { profile: read_profile(&file)?, allow_unverified }
        }
        Command::Reset { device } => Request::Reset { device: device.map(DeviceId) },
        Command::Fan { mode, device, allow_unverified } => Request::SetFan {
            device: device.map(DeviceId),
            setting: match mode {
                FanCommand::Auto => FanSetting::Auto,
                FanCommand::Fixed { duty } => FanSetting::Fixed { duty: Percent::new(duty)? },
            },
            allow_unverified,
        },
        Command::Guard { command } => match command {
            None | Some(GuardCommand::Status) => Request::GuardStatus,
            Some(GuardCommand::Clear) => Request::GuardClear,
        },
    };
    let resp = call(&cli.pipe, req).await?;
    let code = print_response(&resp, json)?;
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{open_error, unreachable_error};
    use sol_ipc::identity::{Impostor, PipeKind};
    use sol_ipc::pipe::OpenError;
    use std::io;

    #[test]
    fn an_impostor_is_refused_in_its_own_words_alone() {
        let impostor = Impostor {
            pipe: r"\\.\pipe\speed-of-light".into(),
            kind: PipeKind::Default,
            pid: Some(4321),
            account: r"DESKTOP\sam".into(),
        };
        let e = open_error(r"\\.\pipe\speed-of-light", OpenError::Impostor(impostor));
        let chain: Vec<String> = e.chain().map(|c| c.to_string()).collect();
        // Not "can't reach the service", and nothing about whether it's installed: it is the
        // impostor that is in the way.
        assert_eq!(
            chain,
            [
                r"refused \\.\pipe\speed-of-light: the process serving it (PID 4321) runs as DESKTOP\sam, not as SYSTEM or an administrator, so it isn't Speed of Light's service. Nothing was sent."
            ]
        );
    }

    #[test]
    fn a_server_that_couldnt_be_checked_is_not_reported_as_unreachable() {
        let e = OpenError::Unverified {
            pipe: r"\\.\pipe\sol-dev".into(),
            source: io::Error::from_raw_os_error(5),
        };
        let chain: Vec<String> = open_error(r"\\.\pipe\sol-dev", e).chain().map(|c| c.to_string()).collect();
        assert_eq!(chain.len(), 1, "{chain:?}");
        assert!(
            chain[0].starts_with(r"couldn't check who serves \\.\pipe\sol-dev, so nothing was sent to it: "),
            "{chain:?}"
        );
        assert!(chain[0].contains("os error 5"), "{chain:?}");
    }

    #[test]
    fn not_found_drops_the_raw_error_and_anything_else_keeps_it() {
        let not_found = unreachable_error("nothing serves it".into(), io::Error::from_raw_os_error(2));
        assert_eq!(format!("{not_found:?}"), "nothing serves it");

        // ERROR_ACCESS_DENIED: the raw error says why, so it stays as the cause.
        let denied = unreachable_error("can't reach it".into(), io::Error::from_raw_os_error(5));
        let chain: Vec<String> = denied.chain().map(|c| c.to_string()).collect();
        assert_eq!(chain.len(), 2, "{chain:?}");
        assert_eq!(chain[0], "can't reach it");
        assert!(chain[1].contains("os error 5"), "{chain:?}");
    }
}
