//! QEMU command planning for NOVA system VMs.
//!
//! This module builds argument-safe launch plans and supervises a spawned QEMU
//! process. Guest firmware and storage configuration are still separate work.

use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus};

use crate::{VmSpec, WorkloadKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QemuLaunchPlan {
    pub executable: PathBuf,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QemuPlanError {
    InvalidSpec(String),
    UnsupportedWorkload,
}

impl std::fmt::Display for QemuPlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSpec(error) => write!(f, "invalid VM specification: {error}"),
            Self::UnsupportedWorkload => {
                write!(f, "QEMU system backend only supports system VM workloads")
            }
        }
    }
}

impl std::error::Error for QemuPlanError {}

impl QemuLaunchPlan {
    /// Create a minimal, headless QEMU launch plan from a validated system VM.
    /// The executable is supplied by the caller so platform-specific QEMU
    /// packaging and guest-architecture selection remain explicit.
    pub fn from_spec(
        spec: &VmSpec,
        executable: impl Into<PathBuf>,
    ) -> Result<Self, QemuPlanError> {
        spec.validate()
            .map_err(|error| QemuPlanError::InvalidSpec(error.to_string()))?;
        if spec.workload != WorkloadKind::SystemVm {
            return Err(QemuPlanError::UnsupportedWorkload);
        }

        Ok(Self {
            executable: executable.into(),
            args: vec![
                "-name".into(),
                spec.name.clone(),
                "-m".into(),
                spec.memory_mib.to_string(),
                "-smp".into(),
                spec.vcpu_count.to_string(),
                "-display".into(),
                "none".into(),
                "-no-reboot".into(),
            ],
        })
    }
}

/// A running QEMU child process. The caller owns its lifecycle and must wait
/// for it or explicitly terminate it.
#[derive(Debug)]
pub struct QemuProcess {
    child: Child,
}

impl QemuProcess {
    /// Start QEMU directly without a shell, preserving each argument as a
    /// separate operating-system argument.
    pub fn spawn(plan: &QemuLaunchPlan) -> std::io::Result<Self> {
        let child = Command::new(&plan.executable).args(&plan.args).spawn()?;
        Ok(Self { child })
    }

    /// Return the operating-system process identifier.
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Check whether QEMU has exited without blocking.
    pub fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    /// Wait until QEMU exits and return its exit status.
    pub fn wait(&mut self) -> std::io::Result<ExitStatus> {
        self.child.wait()
    }

    /// Request termination and wait for the process to exit.
    pub fn terminate(&mut self) -> std::io::Result<ExitStatus> {
        self.child.kill()?;
        self.child.wait()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system_vm() -> VmSpec {
        VmSpec {
            name: "nova-test".into(),
            workload: WorkloadKind::SystemVm,
            memory_mib: 4096,
            vcpu_count: 4,
        }
    }

    #[test]
    fn builds_headless_qemu_arguments_without_shell_interpolation() {
        let plan = QemuLaunchPlan::from_spec(&system_vm(), "qemu-system-x86_64")
            .expect("valid system VM should produce a plan");

        assert_eq!(plan.executable, PathBuf::from("qemu-system-x86_64"));
        assert_eq!(
            plan.args,
            [
                "-name",
                "nova-test",
                "-m",
                "4096",
                "-smp",
                "4",
                "-display",
                "none",
                "-no-reboot"
            ]
        );
    }

    #[test]
    fn rejects_wasm_workloads() {
        let mut spec = system_vm();
        spec.workload = WorkloadKind::WasmApplication;

        assert_eq!(
            QemuLaunchPlan::from_spec(&spec, "qemu-system-x86_64"),
            Err(QemuPlanError::UnsupportedWorkload)
        );
    }

    #[test]
    fn process_adapter_spawns_and_waits_without_a_shell() {
        let plan = QemuLaunchPlan {
            executable: std::env::current_exe().expect("test executable path"),
            args: vec!["--version".into()],
        };

        let mut process = QemuProcess::spawn(&plan).expect("test process should spawn");
        assert!(process.id() > 0);
        assert!(process.wait().expect("test process should exit").success());
    }

    #[test]
    fn rejects_invalid_vm_resources() {
        let mut spec = system_vm();
        spec.memory_mib = 64;

        assert!(matches!(
            QemuLaunchPlan::from_spec(&spec, "qemu-system-x86_64"),
            Err(QemuPlanError::InvalidSpec(_))
        ));
    }
}
