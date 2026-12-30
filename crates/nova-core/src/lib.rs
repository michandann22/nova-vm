//! Shared, backend-neutral NOVA VM domain model.
//!
//! This crate deliberately does not perform virtualization yet. Platform-specific
//! adapters will implement the traits introduced here in later milestones.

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
    HypervisorFramework,
    SoftwareEmulation,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    pub host_os: HostOs,
    pub host_arch: String,
}

/// Detect host identity using Rust's compile-time target constants.
/// This intentionally does not claim that a hypervisor or runtime is installed.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCapabilities {
    pub host_os: HostOs,
    pub host_arch: String,
    pub acceleration: Acceleration,
    pub can_run_system_vm: bool,
    pub can_run_wasm: bool,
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
    /// Validate conservative starter limits. Backend-specific limits are checked later.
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

/// Adapter boundary for future full-system engines (QEMU/KVM/WHPX/HVF).
pub trait SystemVmBackend {
    fn capabilities(&self) -> HostCapabilities;
}

/// Adapter boundary for future Wasmtime/WASI application execution.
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
