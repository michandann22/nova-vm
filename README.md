# NOVA VM

A cross-platform hybrid virtualization platform: full-system virtual machines plus a sandboxed application runtime.

> Status: architecture scaffold / early implementation. This repository does **not** yet boot guest operating systems.

## Product direction

- **System VM:** QEMU-backed full-system virtualization, using host acceleration where supported.
- **Application runtime:** Wasmtime-backed WebAssembly/WASI workloads.
- **Control plane:** Rust library and CLI with a backend-neutral VM model.
- **Platforms:** Windows and Linux desktop hosts, plus a dedicated Android version of NOVA VM. Android is a first-class product target with its own app and integration path.
- **Builds:** GitHub Actions CI targets Windows and Linux.

## Capability detection

Run `nova host` to display the detected host OS, CPU architecture, and the initial acceleration probe.

- **Windows:** checks whether the Windows Hypervisor Platform optional feature is enabled.
- **Linux:** checks whether `/dev/kvm` can be opened by the current process.
- **Android:** reports that device-specific hypervisor probing is not yet implemented; it does not assume desktop KVM availability.

A positive probe is not a guarantee that a VM can boot. NOVA VM still needs to validate the KVM API or initialize WHPX, then integrate a VM execution backend and its device models. The current probe is deliberately read-only and does not change host settings.

## Repository layout

```text
crates/
  nova-core/       Shared VM model and host capability probes
  nova-cli/        Initial command-line interface
.github/workflows/
  ci.yml           Windows/Linux build and test
```

## Build locally

Install stable Rust using <https://rustup.rs/>.

```bash
cargo fmt --all --check
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo build --workspace --release
cargo run -p nova-cli -- info
cargo run -p nova-cli -- host
cargo run -p nova-cli -- validate examples/minimal-vm.toml
```

## Roadmap

1. **Foundation:** shared model, config validation, CLI, Windows/Linux CI.
2. **Host identity and capability detection:** identify Windows, Linux, and Android; report conservative WHPX/KVM probe results.
3. **Application runtime:** integrate Wasmtime and WASI permissions.
4. **System VM adapter:** integrate QEMU, validate KVM/WHPX initialization, expose usable capabilities.
5. **Devices and lifecycle:** disk, network, display, snapshots, guest agent.
6. **Desktop UI:** Tauri frontend over a local authenticated service.
7. **Android version:** build a dedicated Android app and management experience; evaluate on-device application workloads, NDK-compatible emulation, remote VM management, and device/kernel restrictions.
8. **Hardening:** threat model, sandbox boundaries, fuzzing, signing, reproducible releases.

## Security

Do not run guest workloads with elevated privileges by default. Treat VM images and guest configuration as untrusted input. Add explicit resource limits, file access policy, network policy, and signed release artifacts before production use.

## License

No license has been selected yet. Until one is chosen and added, the repository's contents are not granted an open-source license.
