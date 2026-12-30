//! QEMU command planning and process supervision for NOVA system VMs.

use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus};

use crate::{VmSpec, WorkloadKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QemuAccelerator {
    Tcg,
    Kvm,
    Whpx,
}

impl QemuAccelerator {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tcg => "tcg",
            Self::Kvm => "kvm",
            Self::Whpx => "whpx",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QemuDiskFormat {
    Raw,
    Qcow2,
}

impl QemuDiskFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Qcow2 => "qcow2",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QemuBootConfig {
    pub disk_image: PathBuf,
    pub disk_format: QemuDiskFormat,
    pub firmware: Option<PathBuf>,
    pub kernel: Option<PathBuf>,
    pub initrd: Option<PathBuf>,
    pub kernel_cmdline: Option<String>,
    pub machine_type: String,
    pub cpu_model: Option<String>,
    pub accelerator: QemuAccelerator,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QemuLaunchPlan {
    pub executable: PathBuf,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QemuPlanError {
    InvalidSpec(String),
    InvalidBootConfig(String),
    UnsupportedWorkload,
}

impl std::fmt::Display for QemuPlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSpec(error) => write!(f, "invalid VM specification: {error}"),
            Self::InvalidBootConfig(error) => write!(f, "invalid QEMU boot configuration: {error}"),
            Self::UnsupportedWorkload => {
                write!(f, "QEMU system backend only supports system VM workloads")
            }
        }
    }
}

impl std::error::Error for QemuPlanError {}

impl QemuLaunchPlan {
    /// Create a basic headless QEMU plan without guest storage or firmware.
    /// Prefer from_spec_with_boot_config when preparing an actual guest boot.
    pub fn from_spec(spec: &VmSpec, executable: impl Into<PathBuf>) -> Result<Self, QemuPlanError> {
        validate_system_vm(spec)?;
        Ok(Self {
            executable: executable.into(),
            args: base_args(spec),
        })
    }

    /// Create a headless guest launch plan with an explicit machine and disk.
    /// Paths are passed as individual process arguments, never through a shell.
    pub fn from_spec_with_boot_config(
        spec: &VmSpec,
        executable: impl Into<PathBuf>,
        boot: &QemuBootConfig,
    ) -> Result<Self, QemuPlanError> {
        validate_system_vm(spec)?;
        if boot.disk_image.as_os_str().is_empty() {
            return Err(QemuPlanError::InvalidBootConfig(
                "disk image path must not be empty".into(),
            ));
        }
        if boot.machine_type.trim().is_empty() {
            return Err(QemuPlanError::InvalidBootConfig(
                "machine type must not be empty".into(),
            ));
        }
        if boot
            .cpu_model
            .as_ref()
            .is_some_and(|cpu| cpu.trim().is_empty())
        {
            return Err(QemuPlanError::InvalidBootConfig(
                "CPU model must not be empty when supplied".into(),
            ));
        }
        if boot
            .firmware
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            return Err(QemuPlanError::InvalidBootConfig(
                "firmware path must not be empty when supplied".into(),
            ));
        }

        if boot
            .kernel
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            return Err(QemuPlanError::InvalidBootConfig(
                "kernel path must not be empty when supplied".into(),
            ));
        }
        if boot
            .initrd
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            return Err(QemuPlanError::InvalidBootConfig(
                "initrd path must not be empty when supplied".into(),
            ));
        }
        if boot.initrd.is_some() && boot.kernel.is_none() {
            return Err(QemuPlanError::InvalidBootConfig(
                "an initrd requires a kernel".into(),
            ));
        }
        if boot.kernel_cmdline.is_some() && boot.kernel.is_none() {
            return Err(QemuPlanError::InvalidBootConfig(
                "kernel_cmdline requires a kernel".into(),
            ));
        }

        let mut args = base_args(spec);
        args.extend([
            "-accel".into(),
            boot.accelerator.as_str().into(),
            "-machine".into(),
            boot.machine_type.clone(),
            "-drive".into(),
            format!(
                "file={},format={},if=virtio",
                escape_drive_value(&boot.disk_image),
                boot.disk_format.as_str()
            ),
            "-boot".into(),
            "order=c".into(),
            "-serial".into(),
            "stdio".into(),
            "-monitor".into(),
            "none".into(),
        ]);
        if let Some(cpu_model) = &boot.cpu_model {
            args.extend(["-cpu".into(), cpu_model.clone()]);
        }
        if let Some(firmware) = &boot.firmware {
            args.extend(["-bios".into(), firmware.to_string_lossy().into_owned()]);
        }

        if let Some(kernel) = &boot.kernel {
            args.extend(["-kernel".into(), kernel.to_string_lossy().into_owned()]);
        }
        if let Some(initrd) = &boot.initrd {
            args.extend(["-initrd".into(), initrd.to_string_lossy().into_owned()]);
        }
        if let Some(cmdline) = &boot.kernel_cmdline {
            args.extend(["-append".into(), cmdline.clone()]);
        }

        Ok(Self {
            executable: executable.into(),
            args,
        })
    }
}

fn validate_system_vm(spec: &VmSpec) -> Result<(), QemuPlanError> {
    spec.validate()
        .map_err(|error| QemuPlanError::InvalidSpec(error.to_string()))?;
    if spec.workload != WorkloadKind::SystemVm {
        return Err(QemuPlanError::UnsupportedWorkload);
    }
    Ok(())
}

fn base_args(spec: &VmSpec) -> Vec<String> {
    vec![
        "-name".into(),
        spec.name.clone(),
        "-m".into(),
        spec.memory_mib.to_string(),
        "-smp".into(),
        spec.vcpu_count.to_string(),
        "-display".into(),
        "none".into(),
        "-no-reboot".into(),
    ]
}

/// QEMU's -drive option uses commas as separators; double commas in a value
/// so paths containing commas remain a single option value.
fn escape_drive_value(path: &std::path::Path) -> String {
    path.to_string_lossy().replace(',', ",,")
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

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    pub fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    pub fn wait(&mut self) -> std::io::Result<ExitStatus> {
        self.child.wait()
    }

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

    fn boot_config() -> QemuBootConfig {
        QemuBootConfig {
            disk_image: "guest.qcow2".into(),
            disk_format: QemuDiskFormat::Qcow2,
            firmware: Some("OVMF_CODE.fd".into()),
            kernel: None,
            initrd: None,
            kernel_cmdline: None,
            machine_type: "q35".into(),
            cpu_model: None,
            accelerator: QemuAccelerator::Tcg,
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
    fn builds_guest_boot_arguments_with_disk_and_firmware() {
        let plan = QemuLaunchPlan::from_spec_with_boot_config(
            &system_vm(),
            "qemu-system-x86_64",
            &boot_config(),
        )
        .expect("valid boot configuration should produce a plan");

        assert!(plan.args.windows(2).any(|pair| pair == ["-accel", "tcg"]));
        assert!(plan.args.windows(2).any(|pair| pair == ["-machine", "q35"]));
        assert!(
            plan.args
                .iter()
                .any(|arg| arg == "file=guest.qcow2,format=qcow2,if=virtio")
        );
        assert!(
            plan.args
                .windows(2)
                .any(|pair| pair == ["-bios", "OVMF_CODE.fd"])
        );
        assert!(
            plan.args
                .windows(2)
                .any(|pair| pair == ["-serial", "stdio"])
        );
    }

    #[test]
    fn builds_direct_kernel_boot_arguments() {
        let mut boot = boot_config();
        boot.kernel = Some("vmlinuz".into());
        boot.initrd = Some("initramfs.cpio.gz".into());
        boot.kernel_cmdline = Some("console=ttyS0 rdinit=/init".into());
        let plan =
            QemuLaunchPlan::from_spec_with_boot_config(&system_vm(), "qemu-system-x86_64", &boot)
                .expect("valid kernel boot configuration should produce a plan");
        assert!(
            plan.args
                .windows(2)
                .any(|pair| pair == ["-kernel", "vmlinuz"])
        );
        assert!(
            plan.args
                .windows(2)
                .any(|pair| pair == ["-initrd", "initramfs.cpio.gz"])
        );
        assert!(
            plan.args
                .windows(2)
                .any(|pair| pair == ["-append", "console=ttyS0 rdinit=/init"])
        );
    }

    #[test]
    fn selects_kvm_acceleration_when_configured() {
        let mut boot = boot_config();
        boot.accelerator = QemuAccelerator::Kvm;
        let plan =
            QemuLaunchPlan::from_spec_with_boot_config(&system_vm(), "qemu-system-x86_64", &boot)
                .unwrap();
        assert!(plan.args.windows(2).any(|pair| pair == ["-accel", "kvm"]));
    }

    #[test]
    fn selects_whpx_acceleration_when_configured() {
        let mut boot = boot_config();
        boot.accelerator = QemuAccelerator::Whpx;
        let plan =
            QemuLaunchPlan::from_spec_with_boot_config(&system_vm(), "qemu-system-x86_64", &boot)
                .unwrap();
        assert!(plan.args.windows(2).any(|pair| pair == ["-accel", "whpx"]));
    }

    #[test]
    fn adds_explicit_cpu_model_when_configured() {
        let mut boot = boot_config();
        boot.cpu_model = Some("max".into());
        let plan =
            QemuLaunchPlan::from_spec_with_boot_config(&system_vm(), "qemu-system-x86_64", &boot)
                .expect("valid CPU model should be accepted");
        assert!(plan.args.windows(2).any(|pair| pair == ["-cpu", "max"]));
    }

    #[test]
    fn rejects_empty_cpu_model() {
        let mut boot = boot_config();
        boot.cpu_model = Some("  ".into());
        assert!(matches!(
            QemuLaunchPlan::from_spec_with_boot_config(&system_vm(), "qemu-system-x86_64", &boot),
            Err(QemuPlanError::InvalidBootConfig(_))
        ));
    }

    #[test]
    fn rejects_initrd_without_kernel() {
        let mut boot = boot_config();
        boot.initrd = Some("initramfs.cpio.gz".into());
        assert!(matches!(
            QemuLaunchPlan::from_spec_with_boot_config(&system_vm(), "qemu-system-x86_64", &boot),
            Err(QemuPlanError::InvalidBootConfig(_))
        ));
    }

    #[test]
    fn escapes_commas_in_disk_paths() {
        let mut boot = boot_config();
        boot.disk_image = "images/guest,backup.qcow2".into();
        let plan =
            QemuLaunchPlan::from_spec_with_boot_config(&system_vm(), "qemu-system-x86_64", &boot)
                .expect("valid boot configuration should produce a plan");

        assert!(
            plan.args
                .iter()
                .any(|arg| { arg == "file=images/guest,,backup.qcow2,format=qcow2,if=virtio" })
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
    fn rejects_empty_disk_path() {
        let mut boot = boot_config();
        boot.disk_image = PathBuf::new();

        assert!(matches!(
            QemuLaunchPlan::from_spec_with_boot_config(&system_vm(), "qemu-system-x86_64", &boot),
            Err(QemuPlanError::InvalidBootConfig(_))
        ));
    }

    #[test]
    fn process_adapter_spawns_and_waits_without_a_shell() {
        let plan = QemuLaunchPlan {
            executable: std::env::current_exe().expect("test executable path"),
            args: vec!["--list".into()],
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
