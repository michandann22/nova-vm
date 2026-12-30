# NOVA VM

A cross-platform hybrid virtualization platform: full-system virtual machines plus a sandboxed application runtime.

> Status: architecture scaffold / Phase 0. This repository does **not** yet boot guest operating systems. The first milestone is a buildable Rust workspace and a stable control-plane model.

## Product direction

- **System VM:** QEMU-backed full-system virtualization, using host acceleration where supported.
- **Application runtime:** Wasmtime-backed WebAssembly/WASI workloads.
- **Control plane:** Rust library and CLI with a backend-neutral VM model.
- **Platforms:** Windows, Linux, and macOS desktop hosts, plus a dedicated Android version of NOVA VM. Android is a first-class product target with its own app and integration path, not an afterthought.
- **Builds:** independent GitHub Actions workflows: Windows/Linux in the main CI pipeline and macOS in its own workflow.

## Reality of cross-platform support

A single binary cannot provide identical hardware virtualization on every host. KVM, WHPX, and Apple's Hypervisor.framework have different APIs, permissions, CPU-architecture constraints, and device support. Android generally cannot expose a desktop-equivalent hypervisor API to ordinary apps. The initial Android milestone should be a management client and/or software-emulation prototype, not a promise of accelerated full-system virtualization.

## Repository layout

```text
crates/
  nova-core/       Shared VM and capability model
  nova-cli/        Initial command-line interface
docs/
  architecture.md  Architecture decisions and milestones
.github/workflows/
  ci.yml           Windows/Linux build and test
  macos.yml        Independent macOS build and test
```

## Build locally

Install stable Rust using <https://rustup.rs/>. Windows-first setup and WHPX preparation are documented in [docs/windows-development.md](docs/windows-development.md).

```bash
cargo fmt --all --check
cargo test --workspace
cargo build --workspace --release
cargo run -p nova-cli -- info
cargo run -p nova-cli -- validate examples/minimal-vm.toml
```

## Roadmap

1. **Foundation:** shared model, config validation, CLI, CI.
2. **Application runtime:** integrate Wasmtime and WASI permissions.
3. **System VM adapter:** launch/manage QEMU, detect KVM/WHPX/HVF, expose capabilities.
4. **Devices and lifecycle:** disk, network, display, snapshots, guest agent.
5. **Desktop UI:** Tauri frontend over a local authenticated service.
6. **Android version:** build a dedicated Android app and management experience; evaluate on-device application workloads, NDK-compatible emulation, remote VM management, and device/kernel restrictions. Define clearly which features run locally and which connect to a VM host.
7. **Hardening:** threat model, sandbox boundaries, fuzzing, signing, reproducible releases.

## Security

Do not run guest workloads with elevated privileges by default. Treat VM images and guest configuration as untrusted input. Add explicit resource limits, file access policy, network policy, and signed release artifacts before production use.

## License

No license has been selected yet. Until one is chosen and added, the repository's contents are not granted an open-source license.
