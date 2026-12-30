# Architecture decisions

## ADR-001: Two workload planes

NOVA exposes two workload types through one control plane:

- **System VM:** boots a complete guest OS. Initial implementation delegates device models and CPU execution to QEMU. Acceleration is selected by a host adapter: KVM (Linux), WHPX (Windows), Hypervisor.framework (macOS). Software translation/emulation is a fallback where feasible.
- **WASM application:** runs portable WebAssembly modules using Wasmtime and explicitly granted WASI capabilities.

These are separate execution models. WASM is not a substitute for a complete OS VM.

## ADR-002: Rust control plane

Rust owns configuration validation, lifecycle orchestration, capability discovery, policy enforcement, and the CLI/service API. Engine-specific details stay behind traits so the control plane does not depend on one host hypervisor.

## ADR-003: Android is staged separately

Android is a supported product target, but not assumed to expose KVM or a desktop hypervisor interface to third-party applications. First deliver an Android management client and investigate a software-emulation host path. Native accelerated system-VM support is conditional on device/kernel/vendor capabilities.

## ADR-004: CPU architecture

Cross-platform does not automatically mean cross-ISA. An ARM64 host may run ARM64 guests efficiently, while x86_64 guests may require emulation. The product must expose supported host/guest architecture combinations rather than promise universal compatibility.

## Initial milestones

1. Compile/test shared model and CLI on Windows, Linux, macOS.
2. Add a real TOML parser and schema/versioned config.
3. Integrate Wasmtime with explicit WASI permissions and resource limits.
4. Add QEMU process adapter and host capability detection.
5. Add VM lifecycle, disk/network configuration and safe process supervision.
6. Add desktop UI and Android management client.
7. Add snapshots, guest agent, device support, signing and security tests.
