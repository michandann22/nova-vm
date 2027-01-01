//! Shared, backend-neutral NOVA VM domain model.

pub mod qemu;
pub mod registry;
pub mod wasm;

pub use qemu::{
    QemuAccelerator, QemuBootConfig, QemuDiskFormat, QemuLaunchPlan, QemuPlanError, QemuProcess,
    QemuVm, QemuVmState, QemuVmStatus,
};
pub use registry::{VmRecord, VmRegistry, default_registry_path};
pub use wasm::{WasmRunLimits, run_wasi_preview1};

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkloadKind {
    SystemVm,
    WasmApplication,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostOs {
    Windows,
    Linux,
    Android,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acceleration {
    Kvm,
    Whpx,
    SoftwareEmulation,
    Unavailable,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeStatus {
    Available,
    Unavailable,
    Inaccessible,
    NotProbed,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    pub host_os: HostOs,
    pub host_arch: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccelerationProbe {
    pub backend: Acceleration,
    pub status: ProbeStatus,
    pub details: String,
}

pub fn detect_host_info() -> HostInfo {
    let host_os = match std::env::consts::OS {
        "windows" => HostOs::Windows,
        "linux" => HostOs::Linux,
        "android" => HostOs::Android,
        _ => HostOs::Unknown,
    };

    HostInfo {
        host_os,
        host_arch: std::env::consts::ARCH.to_owned(),
    }
}

/// Probe only for an accessible host interface. This does not guarantee that a
/// VM can boot: CPU, kernel, firmware, device-model and backend checks remain.
/// Choose the safest QEMU accelerator based on the host probe. Hardware
/// acceleration is recommended only when its host interface is accessible;
/// otherwise NOVA falls back to portable TCG software emulation.
pub fn recommended_qemu_accelerator(probe: &AccelerationProbe) -> QemuAccelerator {
    if probe.status != ProbeStatus::Available {
        return QemuAccelerator::Tcg;
    }

    match probe.backend {
        Acceleration::Kvm => QemuAccelerator::Kvm,
        Acceleration::Whpx => QemuAccelerator::Whpx,
        _ => QemuAccelerator::Tcg,
    }
}

pub fn probe_hardware_acceleration() -> AccelerationProbe {
    #[cfg(target_os = "windows")]
    {
        probe_whpx()
    }
    #[cfg(target_os = "linux")]
    {
        probe_kvm()
    }
    #[cfg(target_os = "android")]
    {
        AccelerationProbe {
            backend: Acceleration::Unknown,
            status: ProbeStatus::NotProbed,
            details: "Android device/kernel hypervisor support requires a dedicated probe; desktop KVM assumptions are not applied.".into(),
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "android")))]
    {
        AccelerationProbe {
            backend: Acceleration::Unknown,
            status: ProbeStatus::Unknown,
            details: "No acceleration probe is implemented for this host.".into(),
        }
    }
}

#[cfg(target_os = "linux")]
fn probe_kvm() -> AccelerationProbe {
    use std::fs::OpenOptions;

    match OpenOptions::new().read(true).write(true).open("/dev/kvm") {
        Ok(_) => AccelerationProbe {
            backend: Acceleration::Kvm,
            status: ProbeStatus::Available,
            details: "/dev/kvm is present and accessible to this process. KVM API and VM creation have not yet been tested.".into(),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => AccelerationProbe {
            backend: Acceleration::Kvm,
            status: ProbeStatus::Unavailable,
            details: "/dev/kvm was not found.".into(),
        },
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => AccelerationProbe {
            backend: Acceleration::Kvm,
            status: ProbeStatus::Inaccessible,
            details: format!("/dev/kvm exists or is addressable but access was denied: {error}"),
        },
        Err(error) => AccelerationProbe {
            backend: Acceleration::Kvm,
            status: ProbeStatus::Unknown,
            details: format!("Could not inspect /dev/kvm: {error}"),
        },
    }
}

#[cfg(target_os = "windows")]
fn probe_whpx() -> AccelerationProbe {
    use std::process::Command;

    let script = "(Get-WindowsOptionalFeature -Online -FeatureName HypervisorPlatform -ErrorAction Stop).State";
    match Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
    {
        Ok(output) if output.status.success() => {
            let state = String::from_utf8_lossy(&output.stdout)
                .trim()
                .to_ascii_lowercase();
            if state.contains("enabled") {
                AccelerationProbe {
                    backend: Acceleration::Whpx,
                    status: ProbeStatus::Available,
                    details: "Windows Hypervisor Platform optional feature is enabled. Runtime initialization has not yet been tested.".into(),
                }
            } else if state.contains("disabled") {
                AccelerationProbe {
                    backend: Acceleration::Whpx,
                    status: ProbeStatus::Unavailable,
                    details: "Windows Hypervisor Platform optional feature is disabled.".into(),
                }
            } else {
                AccelerationProbe {
                    backend: Acceleration::Whpx,
                    status: ProbeStatus::Unknown,
                    details: format!(
                        "Windows returned an unrecognized HypervisorPlatform state: {state}"
                    ),
                }
            }
        }
        Ok(output) => AccelerationProbe {
            backend: Acceleration::Whpx,
            status: ProbeStatus::Unknown,
            details: format!(
                "Could not query Windows Hypervisor Platform (exit {}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        },
        Err(error) => AccelerationProbe {
            backend: Acceleration::Whpx,
            status: ProbeStatus::Unknown,
            details: format!(
                "Could not launch PowerShell to query Windows Hypervisor Platform: {error}"
            ),
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmSpec {
    pub name: String,
    pub workload: WorkloadKind,
    pub memory_mib: u32,
    pub vcpu_count: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    EmptyName,
    MemoryOutOfRange { supplied: u32, min: u32, max: u32 },
    CpuCountOutOfRange { supplied: u16, min: u16, max: u16 },
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => write!(f, "VM name must not be empty"),
            Self::MemoryOutOfRange { supplied, min, max } => {
                write!(f, "memory {supplied} MiB is outside {min}..={max} MiB")
            }
            Self::CpuCountOutOfRange { supplied, min, max } => {
                write!(f, "vCPU count {supplied} is outside {min}..={max}")
            }
        }
    }
}

impl std::error::Error for ValidationError {}

impl VmSpec {
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.name.trim().is_empty() {
            return Err(ValidationError::EmptyName);
        }
        if !(128..=1_048_576).contains(&self.memory_mib) {
            return Err(ValidationError::MemoryOutOfRange {
                supplied: self.memory_mib,
                min: 128,
                max: 1_048_576,
            });
        }
        if !(1..=256).contains(&self.vcpu_count) {
            return Err(ValidationError::CpuCountOutOfRange {
                supplied: self.vcpu_count,
                min: 1,
                max: 256,
            });
        }
        Ok(())
    }
}

pub trait SystemVmBackend {
    fn capabilities(&self) -> AccelerationProbe;
}

pub trait ApplicationRuntime {
    fn runtime_name(&self) -> &'static str;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> VmSpec {
        VmSpec {
            name: "dev-linux".into(),
            workload: WorkloadKind::SystemVm,
            memory_mib: 2048,
            vcpu_count: 2,
        }
    }

    #[test]
    fn host_identity_contains_supported_architecture() {
        let host = detect_host_info();
        assert!(!host.host_arch.is_empty());
        assert_ne!(host.host_os, HostOs::Unknown);
    }

    #[test]
    fn acceleration_probe_returns_a_clear_status() {
        let probe = probe_hardware_acceleration();
        assert!(!probe.details.is_empty());
        assert_ne!(
            probe.status,
            ProbeStatus::NotProbed,
            "desktop probe should run"
        );
    }

    #[test]
    fn recommends_kvm_only_when_probe_is_available() {
        let probe = AccelerationProbe {
            backend: Acceleration::Kvm,
            status: ProbeStatus::Available,
            details: String::new(),
        };
        assert_eq!(recommended_qemu_accelerator(&probe), QemuAccelerator::Kvm);
    }

    #[test]
    fn recommends_tcg_when_hardware_acceleration_is_unavailable() {
        for status in [
            ProbeStatus::Unavailable,
            ProbeStatus::Inaccessible,
            ProbeStatus::NotProbed,
            ProbeStatus::Unknown,
        ] {
            let probe = AccelerationProbe {
                backend: Acceleration::Kvm,
                status,
                details: String::new(),
            };
            assert_eq!(recommended_qemu_accelerator(&probe), QemuAccelerator::Tcg);
        }
    }

    #[test]
    fn recommends_whpx_for_an_available_whpx_probe() {
        let probe = AccelerationProbe {
            backend: Acceleration::Whpx,
            status: ProbeStatus::Available,
            details: String::new(),
        };
        assert_eq!(recommended_qemu_accelerator(&probe), QemuAccelerator::Whpx);
    }

    #[test]
    fn accepts_valid_spec() {
        assert!(sample().validate().is_ok());
    }

    #[test]
    fn rejects_blank_name() {
        let mut spec = sample();
        spec.name = "  ".into();
        assert_eq!(spec.validate(), Err(ValidationError::EmptyName));
    }

    #[test]
    fn rejects_too_little_memory() {
        let mut spec = sample();
        spec.memory_mib = 64;
        assert!(matches!(
            spec.validate(),
            Err(ValidationError::MemoryOutOfRange { .. })
        ));
    }
}
