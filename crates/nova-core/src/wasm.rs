//! Sandboxed WebAssembly application execution using Wasmtime and WASI Preview 1.
//!
//! The initial runtime deliberately grants no filesystem preopens, environment
//! variables, or network access. Standard input/output/error are inherited.

use std::path::Path;
use wasmtime::{Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder};
use wasmtime_wasi::WasiCtxBuilder;
use wasmtime_wasi::p1::{self, WasiP1Ctx};

/// Resource ceilings applied to each WebAssembly application invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WasmRunLimits {
    /// Maximum WebAssembly instructions executed by the guest.
    pub fuel: u64,
    /// Maximum size, in bytes, of each guest linear memory.
    pub memory_bytes: usize,
}

impl Default for WasmRunLimits {
    fn default() -> Self {
        Self {
            fuel: 100_000_000,
            memory_bytes: 256 * 1024 * 1024,
        }
    }
}

struct ApplicationState {
    wasi: WasiP1Ctx,
    limits: StoreLimits,
}

/// Execute a WASI Preview 1 command module with conservative default limits.
/// No host directories, environment variables, or network sockets are granted.
pub fn run_wasi_preview1(module_path: &Path, args: &[String]) -> Result<(), String> {
    run_wasi_preview1_with_limits(module_path, args, WasmRunLimits::default())
}

/// Execute a WASI Preview 1 command module with caller-supplied resource limits.
pub fn run_wasi_preview1_with_limits(
    module_path: &Path,
    args: &[String],
    run_limits: WasmRunLimits,
) -> Result<(), String> {
    if !module_path.is_file() {
        return Err(format!(
            "WebAssembly module is not a file: {}",
            module_path.display()
        ));
    }
    if run_limits.fuel == 0 || run_limits.memory_bytes == 0 {
        return Err("WASM fuel and memory limits must be greater than zero".into());
    }

    let mut config = Config::new();
    config.consume_fuel(true);
    let engine =
        Engine::new(&config).map_err(|error| format!("could not initialize Wasmtime: {error}"))?;
    let module = Module::from_file(&engine, module_path)
        .map_err(|error| format!("could not compile WebAssembly module: {error}"))?;

    let mut linker: Linker<ApplicationState> = Linker::new(&engine);
    p1::add_to_linker_sync(&mut linker, |state| &mut state.wasi)
        .map_err(|error| format!("could not configure WASI imports: {error}"))?;

    let mut command_args = Vec::with_capacity(args.len() + 1);
    command_args.push(module_path.display().to_string());
    command_args.extend(args.iter().cloned());
    let wasi = WasiCtxBuilder::new()
        .inherit_stdio()
        .args(&command_args)
        .build_p1();
    let limits = StoreLimitsBuilder::new()
        .memory_size(run_limits.memory_bytes)
        .instances(1)
        .tables(4)
        .memories(4)
        .table_elements(10_000)
        .build();
    let mut store = Store::new(&engine, ApplicationState { wasi, limits });
    store.limiter(|state| &mut state.limits);
    store
        .set_fuel(run_limits.fuel)
        .map_err(|error| format!("could not apply WASM fuel limit: {error}"))?;

    let instance = linker
        .instantiate(&mut store, &module)
        .map_err(|error| format!("could not start WASM application: {error}"))?;
    let start = instance
        .get_typed_func::<(), ()>(&mut store, "_start")
        .map_err(|error| {
            format!("WASI command module does not export a compatible _start: {error}")
        })?;
    start
        .call(&mut store, ())
        .map_err(|error| format!("WASM application failed: {error}"))
}
