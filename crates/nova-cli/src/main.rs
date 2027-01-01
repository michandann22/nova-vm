use nova_core::{
    QemuAccelerator, QemuBootConfig, QemuDiskFormat, QemuLaunchPlan, QemuProcess, VmRecord,
    VmRegistry, VmSpec, WorkloadKind, default_registry_path, detect_host_info,
    probe_hardware_acceleration, recommended_qemu_accelerator,
};
use serde::Deserialize;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use sysinfo::{Pid, ProcessesToUpdate, System};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    name: String,
    workload: ConfigWorkload,
    memory_mib: u32,
    vcpu_count: u16,
    qemu_executable: Option<String>,
    disk_image: Option<String>,
    cdrom_iso: Option<String>,
    display: Option<bool>,
    disk_format: Option<String>,
    disk_read_only: Option<bool>,
    firmware: Option<String>,
    kernel: Option<String>,
    initrd: Option<String>,
    kernel_cmdline: Option<String>,
    machine_type: Option<String>,
    cpu_model: Option<String>,
    accelerator: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ConfigWorkload {
    SystemVm,
    WasmApplication,
}

impl From<ConfigWorkload> for WorkloadKind {
    fn from(value: ConfigWorkload) -> Self {
        match value {
            ConfigWorkload::SystemVm => Self::SystemVm,
            ConfigWorkload::WasmApplication => Self::WasmApplication,
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("host") => {
            let host = detect_host_info();
            let acceleration = probe_hardware_acceleration();
            println!("Host operating system: {:?}", host.host_os);
            println!("Host architecture: {}", host.host_arch);
            println!("Acceleration backend: {:?}", acceleration.backend);
            println!("Acceleration status: {:?}", acceleration.status);
            println!(
                "Recommended QEMU accelerator: {}",
                recommended_qemu_accelerator(&acceleration).as_str()
            );
            println!("Details: {}", acceleration.details);
            println!("System VM execution: not available until a backend is integrated");
            println!("WASM execution: Wasmtime with restricted WASI Preview 1 support");
        }
        Some("run-wasm") => {
            let Some(module_path) = args.next() else {
                eprintln!("usage: nova run-wasm <module.wasm> [args...]");
                std::process::exit(2);
            };
            let app_args = args.collect::<Vec<_>>();
            if let Err(error) = nova_core::run_wasi_preview1(Path::new(&module_path), &app_args) {
                eprintln!("Could not run WebAssembly application: {error}");
                std::process::exit(1);
            }
        }
        Some("qemu-info") => {
            let Some(executable) = args.next() else {
                eprintln!("usage: nova qemu-info <qemu_executable>");
                std::process::exit(2);
            };
            if let Err(error) = qemu_info(&executable) {
                eprintln!("Could not inspect QEMU: {error}");
                std::process::exit(1);
            }
        }
        Some("qemu-check") => {
            let (Some(executable), Some(accelerator)) = (args.next(), args.next()) else {
                eprintln!("usage: nova qemu-check <qemu_executable> <tcg|kvm|whpx>");
                std::process::exit(2);
            };
            match parse_accelerator(Some(&accelerator))
                .and_then(|backend| qemu_check(&executable, backend))
            {
                Ok(()) => println!("QEMU successfully initialized the {accelerator} accelerator."),
                Err(error) => {
                    eprintln!("QEMU could not initialize {accelerator}: {error}");
                    std::process::exit(1);
                }
            }
        }
        Some("vm") => match args.next().as_deref() {
            Some("list") => match vm_list() {
                Ok(output) => print!("{output}"),
                Err(error) => {
                    eprintln!("Could not list registered VMs: {error}");
                    std::process::exit(1);
                }
            },
            Some("status") => {
                let Some(name) = args.next() else {
                    eprintln!("usage: nova vm status <name>");
                    std::process::exit(2);
                };
                match vm_status(&name) {
                    Ok(output) => print!("{output}"),
                    Err(error) => {
                        eprintln!("Could not check VM {name}: {error}");
                        std::process::exit(1);
                    }
                }
            }
            Some("inspect") => {
                let Some(name) = args.next() else {
                    eprintln!("usage: nova vm inspect <name>");
                    std::process::exit(2);
                };
                match vm_inspect(&name) {
                    Ok(output) => print!("{output}"),
                    Err(error) => {
                        eprintln!("Could not inspect VM {name}: {error}");
                        std::process::exit(1);
                    }
                }
            }
            Some("guest-status") => {
                let Some(name) = args.next() else {
                    eprintln!("usage: nova vm guest-status <name>");
                    std::process::exit(2);
                };
                match vm_guest_status(&name) {
                    Ok(output) => print!("{output}"),
                    Err(error) => {
                        eprintln!("Could not query guest status for {name}: {error}");
                        std::process::exit(1);
                    }
                }
            }
            Some("stop") => {
                let Some(name) = args.next() else {
                    eprintln!("usage: nova vm stop <name>");
                    std::process::exit(2);
                };
                match vm_stop(&name) {
                    Ok(output) => print!("{output}"),
                    Err(error) => {
                        eprintln!("Could not stop VM {name}: {error}");
                        std::process::exit(1);
                    }
                }
            }
            Some("pause") => {
                let Some(name) = args.next() else {
                    eprintln!("usage: nova vm pause <name>");
                    std::process::exit(2);
                };
                match vm_pause(&name) {
                    Ok(output) => print!("{output}"),
                    Err(error) => {
                        eprintln!("Could not pause VM {name}: {error}");
                        std::process::exit(1);
                    }
                }
            }
            Some("resume") => {
                let Some(name) = args.next() else {
                    eprintln!("usage: nova vm resume <name>");
                    std::process::exit(2);
                };
                match vm_resume(&name) {
                    Ok(output) => print!("{output}"),
                    Err(error) => {
                        eprintln!("Could not resume VM {name}: {error}");
                        std::process::exit(1);
                    }
                }
            }
            Some("restart") => {
                let Some(name) = args.next() else {
                    eprintln!("usage: nova vm restart <name>");
                    std::process::exit(2);
                };
                match vm_restart(&name) {
                    Ok(output) => print!("{output}"),
                    Err(error) => {
                        eprintln!("Could not restart VM {name}: {error}");
                        std::process::exit(1);
                    }
                }
            }
            Some("forget") => {
                let Some(name) = args.next() else {
                    eprintln!("usage: nova vm forget <name>");
                    std::process::exit(2);
                };
                match vm_forget(&name) {
                    Ok(output) => print!("{output}"),
                    Err(error) => {
                        eprintln!("Could not forget VM {name}: {error}");
                        std::process::exit(1);
                    }
                }
            }
            Some("recover") => match vm_recover() {
                Ok(output) => print!("{output}"),
                Err(error) => {
                    eprintln!("Could not recover VM registry state: {error}");
                    std::process::exit(1);
                }
            },
            _ => {
                eprintln!(
                    "usage: nova vm <list|inspect <name>|status <name>|guest-status <name>|pause <name>|resume <name>|stop <name>|restart <name>|recover|forget <name>>"
                );
                std::process::exit(2);
            }
        },
        Some("info") => {
            println!("NOVA VM {}", env!("CARGO_PKG_VERSION"));
            println!("Hybrid virtualization foundation");
            println!("System VM: QEMU launch adapter");
            println!("Application runtime: Wasmtime with restricted WASI Preview 1 support");
        }
        Some("validate") => {
            let Some(path) = args.next() else {
                eprintln!("usage: nova validate <config.toml>");
                std::process::exit(2);
            };
            match validate_config(&path) {
                Ok(()) => println!("Configuration is valid: {path}"),
                Err(error) => {
                    eprintln!("Invalid configuration: {error}");
                    std::process::exit(1);
                }
            }
        }
        Some("launch") => {
            let first = args.next();
            let (detached, path) = if first.as_deref() == Some("--detach") {
                (true, args.next())
            } else {
                (false, first)
            };
            let Some(path) = path else {
                eprintln!("usage: nova launch [--detach] <config.toml>");
                std::process::exit(2);
            };
            match launch_config(&path, detached) {
                Ok(Some(status)) if status.success() => {
                    println!("QEMU guest exited successfully.")
                }
                Ok(Some(status)) => {
                    eprintln!("QEMU guest exited with status: {status}");
                    std::process::exit(1);
                }
                Ok(None) => {}
                Err(error) => {
                    eprintln!("Could not launch QEMU guest: {error}");
                    std::process::exit(1);
                }
            }
        }
        _ => {
            println!("NOVA VM — hybrid virtualization platform");
            println!("Commands:");
            println!("  nova info");
            println!("  nova host");
            println!("  nova run-wasm <module.wasm> [args...]");
            println!("  nova qemu-info <qemu_executable>");
            println!("  nova qemu-check <qemu_executable> <tcg|kvm|whpx>");
            println!("  nova validate <config.toml>");
            println!("  nova launch [--detach] <config.toml>");
            println!("  nova vm list");
            println!("  nova vm inspect <name>");
            println!("  nova vm status <name>");
            println!("  nova vm guest-status <name>");
            println!("  nova vm pause <name>");
            println!("  nova vm resume <name>");
            println!("  nova vm stop <name>");
            println!("  nova vm restart <name>");
            println!("  nova vm recover");
            println!("  nova vm forget <name>");
        }
    }
}

fn vm_list() -> Result<String, String> {
    let path = default_registry_path().map_err(|error| error.to_string())?;
    let registry = VmRegistry::load(&path).map_err(|error| error.to_string())?;
    let mut output = format!("VM registry: {}\n", path.display());
    if registry.records().next().is_none() {
        output.push_str("No VMs are registered.\n");
        return Ok(output);
    }

    output.push_str("Registered VMs:\n");
    for record in registry.records() {
        output.push_str(&format!(
            "- {} | PID {} | {} | {}\n",
            record.name,
            record.process_id,
            record.executable.display(),
            verify_process_identity(record)
        ));
    }
    Ok(output)
}

/// Reconcile durable VM records with live OS processes without killing or
/// deleting anything. Stopped entries remain available for an explicit restart.
fn vm_recover() -> Result<String, String> {
    let path = default_registry_path().map_err(|error| error.to_string())?;
    let registry = VmRegistry::load(&path).map_err(|error| error.to_string())?;
    let mut output = format!("VM recovery report: {}\\n", path.display());
    if registry.records().next().is_none() {
        output.push_str("No registered VMs to recover.\n");
        return Ok(output);
    }

    for record in registry.records() {
        let recovery = recovery_description(
            verify_process_identity(record),
            !record.launch_args.is_empty(),
        );
        output.push_str(&format!(
            "- {} | PID {} | {}\\n",
            record.name, record.process_id, recovery
        ));
    }
    Ok(output)
}

/// Remove a registry entry only when the recorded PID is definitively absent.
/// Running, stale, and unverified identities are deliberately preserved.
fn vm_forget(name: &str) -> Result<String, String> {
    let path = default_registry_path().map_err(|error| error.to_string())?;
    let mut registry = VmRegistry::load(&path).map_err(|error| error.to_string())?;
    let record = registry
        .get(name)
        .ok_or_else(|| format!("VM \"{name}\" is not registered"))?;
    let state = verify_process_identity(record);
    if !forget_allowed(state) {
        return Err(format!(
            "refusing to remove VM \"{name}\" because its process state is {state}; only a definitively stopped VM can be forgotten"
        ));
    }
    registry.remove(name);
    registry
        .save(&path)
        .map_err(|error| format!("could not save VM registry at {}: {error}", path.display()))?;
    Ok(format!(
        "Forgot stopped VM \"{name}\". Registry: {}\\n",
        path.display()
    ))
}

fn forget_allowed(state: &str) -> bool {
    state == "stopped (process ID not found)"
}

fn launch_record_replacement_allowed(state: &str) -> bool {
    state == "stopped (process ID not found)"
}

fn recovery_description(state: &str, has_launch_args: bool) -> &'static str {
    match state {
        "running (process identity verified)" => {
            "running; process identity verified and manageable"
        }
        "stopped (process ID not found)" if has_launch_args => {
            "stopped; saved launch arguments are available for nova vm restart"
        }
        "stopped (process ID not found)" => {
            "stopped; no saved launch arguments, so restart is unavailable"
        }
        "stale (process identity does not match; refusing to treat it as this VM)" => {
            "stale; left untouched because the PID belongs to a different process"
        }
        _ => "unverified; left untouched because process identity could not be confirmed",
    }
}

fn vm_status(name: &str) -> Result<String, String> {
    let path = default_registry_path().map_err(|error| error.to_string())?;
    let registry = VmRegistry::load(&path).map_err(|error| error.to_string())?;
    let record = registry
        .get(name)
        .ok_or_else(|| format!("VM \"{name}\" is not registered"))?;
    Ok(format!(
        "Name: {}\nProcess ID: {}\nState: {}\n",
        record.name,
        record.process_id,
        verify_process_identity(record)
    ))
}

/// Query QEMU's guest execution state without changing the VM.
fn vm_guest_status(name: &str) -> Result<String, String> {
    let path = default_registry_path().map_err(|error| error.to_string())?;
    let registry = VmRegistry::load(&path).map_err(|error| error.to_string())?;
    let record = registry
        .get(name)
        .ok_or_else(|| format!("VM \"{name}\" is not registered"))?;
    if verify_process_identity(record) != "running (process identity verified)" {
        return Err(format!(
            "VM \"{name}\" is not running with a verified process identity"
        ));
    }
    let port = record
        .qmp_port
        .ok_or_else(|| format!("VM \"{name}\" has no QMP control endpoint"))?;
    let state = send_qmp_query_status(port)
        .ok_or_else(|| "QMP query-status failed or returned an invalid guest state".to_string())?;
    if verify_process_identity(record) != "running (process identity verified)" {
        return Err(format!(
            "VM \"{name}\" process identity changed while querying guest status"
        ));
    }
    Ok(format!("VM: {}\nGuest state: {}\n", record.name, state))
}

fn verify_process_identity(record: &nova_core::VmRecord) -> &'static str {
    let Some(expected_start_time) = record.process_start_time_unix_secs else {
        return "unverified (registry record has no process start time)";
    };

    let mut system = System::new();
    let pid = Pid::from_u32(record.process_id);
    system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    let Some(process) = system.process(pid) else {
        return "stopped (process ID not found)";
    };

    let Some(actual_executable) = process.exe() else {
        return "unverified (operating system did not expose executable path)";
    };
    if !process_identity_matches(
        expected_start_time,
        &record.executable,
        process.start_time(),
        actual_executable,
    ) {
        return "stale (process identity does not match; refusing to treat it as this VM)";
    }

    "running (process identity verified)"
}

fn process_identity_matches(
    expected_start_time: u64,
    expected_executable: &Path,
    actual_start_time: u64,
    actual_executable: &Path,
) -> bool {
    if expected_start_time != actual_start_time {
        return false;
    }

    let expected = std::fs::canonicalize(expected_executable)
        .unwrap_or_else(|_| expected_executable.to_path_buf());
    let actual = std::fs::canonicalize(actual_executable)
        .unwrap_or_else(|_| actual_executable.to_path_buf());
    #[cfg(windows)]
    {
        expected
            .to_string_lossy()
            .eq_ignore_ascii_case(&actual.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        expected == actual
    }
}

/// Pause or resume a verified QEMU process through its loopback QMP endpoint.
fn vm_qmp_action(name: &str, command: &str, result: &str) -> Result<String, String> {
    let path = default_registry_path().map_err(|error| error.to_string())?;
    let registry = VmRegistry::load(&path).map_err(|error| error.to_string())?;
    let record = registry
        .get(name)
        .ok_or_else(|| format!("VM \"{name}\" is not registered"))?;
    if verify_process_identity(record) != "running (process identity verified)" {
        return Err(format!(
            "VM \"{name}\" is not running with a verified process identity"
        ));
    }
    let port = record
        .qmp_port
        .ok_or_else(|| format!("VM \"{name}\" has no QMP control endpoint"))?;
    if !send_qmp_command(port, command) {
        return Err(format!(
            "QMP command \"{command}\" was rejected or unavailable"
        ));
    }
    if verify_process_identity(record) != "running (process identity verified)" {
        return Err(format!(
            "VM \"{name}\" process identity changed while applying the QMP command"
        ));
    }
    Ok(format!("VM \"{name}\" {result}.\n"))
}

fn vm_pause(name: &str) -> Result<String, String> {
    vm_qmp_action(name, "stop", "paused")
}

fn vm_resume(name: &str) -> Result<String, String> {
    vm_qmp_action(name, "cont", "resumed")
}

fn vm_stop(name: &str) -> Result<String, String> {
    let path = default_registry_path().map_err(|error| error.to_string())?;
    let mut registry = VmRegistry::load(&path).map_err(|error| error.to_string())?;
    let record = registry
        .get(name)
        .cloned()
        .ok_or_else(|| format!("VM \"{name}\" is not registered"))?;

    let shutdown_result = match verify_process_identity(&record) {
        "running (process identity verified)" => stop_vm_process(&record)?,
        "stopped (process ID not found)" => "already stopped",
        "stale (process identity does not match; refusing to treat it as this VM)" => {
            return Err(format!(
                "VM \"{name}\" has a stale PID record; refusing to terminate an unrelated process"
            ));
        }
        _ => {
            return Err(format!(
                "VM \"{name}\" process identity could not be verified"
            ));
        }
    };

    registry.remove(name);
    registry.save(&path).map_err(|error| error.to_string())?;
    Ok(format!(
        "VM \"{name}\" stopped and unregistered ({shutdown_result}).\\n"
    ))
}

/// Request guest shutdown over QMP, wait up to 30 seconds, then fall back to
/// identity-verified process termination if the guest does not exit.
fn stop_vm_process(record: &VmRecord) -> Result<&'static str, String> {
    if let Some(port) = record.qmp_port
        && send_qmp_powerdown(port)
    {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match verify_process_identity(record) {
                "stopped (process ID not found)" => return Ok("graceful QMP shutdown"),
                "running (process identity verified)" => {}
                _ => {
                    return Err("VM process identity changed while waiting for graceful shutdown; refusing forced termination".into());
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    terminate_verified_process(record)?;
    Ok("forced process termination (QMP unavailable or guest did not shut down)")
}

/// Connect only to the loopback QMP endpoint. QEMU's greeting and command
/// responses are newline-delimited JSON objects.
fn send_qmp_powerdown(port: u16) -> bool {
    send_qmp_command(port, "system_powerdown")
}

/// Send a fixed NOVA-selected QMP command and return its JSON response object.
fn send_qmp_command(port: u16, command: &str) -> bool {
    send_qmp_request(port, command).is_some()
}

fn send_qmp_query_status(port: u16) -> Option<String> {
    let response = send_qmp_request(port, "query-status")?;
    qmp_guest_state(&response)
}

fn send_qmp_request(port: u16, command: &str) -> Option<String> {
    let address = format!("127.0.0.1:{port}");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut stream = loop {
        match TcpStream::connect(&address) {
            Ok(stream) => break stream,
            Err(_) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => return None,
        }
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let reader_stream = stream.try_clone().ok()?;
    let mut reader = BufReader::new(reader_stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() || !line.contains("\"QMP\"") {
        return None;
    }

    if writeln!(stream, "{{\"execute\":\"qmp_capabilities\"}}").is_err() {
        return None;
    }
    read_qmp_reply(&mut reader)?;
    if writeln!(stream, "{{\"execute\":\"{command}\"}}").is_err() {
        return None;
    }
    read_qmp_reply(&mut reader)
}

fn read_qmp_reply(reader: &mut BufReader<TcpStream>) -> Option<String> {
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return None;
        }
        if line.contains("\"error\"") {
            return None;
        }
        if line.contains("\"return\"") {
            return Some(line);
        }
    }
}

/// Extract the QMP query-status "status" string from its return object.
fn qmp_guest_state(response: &str) -> Option<String> {
    let (_, value) = response.split_once("\"status\":")?;
    let value = value.trim_start().strip_prefix('"')?;
    let state = value.split('"').next()?;
    match state {
        "running" | "paused" | "prelaunch" | "inmigrate" | "internal-error" | "io-error"
        | "suspended" | "watchdog" | "guest-panicked" | "postmigrate" | "finish-migrate"
        | "restore-vm" | "shutdown" | "colo" => Some(state.to_string()),
        _ => None,
    }
}

fn reserve_qmp_port() -> Result<u16, String> {
    TcpListener::bind(("127.0.0.1", 0))
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .map_err(|error| format!("could not reserve a loopback QMP port: {error}"))
}

fn terminate_verified_process(record: &VmRecord) -> Result<(), String> {
    let pid = Pid::from_u32(record.process_id);
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    let process = system
        .process(pid)
        .ok_or_else(|| format!("VM process {} exited before termination", record.process_id))?;
    let Some(executable) = process.exe() else {
        return Err(
            "operating system did not expose the process executable; refusing to stop it".into(),
        );
    };
    let Some(expected_start_time) = record.process_start_time_unix_secs else {
        return Err("registry record has no process start time; refusing to stop it".into());
    };
    if !process_identity_matches(
        expected_start_time,
        &record.executable,
        process.start_time(),
        executable,
    ) {
        return Err("process identity changed; refusing to stop an unrelated process".into());
    }
    if !process.kill() {
        return Err(format!(
            "operating system refused to terminate VM process {}",
            record.process_id
        ));
    }

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
        if system.process(pid).is_none() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "VM process {} did not exit after termination request",
                record.process_id
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn vm_restart(name: &str) -> Result<String, String> {
    let path = default_registry_path().map_err(|error| error.to_string())?;
    let mut registry = VmRegistry::load(&path).map_err(|error| error.to_string())?;
    let mut record = registry
        .get(name)
        .cloned()
        .ok_or_else(|| format!("VM \"{name}\" is not registered"))?;

    if record.launch_args.is_empty() {
        return Err(format!(
            "VM \"{name}\" has no saved launch arguments; launch it again with --detach before restart"
        ));
    }

    match verify_process_identity(&record) {
        "running (process identity verified)" => {
            stop_vm_process(&record)?;
        }
        "stopped (process ID not found)" => {}
        "stale (process identity does not match; refusing to treat it as this VM)" => {
            return Err(format!(
                "VM \"{name}\" has a stale PID record; refusing to restart it"
            ));
        }
        _ => {
            return Err(format!(
                "VM \"{name}\" process identity could not be verified"
            ));
        }
    }

    if record.qmp_port.is_none() {
        let port = reserve_qmp_port()?;
        record.qmp_port = Some(port);
        record.launch_args.extend([
            "-qmp".into(),
            format!("tcp:127.0.0.1:{port},server=on,wait=off"),
        ]);
    }

    let log_path = vm_log_path(&path, name);
    if let Some(parent) = log_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("could not create VM log directory: {error}"))?;
    }
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|error| format!("could not open VM log {}: {error}", log_path.display()))?;
    let stderr = log.try_clone().map_err(|error| error.to_string())?;
    let mut child = std::process::Command::new(&record.executable)
        .args(&record.launch_args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log))
        .stderr(std::process::Stdio::from(stderr))
        .spawn()
        .map_err(|error| format!("failed to restart QEMU: {error}"))?;
    let process_id = child.id();
    let identity = capture_process_identity(process_id, &record.executable);
    let Some((start_time, executable)) = identity else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("could not verify restarted QEMU process identity; process was stopped".into());
    };
    if !confirm_process_startup(process_id, start_time, &executable) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(
            "restarted QEMU exited or changed identity during startup; process was stopped".into(),
        );
    }

    record.process_id = process_id;
    record.process_start_time_unix_secs = Some(start_time);
    record.executable = executable;
    record.created_at_unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs();
    if let Err(error) = registry.upsert(record) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error.to_string());
    }
    registry.save(&path).map_err(|error| {
        let _ = child.kill();
        let _ = child.wait();
        error.to_string()
    })?;
    Ok(format!(
        "VM \"{name}\" restarted in the background (PID {process_id}).\\n"
    ))
}

fn vm_inspect(name: &str) -> Result<String, String> {
    let path = default_registry_path().map_err(|error| error.to_string())?;
    let registry = VmRegistry::load(&path).map_err(|error| error.to_string())?;
    let record = registry
        .get(name)
        .ok_or_else(|| format!("VM \"{name}\" is not registered"))?;
    Ok(format!(
        "Name: {}\nProcess ID: {}\nQEMU executable: {}\nRegistered at (Unix seconds): {}\nProcess start (Unix seconds): {}\nState: {}\n",
        record.name,
        record.process_id,
        record.executable.display(),
        record.created_at_unix_secs,
        record
            .process_start_time_unix_secs
            .map_or_else(|| "unavailable".to_string(), |value| value.to_string()),
        verify_process_identity(record)
    ))
}

fn qemu_info(executable: &str) -> Result<(), String> {
    let version = std::process::Command::new(executable)
        .arg("--version")
        .output()
        .map_err(|error| format!("failed to run {executable} --version: {error}"))?;
    if !version.status.success() {
        return Err(format!(
            "{executable} --version exited with status {}",
            version.status
        ));
    }

    let version_text = String::from_utf8_lossy(&version.stdout);
    println!("QEMU version: {}", version_text.trim());

    let accelerators = std::process::Command::new(executable)
        .args(["-accel", "help"])
        .output()
        .map_err(|error| format!("failed to query QEMU accelerators: {error}"))?;
    if !accelerators.status.success() {
        let stderr = String::from_utf8_lossy(&accelerators.stderr);
        return Err(format!(
            "QEMU accelerator query failed with status {}: {}",
            accelerators.status,
            stderr.trim()
        ));
    }

    let stdout = String::from_utf8_lossy(&accelerators.stdout);
    let stderr = String::from_utf8_lossy(&accelerators.stderr);
    let details = format!("{stdout}{stderr}");
    if details.trim().is_empty() {
        return Err("QEMU returned an empty accelerator list".into());
    }

    println!("Accelerators compiled into this QEMU binary:");
    print!("{details}");
    println!("Note: compiled-in support does not guarantee host runtime availability.");
    Ok(())
}

/// Start a minimal paused QEMU machine and verify that it remains alive briefly.
/// Success proves the selected accelerator initialized, not that a guest can boot.
fn qemu_check(executable: &str, accelerator: QemuAccelerator) -> Result<(), String> {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let mut child = std::process::Command::new(executable)
        .args([
            "-machine",
            "q35",
            "-accel",
            accelerator.as_str(),
            "-nodefaults",
            "-display",
            "none",
            "-S",
            "-monitor",
            "none",
            "-serial",
            "none",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("failed to start {executable}: {error}"))?;

    // QEMU has no guest to run and is intentionally paused. Its continued
    // presence after startup is the runtime-initialization signal. Avoid QMP
    // here: sending commands to an unread pipe can leave QEMU blocked forever.
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Err(format!(
                    "QEMU exited before accelerator initialization could be confirmed: {status}"
                ));
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(None) => break,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("could not check QEMU process: {error}"));
            }
        }
    }

    child
        .kill()
        .map_err(|error| format!("could not stop QEMU after runtime check: {error}"))?;
    child
        .wait()
        .map_err(|error| format!("could not reap QEMU after runtime check: {error}"))?;

    println!(
        "QEMU remained running for 3 seconds with the {} accelerator.",
        accelerator.as_str()
    );
    Ok(())
}

fn parse_config(content: &str) -> Result<(VmSpec, FileConfig), String> {
    let config: FileConfig =
        toml::from_str(content).map_err(|error| format!("TOML parse error: {error}"))?;

    let spec = VmSpec {
        name: config.name.clone(),
        workload: match &config.workload {
            ConfigWorkload::SystemVm => WorkloadKind::SystemVm,
            ConfigWorkload::WasmApplication => WorkloadKind::WasmApplication,
        },
        memory_mib: config.memory_mib,
        vcpu_count: config.vcpu_count,
    };

    spec.validate().map_err(|error| error.to_string())?;
    parse_accelerator(config.accelerator.as_deref())?;
    Ok((spec, config))
}

fn parse_accelerator(value: Option<&str>) -> Result<QemuAccelerator, String> {
    match value.unwrap_or("tcg") {
        "tcg" => Ok(QemuAccelerator::Tcg),
        "kvm" => Ok(QemuAccelerator::Kvm),
        "whpx" => Ok(QemuAccelerator::Whpx),
        other => Err(format!(
            "unsupported accelerator: {other} (use tcg, kvm, or whpx)"
        )),
    }
}

fn validate_config(path: &str) -> Result<(), String> {
    let content =
        std::fs::read_to_string(path).map_err(|error| format!("cannot read {path}: {error}"))?;
    parse_config(&content).map(|_| ())
}

fn build_launch_plan(path: &str) -> Result<(VmSpec, QemuLaunchPlan), String> {
    let content =
        std::fs::read_to_string(path).map_err(|error| format!("cannot read {path}: {error}"))?;
    let (spec, config) = parse_config(&content)?;
    if spec.workload != WorkloadKind::SystemVm {
        return Err("the QEMU launch command only supports workload = \"system_vm\"".into());
    }

    let executable = config
        .qemu_executable
        .ok_or_else(|| "qemu_executable must be set for launch".to_string())?;
    let disk_image = config
        .disk_image
        .ok_or_else(|| "disk_image must be set for launch".to_string())?;
    let disk_path = Path::new(&disk_image);
    if !disk_path.is_file() {
        return Err(format!("disk image is not a file: {}", disk_path.display()));
    }

    let cdrom_iso = config.cdrom_iso.map(PathBuf::from);
    if let Some(path) = &cdrom_iso
        && !path.is_file()
    {
        return Err(format!("CD-ROM ISO is not a file: {}", path.display()));
    }

    let firmware = config.firmware.map(PathBuf::from);
    if let Some(path) = &firmware
        && !path.is_file()
    {
        return Err(format!("firmware is not a file: {}", path.display()));
    }

    let kernel = config.kernel.map(PathBuf::from);
    if let Some(path) = &kernel
        && !path.is_file()
    {
        return Err(format!("kernel is not a file: {}", path.display()));
    }
    let initrd = config.initrd.map(PathBuf::from);
    if let Some(path) = &initrd
        && !path.is_file()
    {
        return Err(format!("initrd is not a file: {}", path.display()));
    }

    let disk_format = match config.disk_format.as_deref().unwrap_or("qcow2") {
        "qcow2" => QemuDiskFormat::Qcow2,
        "raw" => QemuDiskFormat::Raw,
        other => {
            return Err(format!(
                "unsupported disk_format: {other} (use raw or qcow2)"
            ));
        }
    };
    let boot = QemuBootConfig {
        disk_image: disk_path.to_path_buf(),
        cdrom_iso,
        display: config.display.unwrap_or(false),
        disk_format,
        disk_read_only: config.disk_read_only.unwrap_or(false),
        firmware,
        kernel,
        initrd,
        kernel_cmdline: config.kernel_cmdline,
        machine_type: config.machine_type.unwrap_or_else(|| "q35".into()),
        cpu_model: config.cpu_model,
        accelerator: parse_accelerator(config.accelerator.as_deref())?,
    };
    let plan = QemuLaunchPlan::from_spec_with_boot_config(&spec, executable, &boot)
        .map_err(|error| error.to_string())?;
    Ok((spec, plan))
}

fn launch_config(path: &str, detached: bool) -> Result<Option<std::process::ExitStatus>, String> {
    let (spec, plan) = build_launch_plan(path)?;
    if detached {
        return launch_detached(&spec, &plan).map(|()| None);
    }

    let mut process = QemuProcess::spawn(&plan)
        .map_err(|error| format!("failed to start {}: {error}", plan.executable.display()))?;
    println!(
        "Started QEMU process {} for VM \"{}\".",
        process.id(),
        spec.name
    );
    process
        .wait()
        .map(Some)
        .map_err(|error| format!("failed while waiting for QEMU: {error}"))
}

fn vm_log_path(registry_path: &Path, name: &str) -> PathBuf {
    let safe_name: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    registry_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("logs")
        .join(format!("{safe_name}.log"))
}

fn launch_detached(spec: &VmSpec, plan: &QemuLaunchPlan) -> Result<(), String> {
    let registry_path = default_registry_path().map_err(|error| error.to_string())?;
    let mut registry = VmRegistry::load(&registry_path).map_err(|error| error.to_string())?;

    if let Some(existing) = registry.get(&spec.name) {
        match verify_process_identity(existing) {
            "running (process identity verified)" => {
                return Err(format!(
                    "VM \"{}\" is already running (PID {})",
                    spec.name, existing.process_id
                ));
            }
            "stopped (process ID not found)"
                if launch_record_replacement_allowed(verify_process_identity(existing)) =>
            {
                registry.remove(&spec.name);
            }
            "stale (process identity does not match; refusing to treat it as this VM)" => {
                return Err(format!(
                    "VM \"{}\" has a stale registry record; refusing to replace it because the recorded PID belongs to a different process",
                    spec.name
                ));
            }
            _ => {
                return Err(format!(
                    "VM \"{}\" has an unverified registry record; refusing to replace it",
                    spec.name
                ));
            }
        }
    }

    let expected_executable = std::fs::canonicalize(&plan.executable).map_err(|error| {
        format!(
            "cannot resolve QEMU executable {} to a full path: {error}",
            plan.executable.display()
        )
    })?;
    let qmp_port = reserve_qmp_port()?;
    let mut launch_args = plan.args.clone();
    launch_args.extend([
        "-qmp".into(),
        format!("tcp:127.0.0.1:{qmp_port},server=on,wait=off"),
    ]);
    let qmp_plan = QemuLaunchPlan {
        executable: plan.executable.clone(),
        args: launch_args.clone(),
    };
    let log_path = vm_log_path(&registry_path, &spec.name);
    let mut process = QemuProcess::spawn_detached_with_log(&qmp_plan, &log_path)
        .map_err(|error| format!("failed to start {}: {error}", plan.executable.display()))?;
    let process_id = process.id();

    let identity = capture_process_identity(process_id, &expected_executable);
    let Some((process_start_time_unix_secs, executable)) = identity else {
        let _ = process.terminate();
        return Err(format!(
            "could not verify the identity of newly started QEMU process {process_id}; process was stopped"
        ));
    };
    if !confirm_process_startup(process_id, process_start_time_unix_secs, &executable) {
        let _ = process.terminate();
        return Err(format!(
            "QEMU process {process_id} exited or changed identity during startup; process was stopped"
        ));
    }

    let created_at_unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("system clock is before the Unix epoch: {error}"))?
        .as_secs();
    let record = VmRecord {
        name: spec.name.clone(),
        process_id,
        process_start_time_unix_secs: Some(process_start_time_unix_secs),
        executable,
        qmp_port: Some(qmp_port),
        launch_args,
        created_at_unix_secs,
    };
    if let Err(error) = registry
        .upsert(record)
        .and_then(|()| registry.save(&registry_path))
    {
        let _ = process.terminate();
        return Err(format!(
            "could not persist VM registry at {}: {error}; the new process was stopped",
            registry_path.display()
        ));
    }

    println!(
        "Started VM \"{}\" in the background (PID {}).",
        spec.name, process_id
    );
    println!("Registry: {}", registry_path.display());
    println!("QEMU log: {}", log_path.display());
    Ok(())
}

/// Confirm a newly spawned VM remains alive and retains the same process identity
/// during a short startup window before publishing it to the persistent registry.
fn confirm_process_startup(
    process_id: u32,
    expected_start_time: u64,
    expected_executable: &Path,
) -> bool {
    let mut system = System::new();
    let pid = Pid::from_u32(process_id);
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
        let Some(process) = system.process(pid) else {
            return false;
        };
        let Some(actual_executable) = process.exe() else {
            return false;
        };
        if !process_identity_matches(
            expected_start_time,
            expected_executable,
            process.start_time(),
            actual_executable,
        ) {
            return false;
        }
        if Instant::now() >= deadline {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn capture_process_identity(process_id: u32, expected_executable: &Path) -> Option<(u64, PathBuf)> {
    let mut system = System::new();
    let pid = Pid::from_u32(process_id);
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
        if let Some(process) = system.process(pid)
            && let Some(actual_executable) = process.exe()
        {
            let actual_executable = actual_executable.to_path_buf();
            let start_time = process.start_time();
            if process_identity_matches(
                start_time,
                expected_executable,
                start_time,
                &actual_executable,
            ) {
                return Some((start_time, actual_executable));
            }
            return None;
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const VALID_CONFIG: &str = r#"
name = "nova-demo"
workload = "system_vm"
memory_mib = 2048
vcpu_count = 2
"#;

    #[test]
    fn qmp_powerdown_negotiates_capabilities_before_shutdown() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            writeln!(
                stream,
                "{{\"QMP\":{{\"version\":{{}},\"capabilities\":[]}}}}"
            )
            .unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut command = String::new();
            reader.read_line(&mut command).unwrap();
            assert!(command.contains("qmp_capabilities"));
            writeln!(stream, "{{\"return\":{{}}}}").unwrap();
            command.clear();
            reader.read_line(&mut command).unwrap();
            assert!(command.contains("system_powerdown"));
            writeln!(stream, "{{\"return\":{{}}}}").unwrap();
        });

        assert!(send_qmp_powerdown(port));
        server.join().unwrap();
    }

    #[test]
    fn qmp_pause_and_resume_send_stop_and_cont_commands() {
        for expected in ["stop", "cont"] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let expected_command = expected.to_string();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                writeln!(stream, r#"{{"QMP":{{"version":{{}},"capabilities":[]}}}}"#).unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut command = String::new();
                reader.read_line(&mut command).unwrap();
                assert!(command.contains("qmp_capabilities"));
                writeln!(stream, r#"{{"return":{{}}}}"#).unwrap();
                command.clear();
                reader.read_line(&mut command).unwrap();
                assert!(command.contains(&expected_command));
                writeln!(stream, r#"{{"return":{{}}}}"#).unwrap();
            });

            assert!(send_qmp_command(port, expected));
            server.join().unwrap();
        }
    }

    #[test]
    fn qmp_guest_status_queries_and_reports_running_or_paused_state() {
        for expected in ["running", "paused"] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let expected_state = expected.to_string();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                writeln!(stream, r#"{{"QMP":{{"version":{{}},"capabilities":[]}}}}"#).unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut command = String::new();
                reader.read_line(&mut command).unwrap();
                assert!(command.contains("qmp_capabilities"));
                writeln!(stream, r#"{{"return":{{}}}}"#).unwrap();
                command.clear();
                reader.read_line(&mut command).unwrap();
                assert!(command.contains("query-status"));
                writeln!(
                    stream,
                    r#"{{"return":{{"status":"{}","running":true}}}}"#,
                    expected_state
                )
                .unwrap();
            });
            assert_eq!(send_qmp_query_status(port).as_deref(), Some(expected));
            server.join().unwrap();
        }
    }

    #[test]
    fn qmp_guest_status_rejects_errors_and_unknown_states() {
        assert_eq!(
            qmp_guest_state(r#"{"return":{"status":"running"}}"#).as_deref(),
            Some("running")
        );
        assert_eq!(qmp_guest_state(r#"{"return":{"status":"mystery"}}"#), None);
        assert_eq!(
            qmp_guest_state(r#"{"error":{"class":"CommandNotFound"}}"#),
            None
        );
    }

    #[test]
    fn startup_confirmation_requires_the_same_live_process_identity() {
        let process_id = std::process::id();
        let executable = std::env::current_exe().unwrap();
        let mut system = System::new();
        let pid = Pid::from_u32(process_id);
        system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
        let start_time = system
            .process(pid)
            .expect("test process should be visible")
            .start_time();

        assert!(confirm_process_startup(process_id, start_time, &executable));
        assert!(!confirm_process_startup(
            process_id,
            start_time,
            Path::new("different-executable.exe")
        ));
    }

    #[test]
    fn process_identity_rejects_pid_reuse_and_executable_mismatch() {
        let executable = PathBuf::from("qemu.exe");
        assert!(process_identity_matches(100, &executable, 100, &executable));
        assert!(!process_identity_matches(
            100,
            &executable,
            101,
            &executable
        ));
        assert!(!process_identity_matches(
            100,
            &executable,
            100,
            Path::new("other.exe")
        ));
    }

    #[test]
    fn detached_launch_replaces_only_definitively_stopped_records() {
        assert!(launch_record_replacement_allowed(
            "stopped (process ID not found)"
        ));
        assert!(!launch_record_replacement_allowed(
            "running (process identity verified)"
        ));
        assert!(!launch_record_replacement_allowed(
            "stale (process identity does not match; refusing to treat it as this VM)"
        ));
        assert!(!launch_record_replacement_allowed(
            "unverified (registry record has no process start time)"
        ));
        assert!(!launch_record_replacement_allowed(
            "unverified (operating system did not expose executable path)"
        ));
    }

    #[test]
    fn forget_only_allows_definitively_stopped_processes() {
        assert!(forget_allowed("stopped (process ID not found)"));
        assert!(!forget_allowed("running (process identity verified)"));
        assert!(!forget_allowed(
            "stale (process identity does not match; refusing to treat it as this VM)"
        ));
        assert!(!forget_allowed(
            "unverified (registry record has no process start time)"
        ));
        assert!(!forget_allowed(
            "unverified (operating system did not expose executable path)"
        ));
    }

    #[test]
    fn recovery_report_preserves_running_and_restartable_vm_states() {
        assert_eq!(
            recovery_description("running (process identity verified)", true),
            "running; process identity verified and manageable"
        );
        assert_eq!(
            recovery_description("stopped (process ID not found)", true),
            "stopped; saved launch arguments are available for nova vm restart"
        );
        assert_eq!(
            recovery_description("stopped (process ID not found)", false),
            "stopped; no saved launch arguments, so restart is unavailable"
        );
    }

    #[test]
    fn recovery_report_never_claims_stale_or_unverified_processes_are_managed() {
        assert!(
            recovery_description(
                "stale (process identity does not match; refusing to treat it as this VM)",
                true
            )
            .contains("left untouched")
        );
        assert!(recovery_description("unverified", true).contains("left untouched"));
    }

    #[test]
    fn parses_valid_system_vm_config() {
        let (spec, _) = parse_config(VALID_CONFIG).expect("valid config should parse");
        assert_eq!(spec.name, "nova-demo");
        assert_eq!(spec.workload, WorkloadKind::SystemVm);
        assert_eq!(spec.memory_mib, 2048);
        assert_eq!(spec.vcpu_count, 2);
    }

    #[test]
    fn parses_qemu_boot_settings() {
        let config = format!(
            "{VALID_CONFIG}\nqemu_executable = \"qemu-system-x86_64\"\ndisk_image = \"guest.qcow2\"\ndisk_format = \"qcow2\"\nfirmware = \"OVMF_CODE.fd\"\nmachine_type = \"q35\"\ncpu_model = \"max\"\n"
        );
        let (_, parsed) = parse_config(&config).expect("boot settings should parse");
        assert_eq!(
            parsed.qemu_executable.as_deref(),
            Some("qemu-system-x86_64")
        );
        assert_eq!(parsed.disk_image.as_deref(), Some("guest.qcow2"));
        assert_eq!(parsed.disk_format.as_deref(), Some("qcow2"));
        assert_eq!(parsed.firmware.as_deref(), Some("OVMF_CODE.fd"));
        assert_eq!(parsed.machine_type.as_deref(), Some("q35"));
        assert_eq!(parsed.cpu_model.as_deref(), Some("max"));
    }

    #[test]
    fn parses_installer_iso_and_graphical_display_settings() {
        let config = format!("{VALID_CONFIG}\ncdrom_iso = \"installer.iso\"\ndisplay = true\n");
        let (_, parsed) = parse_config(&config).expect("ISO and display settings should parse");
        assert_eq!(parsed.cdrom_iso.as_deref(), Some("installer.iso"));
        assert_eq!(parsed.display, Some(true));
    }

    #[test]
    fn rejects_unknown_accelerator_during_validation() {
        let config = format!("{VALID_CONFIG}\naccelerator = \"hyperfast\"\n");
        assert!(
            parse_config(&config)
                .unwrap_err()
                .contains("unsupported accelerator")
        );
    }

    #[test]
    fn defaults_accelerator_to_tcg() {
        let (_, parsed) = parse_config(VALID_CONFIG).unwrap();
        assert_eq!(
            parse_accelerator(parsed.accelerator.as_deref()).unwrap(),
            QemuAccelerator::Tcg
        );
    }

    #[test]
    fn parses_wasm_application_config() {
        let config = VALID_CONFIG.replace("system_vm", "wasm_application");
        let (spec, _) = parse_config(&config).expect("valid WASM config should parse");
        assert_eq!(spec.workload, WorkloadKind::WasmApplication);
    }

    #[test]
    fn rejects_unknown_fields() {
        let config = format!("{VALID_CONFIG}\nunknown_option = true\n");
        assert!(
            parse_config(&config)
                .unwrap_err()
                .contains("TOML parse error")
        );
    }

    #[test]
    fn rejects_invalid_resource_limits() {
        let config = VALID_CONFIG.replace("memory_mib = 2048", "memory_mib = 64");
        assert!(
            parse_config(&config)
                .unwrap_err()
                .contains("outside 128..=1048576 MiB")
        );
    }

    #[test]
    fn rejects_unknown_workload() {
        let config = VALID_CONFIG.replace("system_vm", "container");
        assert!(parse_config(&config).is_err());
    }
}
