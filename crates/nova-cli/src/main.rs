use nova_core::{VmSpec, WorkloadKind};

fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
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
            println!("  nova validate <config.toml>");
        }
    }
}

fn validate_config(path: &str) -> Result<(), String> {
    let content = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;

    // Minimal starter parser for a deliberately tiny TOML subset.
    // Replace with a maintained TOML parser before accepting untrusted configs.
    let get = |key: &str| -> Result<String, String> {
        content
            .lines()
            .map(str::trim)
            .find_map(|line| line.strip_prefix(&format!("{key} = ")))
            .map(|v| v.trim_matches('"').to_string())
            .ok_or_else(|| format!("missing field: {key}"))
    };

    let name = get("name")?;
    let memory_mib = get("memory_mib")?
        .parse::<u32>()
        .map_err(|e| e.to_string())?;
    let vcpu_count = get("vcpu_count")?
        .parse::<u16>()
        .map_err(|e| e.to_string())?;
    let workload = match get("workload")?.as_str() {
        "system_vm" => WorkloadKind::SystemVm,
        "wasm_application" => WorkloadKind::WasmApplication,
        other => return Err(format!("unknown workload: {other}")),
    };

    VmSpec {
        name,
        workload,
        memory_mib,
        vcpu_count,
    }
    .validate()
    .map_err(|e| e.to_string())
}
