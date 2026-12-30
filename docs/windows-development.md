# Windows development

Windows is the first development and validation host for NOVA VM. The initial system-VM integration is planned around QEMU with the Windows Hypervisor Platform (WHPX) accelerator where available.

## 1. Install the toolchain

Install:

- Git for Windows.
- Stable Rust via [rustup](https://rustup.rs/), including the MSVC toolchain.
- Visual Studio Build Tools with **Desktop development with C++** (MSVC and Windows SDK).

Open a new PowerShell terminal after installation and verify:

```powershell
rustc --version
cargo --version
git --version
```

## 2. Build the current scaffold

From the repository root:

```powershell
cargo fmt --all --check
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo build --workspace --release
cargo run -p nova-cli -- info
cargo run -p nova-cli -- validate examples/minimal-vm.toml
```

The current CLI validates a deliberately small TOML subset. It is a scaffold, not yet a complete TOML implementation.

## 3. Prepare for WHPX

Before testing hardware acceleration:

1. Confirm CPU virtualization (Intel VT-x or AMD-V/SVM) is enabled in UEFI/BIOS.
2. In Windows **Turn Windows features on or off**, enable **Windows Hypervisor Platform**.
3. Restart Windows if prompted.
4. Install a compatible QEMU build that includes WHPX support.

Do not assume WHPX is available just because Windows is running. NOVA must detect the feature and report a clear fallback or unsupported state. QEMU's available accelerators depend on the installed build, Windows configuration, and CPU.

## 4. First backend implementation sequence

1. Detect Windows version, process architecture, and WHPX availability.
2. Detect the QEMU executable and query its supported machine types and accelerators.
3. Add a Rust QEMU process adapter with argument construction and safe child-process lifecycle management.
4. Start with a minimal Linux guest using a user-provided image.
5. Add serial console output and structured error reporting before adding graphical display or networking.

## 5. Development safety

- Use test images that you own or are licensed to use.
- Never run QEMU as administrator unless a specific, documented operation requires it.
- Do not pass untrusted configuration strings through a shell. Launch processes with argument arrays.
- Keep guest networking disabled or isolated until network policy is implemented.
- Treat guest disk images as untrusted files and store them outside source-control.

## Troubleshooting checklist

- **MSVC linker errors:** verify Visual Studio Build Tools and the Windows SDK are installed, then open a fresh terminal.
- **WHPX unavailable:** verify firmware virtualization and the Windows Hypervisor Platform optional feature, then reboot.
- **QEMU has no WHPX accelerator:** install a QEMU distribution built with WHPX support and check its accelerator list.
- **Build failures:** run `rustup update stable` and `cargo clean`, then retry. Capture the full error output when reporting a problem.
