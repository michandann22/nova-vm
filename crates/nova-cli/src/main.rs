use nova_core::{VmSpec, WorkloadKind, detect_host_info, probe_hardware_acceleration};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    name: String,
    workload: ConfigWorkload,
    memory_mib: u32,
    vcpu_count: u16,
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
            println!("Details: {}", acceleration.details);
            println!("System VM execution: not available until a backend is integrated");
            println!("WASM execution: not available until the runtime is integrated");
        }
        Some("info") => {
            println!("NOVA VM {}", env!("CARGO_PKG_VERSION"));
            println!("Hybrid virtualization foundation");
            println!("System VM: planned QEMU adapter");
            println!("Application runtime: planned Wasmtime adapter");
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
        _ => {
            println!("NOVA VM — hybrid virtualization platform");
            println!("Commands:");
            println!("  nova info");
            println!("  nova host");
            println!("  nova validate <config.toml>");
        }
    }
}

fn parse_config(content: &str) -> Result<VmSpec, String> {
    let config: FileConfig =
        toml::from_str(content).map_err(|error| format!("TOML parse error: {error}"))?;

    let spec = VmSpec {
        name: config.name,
        workload: config.workload.into(),
        memory_mib: config.memory_mib,
        vcpu_count: config.vcpu_count,
    };

    spec.validate().map_err(|error| error.to_string())?;
    Ok(spec)
}

fn validate_config(path: &str) -> Result<(), String> {
    let content =
        std::fs::read_to_string(path).map_err(|error| format!("cannot read {path}: {error}"))?;
    parse_config(&content).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_CONFIG: &str = r#"
name = "nova-demo"
workload = "system_vm"
memory_mib = 2048
vcpu_count = 2
"#;

    #[test]
    fn parses_valid_system_vm_config() {
        let spec = parse_config(VALID_CONFIG).expect("valid config should parse");
        assert_eq!(spec.name, "nova-demo");
        assert_eq!(spec.workload, WorkloadKind::SystemVm);
        assert_eq!(spec.memory_mib, 2048);
        assert_eq!(spec.vcpu_count, 2);
    }

    #[test]
    fn parses_wasm_application_config() {
        let config = VALID_CONFIG.replace("system_vm", "wasm_application");
        let spec = parse_config(&config).expect("valid WASM config should parse");
        assert_eq!(spec.workload, WorkloadKind::WasmApplication);
    }

    #[test]
    fn rejects_unknown_fields() {
        let config = format!("{VALID_CONFIG}\\nunknown_option = true\\n");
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
