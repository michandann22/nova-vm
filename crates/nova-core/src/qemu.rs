//! QEMU command planning and process supervision for NOVA system VMs.

use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};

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
    /// Optional installer/live ISO attached as a read-only CD-ROM.
    pub cdrom_iso: Option<PathBuf>,
    /// Open QEMU's graphical display window instead of running headless.
    pub display: bool,
    pub disk_format: QemuDiskFormat,
    /// Open the guest disk read-only when true.
    pub disk_read_only: bool,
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
        if boot
            .cdrom_iso
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            return Err(QemuPlanError::InvalidBootConfig(
                "CD-ROM ISO path must not be empty when supplied".into(),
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
        if !boot.display {
            args.extend(["-display".into(), "none".into()]);
        }
        args.extend([
            "-accel".into(),
            boot.accelerator.as_str().into(),
            "-machine".into(),
            boot.machine_type.clone(),
            "-drive".into(),
            format!(
                "file={},format={},if=virtio{}",
                escape_drive_value(&boot.disk_image),
                boot.disk_format.as_str(),
                if boot.disk_read_only {
                    ",readonly=on"
                } else {
                    ""
                }
            ),
            "-boot".into(),
            if boot.cdrom_iso.is_some() {
                "order=d".into()
            } else {
                "order=c".into()
            },
            "-serial".into(),
            "stdio".into(),
            "-monitor".into(),
            "none".into(),
        ]);
        if let Some(iso) = &boot.cdrom_iso {
            args.extend([
                "-drive".into(),
                format!("file={},media=cdrom,readonly=on", escape_drive_value(iso)),
            ]);
        }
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

    /// Start QEMU with detached standard streams. Dropping this handle does
    /// not terminate the child, allowing a separate CLI invocation to manage it.
    pub fn spawn_detached(plan: &QemuLaunchPlan) -> std::io::Result<Self> {
        let child = Command::new(&plan.executable)
            .args(&plan.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self { child })
    }

    /// Start QEMU detached while appending stdout and stderr to a persistent log.
    pub fn spawn_detached_with_log(
        plan: &QemuLaunchPlan,
        log_path: impl AsRef<std::path::Path>,
    ) -> std::io::Result<Self> {
        let log_path = log_path.as_ref();
        if let Some(parent) = log_path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)?;
        }
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)?;
        let stderr = log.try_clone()?;
        let child = Command::new(&plan.executable)
            .args(&plan.args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(stderr))
            .spawn()?;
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

/// Observable lifecycle states for a managed QEMU VM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QemuVmState {
    Stopped,
    Running,
    Exited,
}

/// A point-in-time snapshot of a managed QEMU process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QemuVmStatus {
    pub state: QemuVmState,
    pub process_id: Option<u32>,
    pub exit_code: Option<i32>,
}

/// Owns one QEMU process and provides explicit start/status/stop/restart
/// operations. This is an in-process controller; persistence across CLI
/// invocations will be provided by a later service/daemon milestone.
#[derive(Debug)]
pub struct QemuVm {
    process: Option<QemuProcess>,
    last_exit_code: Option<i32>,
    intentionally_stopped: bool,
}

impl Default for QemuVm {
    fn default() -> Self {
        Self::new()
    }
}

impl QemuVm {
    pub fn new() -> Self {
        Self {
            process: None,
            last_exit_code: None,
            intentionally_stopped: false,
        }
    }

    pub fn start(&mut self, plan: &QemuLaunchPlan) -> std::io::Result<u32> {
        if let Some(process) = &mut self.process {
            if process.try_wait()?.is_none() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "VM is already running",
                ));
            }
            self.process = None;
        }

        let process = QemuProcess::spawn(plan)?;
        let id = process.id();
        self.process = Some(process);
        self.last_exit_code = None;
        self.intentionally_stopped = false;
        Ok(id)
    }

    pub fn status(&mut self) -> std::io::Result<QemuVmStatus> {
        if let Some(process) = &mut self.process {
            if let Some(exit) = process.try_wait()? {
                self.last_exit_code = exit.code();
                self.intentionally_stopped = false;
                self.process = None;
                return Ok(QemuVmStatus {
                    state: QemuVmState::Exited,
                    process_id: None,
                    exit_code: self.last_exit_code,
                });
            }
            return Ok(QemuVmStatus {
                state: QemuVmState::Running,
                process_id: Some(process.id()),
                exit_code: None,
            });
        }

        Ok(QemuVmStatus {
            state: if self.intentionally_stopped {
                QemuVmState::Stopped
            } else if self.last_exit_code.is_some() {
                QemuVmState::Exited
            } else {
                QemuVmState::Stopped
            },
            process_id: None,
            exit_code: self.last_exit_code,
        })
    }

    pub fn stop(&mut self) -> std::io::Result<QemuVmStatus> {
        if let Some(mut process) = self.process.take() {
            let exit = process.terminate()?;
            self.last_exit_code = exit.code();
            self.intentionally_stopped = true;
            return Ok(QemuVmStatus {
                state: QemuVmState::Stopped,
                process_id: None,
                exit_code: self.last_exit_code,
            });
        }
        self.status()
    }

    pub fn restart(&mut self, plan: &QemuLaunchPlan) -> std::io::Result<u32> {
        let _ = self.stop()?;
        self.start(plan)
    }

    pub fn wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        let Some(mut process) = self.process.take() else {
            return Ok(None);
        };
        let exit = process.wait()?;
        self.last_exit_code = exit.code();
        self.intentionally_stopped = false;
        Ok(Some(exit))
    }
}

impl Drop for QemuVm {
    fn drop(&mut self) {
        if let Some(process) = &mut self.process {
            let _ = process.terminate();
        }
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
            cdrom_iso: None,
            display: false,
            disk_format: QemuDiskFormat::Qcow2,
            disk_read_only: false,
            firmware: Some("OVMF_CODE.fd".into()),
            kernel: None,
            initrd: None,
            kernel_cmdline: None,
            machine_type: "q35".into(),
            cpu_model: None,
            accelerator: QemuAccelerator::Tcg,
        }
    }

    fn long_running_plan() -> QemuLaunchPlan {
        #[cfg(windows)]
        {
            QemuLaunchPlan {
                executable: "cmd".into(),
                args: vec![
                    "/C".into(),
                    "timeout".into(),
                    "/T".into(),
                    "8".into(),
                    "/NOBREAK".into(),
                ],
            }
        }
        #[cfg(not(windows))]
        {
            QemuLaunchPlan {
                executable: "sh".into(),
                args: vec!["-c".into(), "sleep 8".into()],
            }
        }
    }

    fn short_lived_plan() -> QemuLaunchPlan {
        #[cfg(windows)]
        {
            QemuLaunchPlan {
                executable: "cmd".into(),
                args: vec!["/C".into(), "exit".into(), "0".into()],
            }
        }
        #[cfg(not(windows))]
        {
            QemuLaunchPlan {
                executable: "sh".into(),
                args: vec!["-c".into(), "exit 0".into()],
            }
        }
    }

    #[test]
    fn lifecycle_controller_reports_natural_exit_and_can_start_again() {
        let mut vm = QemuVm::new();
        vm.start(&short_lived_plan()).unwrap();
        let exit = vm.wait().unwrap().expect("started process should exit");
        assert!(exit.success());

        let status = vm.status().unwrap();
        assert_eq!(status.state, QemuVmState::Exited);
        assert_eq!(status.process_id, None);
        assert_eq!(status.exit_code, Some(0));

        vm.start(&long_running_plan()).unwrap();
        assert_eq!(vm.status().unwrap().state, QemuVmState::Running);
        vm.stop().unwrap();
    }

    #[test]
    fn lifecycle_controller_starts_reports_and_stops_vm() {
        let mut vm = QemuVm::new();
        assert_eq!(vm.status().unwrap().state, QemuVmState::Stopped);
        let process_id = vm.start(&long_running_plan()).unwrap();
        assert!(process_id > 0);
        let status = vm.status().unwrap();
        assert_eq!(status.state, QemuVmState::Running);
        assert_eq!(status.process_id, Some(process_id));
        let stopped = vm.stop().unwrap();
        assert_eq!(stopped.state, QemuVmState::Stopped);
        assert_eq!(vm.status().unwrap().state, QemuVmState::Stopped);
    }

    #[test]
    fn lifecycle_controller_rejects_duplicate_start_and_can_restart() {
        let mut vm = QemuVm::new();
        let plan = long_running_plan();
        vm.start(&plan).unwrap();
        let duplicate = vm.start(&plan).unwrap_err();
        assert_eq!(duplicate.kind(), std::io::ErrorKind::AlreadyExists);
        let restarted_id = vm.restart(&plan).unwrap();
        assert!(restarted_id > 0);
        assert_eq!(vm.status().unwrap().state, QemuVmState::Running);
        vm.stop().unwrap();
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
    fn attaches_installer_iso_read_only_and_boots_from_cdrom() {
        let mut boot = boot_config();
        boot.cdrom_iso = Some("installer.iso".into());
        boot.display = true;
        let plan =
            QemuLaunchPlan::from_spec_with_boot_config(&system_vm(), "qemu-system-x86_64", &boot)
                .unwrap();
        assert!(
            plan.args
                .windows(2)
                .any(|pair| pair == ["-boot", "order=d"])
        );
        assert!(
            plan.args
                .iter()
                .any(|arg| arg == "file=installer.iso,media=cdrom,readonly=on")
        );
        assert!(
            !plan
                .args
                .windows(2)
                .any(|pair| pair == ["-display", "none"])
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
    fn marks_guest_disk_read_only_when_configured() {
        let mut boot = boot_config();
        boot.disk_read_only = true;
        let plan =
            QemuLaunchPlan::from_spec_with_boot_config(&system_vm(), "qemu-system-x86_64", &boot)
                .expect("valid read-only disk configuration should produce a plan");
        assert!(
            plan.args
                .iter()
                .any(|arg| arg == "file=guest.qcow2,format=qcow2,if=virtio,readonly=on")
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
