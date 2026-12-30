# NOVA VM

A cross-platform hybrid virtualization platform: full-system virtual machines plus a sandboxed application runtime.

> Status: early implementation. NOVA VM builds QEMU guest launch plans, exposes a CLI launch command, and has a real Linux guest boot smoke test in CI. QEMU acceleration selection is configurable; host-specific accelerated boot validation remains in progress.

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

The host report also recommends a QEMU accelerator: KVM or WHPX when the corresponding host interface is accessible, otherwise TCG software emulation. This is a conservative recommendation, not a forced launch-time override; an explicit `accelerator` value in a VM config remains authoritative.

A positive host probe is not a guarantee that a VM can boot. Use
`nova qemu-info <qemu_executable>` to inspect the QEMU version and the
accelerators compiled into that particular QEMU binary. This is a separate
check from host availability: a backend can be compiled into QEMU but still
be unusable on the current host. Actual KVM API validation and WHPX runtime
initialization remain subsequent backend-validation work. The host probe is
deliberately read-only and does not change host settings.

## QEMU guest launch

The CLI accepts QEMU executable, disk image, disk format, optional firmware, and machine type settings in a VM TOML file.

```toml
name = "nova-demo"
workload = "system_vm"
memory_mib = 2048
vcpu_count = 2
qemu_executable = "qemu-system-x86_64"
disk_image = "images/nova-demo.qcow2"
disk_format = "qcow2"
# Optional UEFI firmware image:
# firmware = "firmware/OVMF_CODE.fd"
machine_type = "q35"
# QEMU accelerator: tcg (software emulation), kvm (Linux), or whpx (Windows).
# Defaults to tcg unless explicitly selected.
# accelerator = "tcg"
# Optional QEMU CPU model (for example, "max" under TCG):
# cpu_model = "max"
# Optional direct Linux kernel boot (use a matching kernel and initrd):
# kernel = "boot/vmlinuz"
# initrd = "boot/initramfs.cpio.gz"
# kernel_cmdline = "console=ttyS0 rdinit=/init"
```

The optional `accelerator` setting selects QEMU's `tcg`, `kvm`, or `whpx`
backend and is passed explicitly with `-accel`; it defaults to `tcg`.
Selecting `kvm` or `whpx` does not prove the host backend can initialize;
QEMU reports an error if the requested accelerator is unavailable. When
`cpu_model` is supplied, NOVA passes it to QEMU with `-cpu`. Choose a
model supported by the selected QEMU accelerator; `max` is useful for a
feature-rich TCG test guest. When `kernel` is supplied, NOVA passes it to QEMU with `-kernel`; optional
`initrd` and `kernel_cmdline` values become `-initrd` and `-append`.
An initrd or kernel command line requires a kernel. This direct-boot path is
useful for controlled Linux boot tests and does not replace firmware-based
booting from a provisioned guest disk.

Validate the configuration:

```bash
nova validate examples/minimal-vm.toml
```

Launch the configured guest:

```bash
nova launch examples/minimal-vm.toml
```

The disk image and optional firmware file must already exist. QEMU must be installed and discoverable at the configured executable path or through `PATH`. The launch command attaches the disk as a virtio drive, uses serial stdio, and waits for the QEMU process to exit. It does not download guest images or firmware, create disks, configure networking, or guarantee that the selected firmware and machine type can boot the guest. Do not use untrusted disk images without an appropriate isolation and security policy.


## Dedicated hardware-acceleration CI runners

GitHub-hosted runners may not expose nested virtualization, so the ordinary
Linux smoke test deliberately skips KVM when `/dev/kvm` is unavailable.
WHPX likewise requires a Windows host with the Windows Hypervisor Platform
feature enabled and a QEMU build compiled with WHPX support. The dedicated
runtime jobs below run only when explicitly enabled and are intended for
appropriately configured self-hosted machines.

To enable them, configure repository Actions variables:

- `NOVA_KVM_RUNNER_ENABLED=true` for a self-hosted Linux runner labelled
  `self-hosted`, `linux`, and `kvm`. The runner must expose a readable and
  writable `/dev/kvm`, and have a QEMU x86_64 build with KVM support on PATH.
- `NOVA_WHPX_RUNNER_ENABLED=true` for a self-hosted Windows runner labelled
  `self-hosted`, `windows`, and `whpx`. Enable Windows Hypervisor Platform,
  reboot the host, and put a QEMU x86_64 build with WHPX support on PATH.

Both jobs fail if the required host interface or QEMU backend cannot actually
initialize. They do not silently convert a failed runtime check into a skip.
The existing GitHub-hosted jobs continue to test portable TCG and Linux guest
boot independently.

## Repository layout

```text
crates/
  nova-core/       Shared VM model, host probes, QEMU launch planning
  nova-cli/        CLI for validation, QEMU diagnostics, and guest launch
examples/
  minimal-vm.toml  Example system VM configuration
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
cargo run -p nova-cli -- qemu-info qemu-system-x86_64
cargo run -p nova-cli -- qemu-check qemu-system-x86_64 tcg
cargo run -p nova-cli -- validate examples/minimal-vm.toml
```

## Roadmap

1. **Foundation:** shared model, config validation, CLI, Windows/Linux CI.
2. **Host identity and capability detection:** identify Windows, Linux, and Android; report conservative WHPX/KVM probe results.
3. **QEMU guest launch path:** configure disk and firmware, build safe arguments, and supervise the QEMU process.
4. **Backend validation:** validate KVM API or initialize WHPX, then test actual guest boot on supported CI or dedicated hosts.
5. **Application runtime:** integrate Wasmtime and WASI permissions.
6. **Devices and lifecycle:** network, display, snapshots, guest agent, and stronger process management.
7. **Desktop UI:** Tauri frontend over a local authenticated service.
8. **Android version:** build a dedicated Android app and management experience; evaluate on-device application workloads, NDK-compatible emulation, remote VM management, and device/kernel restrictions.
9. **Hardening:** threat model, sandbox boundaries, fuzzing, signing, reproducible releases.

## Security

Do not run guest workloads with elevated privileges by default. Treat VM images and guest configuration as untrusted input. Add explicit resource limits, file access policy, network policy, and signed release artifacts before production use.

## License

No license has been selected yet. Until one is chosen and added, the repository's contents are not granted an open-source license.
