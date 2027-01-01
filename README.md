# NOVA VM

A cross-platform hybrid virtualization platform: full-system virtual machines plus a sandboxed application runtime.

> Status: early implementation. Current development is focused on Windows and Android. Windows Rust CI and a real WHPX runtime initialization check are passing. Linux host builds and KVM validation are paused; existing Linux-related code is retained for possible later resumption.

## Product direction

- **System VM:** QEMU-backed full-system virtualization, using host acceleration where supported.
- **Application runtime:** Wasmtime-backed WebAssembly/WASI workloads.
- **Control plane:** Rust library and CLI with a backend-neutral VM model.
- **Platforms:** Windows desktop and a dedicated Android version of NOVA VM are the active targets. Android is a first-class product target with its own app and integration path. Linux host support is paused and may be reconsidered after Windows and Android are completed; macOS is not in the active scope.
- **Builds:** GitHub Actions CI currently targets Windows. Android CI will be added as the Android implementation is established.

## Capability detection

Run \`nova host\` to display the detected host OS, CPU architecture, and the initial acceleration probe.

- **Windows:** checks whether the Windows Hypervisor Platform optional feature is enabled.
- **Linux:** checks whether \`/dev/kvm\` can be opened by the current process.
- **Android:** reports that device-specific hypervisor probing is not yet implemented; it does not assume desktop KVM availability.

The host report also recommends a QEMU accelerator: KVM or WHPX when the corresponding host interface is accessible, otherwise TCG software emulation. This is a conservative recommendation, not a forced launch-time override; an explicit \`accelerator\` value in a VM config remains authoritative.

A positive host probe is not a guarantee that a VM can boot. Use
\`nova qemu-info <qemu_executable>\` to inspect the QEMU version and the
accelerators compiled into that particular QEMU binary. This is a separate
check from host availability: a backend can be compiled into QEMU but still
be unusable on the current host. Actual KVM API validation and WHPX runtime
initialization remain subsequent backend-validation work. The host probe is
deliberately read-only and does not change host settings.

## QEMU guest launch

The CLI accepts QEMU executable, disk image, disk format, optional firmware, and machine type settings in a VM TOML file.

\`\`\`toml
name = "nova-demo"
workload = "system_vm"
memory_mib = 2048
vcpu_count = 2
qemu_executable = "qemu-system-x86_64"
disk_image = "images/nova-demo.qcow2"
disk_format = "qcow2"
# Optional installer/live ISO (attached read-only; boots from CD-ROM first):
# cdrom_iso = "images/installer.iso"
# Open QEMU's graphical display window (defaults to false in CLI configs):
# display = true
# Optional UEFI firmware image:
# firmware = "firmware/OVMF_CODE.fd"
# Mount the guest disk read-only to protect its contents:
# disk_read_only = true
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
\`\`\`

The optional \`accelerator\` setting selects QEMU's \`tcg\`, \`kvm\`, or \`whpx\`
backend and is passed explicitly with \`-accel\`; it defaults to \`tcg\`.
Set \`disk_read_only = true\` to ask QEMU to mount the configured guest disk
read-only. This is useful for inspection or recovery work where NOVA should
not write guest disk changes; it does not make the guest or other host resources
read-only, and the guest may not boot if it requires disk writes.

Selecting \`kvm\` or \`whpx\` does not prove the host backend can initialize;
QEMU reports an error if the requested accelerator is unavailable. When
\`cpu_model\` is supplied, NOVA passes it to QEMU with \`-cpu\`. Choose a
model supported by the selected QEMU accelerator; \`max\` is useful for a
feature-rich TCG test guest. When \`kernel\` is supplied, NOVA passes it to QEMU with \`-kernel\`; optional
\`initrd\` and \`kernel_cmdline\` values become \`-initrd\` and \`-append\`.
An initrd or kernel command line requires a kernel. This direct-boot path is
useful for controlled Linux boot tests and does not replace firmware-based
booting from a provisioned guest disk.

Validate the configuration:

\`\`\`bash
nova validate examples/minimal-vm.toml
\`\`\`

Launch the configured guest:

\`\`\`bash
nova launch examples/minimal-vm.toml
\`\`\`

The disk image and optional firmware file must already exist. QEMU must be installed and discoverable at the configured executable path or through \`PATH\`. The launch command attaches the disk as a virtio drive, uses serial stdio, and waits for the QEMU process to exit. It does not download guest images or firmware, create disks, configure networking, or guarantee that the selected firmware and machine type can boot the guest. Do not use untrusted disk images without an appropriate isolation and security policy.

For a VM that should remain running after the CLI exits, launch it detached:

\`\`\`bash
nova launch --detach examples/minimal-vm.toml
nova vm list
nova vm status nova-demo
nova vm inspect nova-demo
\`\`\`

NOVA stores the QEMU executable, exact launch arguments, process ID, process start time, and a loopback-only QMP control port in the per-user registry. Registry updates are staged in uniquely created files, flushed before publication, and atomically renamed into place to avoid partial-file writes and temporary-file collisions between concurrent NOVA processes. The CLI can therefore rediscover and manage a still-running VM after the CLI itself is closed or restarted. A detached launch refuses to overwrite a running, stale, or unverified record; it replaces only a record whose process is definitively absent, preserving ambiguous records for manual inspection. Stop a detached VM with:

\`\`\`bash
nova vm stop nova-demo
\`\`\`

NOVA first sends QMP \`system_powerdown\` so the guest operating system can shut down normally. It waits up to 30 seconds for the verified QEMU process to exit; if QMP is unavailable or the guest does not exit in time, NOVA falls back to terminating only the process whose PID, start time, and executable identity still match the registry. The QMP control socket is bound to localhost and is not exposed on the network. Restart uses the same graceful-stop path before launching the VM again.

Pause or resume a detached VM without stopping its QEMU process:

\`\`\`bash
nova vm pause nova-demo
nova vm resume nova-demo
\`\`\`

These commands use QMP's \`stop\` and \`cont\` operations. They first verify the
registered process identity and require the VM's loopback QMP endpoint. Pausing
suspends guest CPU execution but does not save a snapshot or guarantee that
guest memory survives a host reboot; resuming continues the existing QEMU
process.

Inspect QEMU's live guest execution state independently of the host process
state:

\`\`\`bash
nova vm guest-status nova-demo
\`\`\`

This read-only command queries QMP \`query-status\` and reports the guest state
(for example, \`running\` or \`paused\`). It requires a verified QEMU process
identity and the VM's loopback QMP endpoint. The existing \`nova vm status\`
command continues to report host-process identity and liveness.

To check the registry after a NOVA or host restart, run:

\`\`\`bash
nova vm recover
\`\`\`

Recovery verifies each saved process identity and reports running, stopped, stale, or unverified entries without terminating processes or deleting records. If the host rebooted, the old QEMU process is no longer running; a stopped entry with saved launch arguments can be explicitly started again with \`nova vm restart <name>\`. NOVA does not automatically boot VMs at login or claim to restore their in-memory state after a host reboot. A definitively stopped VM can be removed from the registry with \`nova vm forget <name>\`; this only removes metadata and never deletes guest disks. NOVA refuses to forget a running, stale, or unverified process record so a PID-reuse or identity ambiguity cannot silently discard a potentially live VM record. Guest data persisted to the configured virtual disk remains available subject to the guest OS and filesystem's own recovery behavior.

## WebAssembly application runtime

Run a WASI Preview 1 command module directly:

\`\`\`bash
nova run-wasm examples/hello.wasm
\`\`\`

The initial Wasmtime integration executes core WebAssembly modules that export
\`_start\`. It inherits standard input/output/error, but does not expose host
filesystem directories, environment variables, or network sockets. Each run
has a default 100-million-instruction fuel budget and a 256 MiB limit on each
guest linear memory. This is the first application-runtime slice; WASI Preview 2
components, configurable permission grants, and persistent application
management are subsequent work. Wasmtime 52 requires Rust 1.98 or newer.

## Windows desktop application

NOVA includes a native Windows desktop manager built with Rust and eframe. It connects to the local \`nova-cli.exe\` (looked up beside the desktop executable first, then through \`PATH\`) and provides:

- A live view of registered VMs and verified host-process identity.
- Automatic registry refresh and host capability/acceleration diagnostics.
- Pause, resume, restart, stop, inspect and guest-status actions.
- A VM configuration wizard for name, memory, vCPU count, QEMU executable, guest disk image, disk format, and TCG/WHPX selection.
- A disk-image creator that invokes the configured \`qemu-img\` executable to create new \`qcow2\` or \`raw\` images with a validated virtual size.
- QEMU setup tools that search common Windows installation locations and \`PATH\` for \`qemu-system-x86_64.exe\` and \`qemu-img.exe\`, verify both by running their version commands, and save selected executable paths in the per-user NOVA application-data directory.
- A WHPX readiness action that combines the host capability report with a real QEMU WHPX accelerator initialization check. It reports failures without enabling Windows features or modifying system settings.
- Advanced boot options for optional UEFI firmware, QEMU CPU model, and read-only guest-disk attachment.
- Exclusive configuration-file creation (existing files are never overwritten), followed by CLI validation. Firmware paths are checked by the CLI validator before launch.
- Detached VM launch and registry recovery.

The disk-image creator refuses to run when the target path already exists and passes arguments directly to \`qemu-img\` without shell interpolation. QEMU discovery checks common Windows install folders, the desktop executable directory, and \`PATH\`; custom executable paths can still be entered manually. Use **Verify tools** to run the version checks, **Save paths** to persist the selected executables, and **Test WHPX** to attempt actual accelerator initialization. The WHPX action is diagnostic only: it does not enable the Windows Hypervisor Platform optional feature or alter host settings. QEMU must be installed; NOVA does not download QEMU or provision guest operating systems. Do not modify a disk image while a VM or another process is using it. Build the desktop app with \`cargo build -p nova-desktop --release\`. CI publishes separate CLI and desktop build artifacts and assembles a Windows x64 setup installer from those tested binaries. QEMU remains a separately installed prerequisite—the installer does not download QEMU, firmware, or guest operating systems.

## Windows installer

The Windows x64 installer is built in CI after the Rust tests and release build
succeed. Download the \`nova-vm-windows-installer\` artifact from a successful
GitHub Actions run and launch the included
\`nova-vm-setup-<version>-windows-x64.exe\`.

The installer is per-user and does not require administrator privileges. It
installs both \`nova-desktop.exe\` and \`nova-cli.exe\` into the user's local
programs directory, creates a Start Menu shortcut, optionally creates a desktop
shortcut, and offers to launch NOVA VM when setup finishes. The CLI is installed
beside the desktop application so its built-in executable discovery works.
Uninstalling NOVA VM removes the installed application and shortcuts; it does
not delete VM registry data, guest disk images, firmware, or QEMU installations.

QEMU is not bundled. Install a Windows QEMU build separately, then use the
desktop application's **QEMU setup and readiness** section to discover or
select \`qemu-system-x86_64.exe\` and \`qemu-img.exe\`, verify them, and save
their paths. The installer is unsigned at this stage, so Windows may display
the standard publisher verification warning. Production distribution still
needs a trusted code-signing identity and signed release artifacts.

## Windows hardware-acceleration CI

The Windows WHPX runtime job runs on the dedicated self-hosted Windows runner
when the repository Actions variable \`NOVA_WHPX_RUNNER_ENABLED=true\` is set.
The runner must have Windows Hypervisor Platform enabled and a QEMU x86_64
build with WHPX support on PATH.

Linux host builds, Linux guest smoke tests, and KVM runtime validation are
currently paused while Windows and Android are prioritized. Linux-related
source code and accelerator support are retained; pausing Linux CI does not
remove that code. Linux support can be revisited after the active platforms
are completed.

## Repository layout

\`\`\`text
crates/
  nova-core/       Shared VM model, host probes, QEMU launch planning
  nova-cli/        CLI for validation, QEMU diagnostics, and guest launch
examples/
  minimal-vm.toml  Example system VM configuration
.github/workflows/
  ci.yml           Windows build and WHPX runtime validation
\`\`\`

## Build locally

Install stable Rust using <https://rustup.rs/>.

\`\`\`bash
cargo fmt --all --check
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo build --workspace --release
cargo run -p nova-cli -- info
cargo run -p nova-cli -- host
cargo run -p nova-cli -- qemu-info qemu-system-x86_64
cargo run -p nova-cli -- qemu-check qemu-system-x86_64 tcg
cargo run -p nova-cli -- validate examples/minimal-vm.toml
\`\`\`

## Roadmap

1. **Windows foundation and runtime:** complete Windows host detection, QEMU integration, WHPX validation, guest lifecycle, and reliable Windows builds.
2. **Shared application runtime:** integrate Wasmtime and WASI permissions in the shared core.
3. **Windows product experience:** deliver the desktop UI, VM management, devices, networking, snapshots, and lifecycle controls.
4. **Android foundation:** establish the Android app, Rust/NDK build path, and device capability detection.
5. **Android virtualization strategy:** implement supported on-device workloads and remote VM management where device/kernel restrictions prevent local virtualization.
6. **Android product completion:** deliver the Android management experience, testing, packaging, and release pipeline.
7. **Hardening:** threat model, sandbox boundaries, fuzzing, signing, and reproducible releases.
8. **Linux (paused):** revisit Linux host builds, KVM validation, and Linux-specific product work after Windows and Android are completed.

## Security

Do not run guest workloads with elevated privileges by default. Treat VM images and guest configuration as untrusted input. Add explicit resource limits, file access policy, network policy, and signed release artifacts before production use.

## License

No license has been selected yet. Until one is chosen and added, the repository's contents are not granted an open-source license.
