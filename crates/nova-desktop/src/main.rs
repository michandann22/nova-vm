use eframe::egui;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn main() -> eframe::Result {
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 760.0])
            .with_min_inner_size([820.0, 560.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };

    // Intel's Vulkan ICD (igvk64.dll) crashes during adapter enumeration on
    // some Windows drivers. Restrict backend initialization to Direct3D 12 so
    // wgpu never loads or probes the Vulkan driver on Windows.
    #[cfg(target_os = "windows")]
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends = eframe::wgpu::Backends::DX12;
    }

    eframe::run_native(
        "NOVA VM",
        options,
        Box::new(|_creation_context| Ok(Box::new(NovaDesktop::default()))),
    )
}

#[derive(Clone, Debug)]
struct VmRow {
    name: String,
    pid: String,
    executable: String,
    identity: String,
}

struct NovaDesktop {
    cli_path: String,
    config_path: String,
    vm_name: String,
    memory_mib: String,
    vcpu_count: String,
    qemu_executable: String,
    qemu_img_executable: String,
    qemu_setup_output: String,
    disk_image: String,
    installer_iso: String,
    show_qemu_window: bool,
    disk_size: String,
    disk_format: String,
    accelerator: String,
    firmware_path: String,
    cpu_model: String,
    disk_read_only: bool,
    registry_output: String,
    host_output: String,
    message: String,
    pending_confirmation: Option<(String, String)>,
    last_refresh: Instant,
}

impl Default for NovaDesktop {
    fn default() -> Self {
        let cli_path = default_cli_path().to_string_lossy().into_owned();
        let (saved_qemu, saved_qemu_img) = load_qemu_settings();
        let qemu_executable = saved_qemu.or_else(discover_qemu_executable);
        let qemu_img_executable = saved_qemu_img.or_else(|| {
            qemu_executable
                .as_deref()
                .and_then(|path| sibling_qemu_img(Path::new(path)))
                .or_else(discover_qemu_img_executable)
        });
        let mut app = Self {
            cli_path,
            config_path: "nova-vm.toml".into(),
            vm_name: "nova-demo".into(),
            memory_mib: "2048".into(),
            vcpu_count: "2".into(),
            qemu_executable: qemu_executable.unwrap_or_else(|| {
                if cfg!(windows) {
                    "qemu-system-x86_64.exe".into()
                } else {
                    "qemu-system-x86_64".into()
                }
            }),
            qemu_img_executable: qemu_img_executable.unwrap_or_else(|| {
                if cfg!(windows) {
                    "qemu-img.exe".into()
                } else {
                    "qemu-img".into()
                }
            }),
            qemu_setup_output: "QEMU tools have not been verified yet.".into(),
            disk_image: "images/nova-demo.qcow2".into(),
            installer_iso: String::new(),
            show_qemu_window: true,
            disk_size: "20G".into(),
            disk_format: "qcow2".into(),
            accelerator: "tcg".into(),
            firmware_path: String::new(),
            cpu_model: String::new(),
            disk_read_only: false,
            registry_output: String::new(),
            host_output: String::new(),
            message: "Connect to the NOVA CLI, then refresh your VM registry.".into(),
            pending_confirmation: None,
            last_refresh: Instant::now() - Duration::from_secs(10),
        };
        app.refresh();
        app.refresh_host();
        app
    }
}

impl NovaDesktop {
    fn run_cli(&self, args: &[&str]) -> Result<String, String> {
        let output = Command::new(&self.cli_path)
            .args(args)
            .output()
            .map_err(|error| format!("Could not start NOVA CLI at '{}': {error}", self.cli_path))?;
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if output.status.success() {
            Ok(if stdout.is_empty() {
                "Command completed.".into()
            } else {
                stdout
            })
        } else if stderr.is_empty() {
            Err(format!("NOVA CLI exited with {}. {stdout}", output.status))
        } else {
            Err(stderr)
        }
    }

    fn refresh(&mut self) {
        self.last_refresh = Instant::now();
        match self.run_cli(&["vm", "list"]) {
            Ok(output) => {
                self.registry_output = output;
                self.message = "VM registry refreshed.".into();
            }
            Err(error) => self.message = error,
        }
    }

    fn refresh_host(&mut self) {
        match self.run_cli(&["host"]) {
            Ok(output) => self.host_output = output,
            Err(error) => self.host_output = error,
        }
    }

    fn discover_qemu_tools(&mut self) {
        if let Some(path) = discover_qemu_executable() {
            self.qemu_executable = path;
        }
        if let Some(path) =
            sibling_qemu_img(Path::new(&self.qemu_executable)).or_else(discover_qemu_img_executable)
        {
            self.qemu_img_executable = path;
        }
        self.message = "QEMU executable discovery finished. Verify the tools before creating or launching a VM.".into();
    }

    fn save_qemu_settings(&mut self) {
        match save_qemu_settings(&self.qemu_executable, &self.qemu_img_executable) {
            Ok(path) => self.message = format!("QEMU paths saved to {}.", path.display()),
            Err(error) => self.message = format!("Could not save QEMU settings: {error}"),
        }
    }

    fn verify_qemu_tools(&mut self) {
        let system = verify_executable(&self.qemu_executable, &["-version"]);
        let image = verify_executable(&self.qemu_img_executable, &["--version"]);
        let details = match (system, image) {
            (Ok(system), Ok(image)) => {
                format!("QEMU system emulator: {system}\nQEMU image utility: {image}")
            }
            (system, image) => format!(
                "QEMU system emulator: {}\nQEMU image utility: {}",
                system.unwrap_or_else(|e| format!("FAILED — {e}")),
                image.unwrap_or_else(|e| format!("FAILED — {e}"))
            ),
        };
        self.qemu_setup_output = details.clone();
        self.message = details;
    }

    fn test_whpx(&mut self) {
        self.refresh_host();
        match self.run_cli(&["qemu-check", self.qemu_executable.trim(), "whpx"]) {
            Ok(output) => self.message = format!("WHPX runtime check passed.\n{output}"),
            Err(error) => {
                self.message = format!(
                    "WHPX runtime check failed. Check the Windows Hypervisor Platform feature and QEMU WHPX support.\n{error}"
                )
            }
        }
    }

    fn validate_config(&self, path: &str) -> Result<String, String> {
        self.run_cli(&["validate", path])
    }

    fn create_disk_image(&mut self) {
        let executable = self.qemu_img_executable.trim();
        let path = self.disk_image.trim();
        let format = self.disk_format.as_str();
        let size = match validate_disk_size(&self.disk_size) {
            Ok(size) => size,
            Err(error) => {
                self.message = error;
                return;
            }
        };
        if executable.is_empty() || path.is_empty() {
            self.message = "QEMU image utility and disk image path are required.".into();
            return;
        }
        if !matches!(format, "qcow2" | "raw") {
            self.message = "Choose qcow2 or raw disk format.".into();
            return;
        }
        if Path::new(path).exists() {
            self.message =
                format!("Disk image '{path}' already exists. NOVA will not overwrite it.");
            return;
        }

        if let Err(error) = ensure_parent_directory(Path::new(path)) {
            self.message = error;
            return;
        }

        let output = Command::new(executable)
            .args(["create", "-f", format, path, &size])
            .output();
        match output {
            Ok(output) if output.status.success() => {
                if Path::new(path).is_file() {
                    let details = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                    self.message = if details.is_empty() {
                        format!("Created {format} disk image '{path}' with virtual size {size}.")
                    } else {
                        details
                    };
                } else {
                    self.message = format!(
                        "qemu-img reported success, but the disk image was not found at '{path}'."
                    );
                }
            }
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                self.message = if stderr.is_empty() {
                    format!("qemu-img failed with {}. {stdout}", output.status)
                } else {
                    stderr
                };
            }
            Err(error) => {
                self.message =
                    format!("Could not start QEMU image utility at '{executable}': {error}");
            }
        }
    }

    fn generate_config(&mut self) {
        let path = self.config_path.trim();
        let name = self.vm_name.trim();
        let qemu = self.qemu_executable.trim();
        let disk = self.disk_image.trim();
        let memory = self.memory_mib.trim().parse::<u32>();
        let vcpus = self.vcpu_count.trim().parse::<u16>();
        if path.is_empty() || name.is_empty() || qemu.is_empty() || disk.is_empty() {
            self.message =
                "Configuration path, VM name, QEMU executable, and disk image are required.".into();
            return;
        }
        let (Ok(memory), Ok(vcpus)) = (memory, vcpus) else {
            self.message = "Memory and vCPU count must be positive integers.".into();
            return;
        };
        if memory == 0 || vcpus == 0 {
            self.message = "Memory and vCPU count must be greater than zero.".into();
            return;
        }
        if !matches!(self.disk_format.as_str(), "qcow2" | "raw")
            || !matches!(self.accelerator.as_str(), "tcg" | "whpx")
        {
            self.message = "Choose a supported disk format and Windows accelerator.".into();
            return;
        }
        let config = build_config_text(ConfigTextOptions {
            name,
            memory_mib: memory,
            vcpu_count: vcpus,
            qemu_executable: qemu,
            disk_image: disk,
            cdrom_iso: &self.installer_iso,
            display: self.show_qemu_window,
            disk_format: &self.disk_format,
            accelerator: &self.accelerator,
            firmware_path: &self.firmware_path,
            cpu_model: &self.cpu_model,
            disk_read_only: self.disk_read_only,
        });
        let result = (|| -> Result<(), String> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|error| {
                    format!(
                        "Could not create '{path}' without overwriting an existing file: {error}"
                    )
                })?;
            file.write_all(config.as_bytes())
                .map_err(|error| format!("Could not write configuration: {error}"))?;
            file.sync_all()
                .map_err(|error| format!("Could not flush configuration: {error}"))?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.message = match self.validate_config(path) {
                    Ok(output) => format!("Configuration created and validated.\n{output}"),
                    Err(error) => format!(
                        "Configuration was created at '{path}', but validation failed:\n{error}"
                    ),
                };
            }
            Err(error) => self.message = error,
        }
    }

    fn request_vm_action(&mut self, action: &str, name: &str) {
        if requires_confirmation(action) {
            self.pending_confirmation = Some((action.to_owned(), name.to_owned()));
        } else {
            self.execute_vm_action(action, name);
        }
    }

    fn confirm_vm_action(&mut self) {
        if let Some((action, name)) = self.pending_confirmation.take() {
            self.execute_vm_action(&action, &name);
        }
    }

    fn execute_vm_action(&mut self, action: &str, name: &str) {
        match self.run_cli(&["vm", action, name]) {
            Ok(output) => self.message = output,
            Err(error) => self.message = error,
        }
        self.refresh_registry_without_replacing_message();
    }

    fn refresh_registry_without_replacing_message(&mut self) {
        self.last_refresh = Instant::now();
        match self.run_cli(&["vm", "list"]) {
            Ok(output) => self.registry_output = output,
            Err(error) => self.registry_output = error,
        }
    }

    fn launch_config(&mut self) {
        let config = self.config_path.trim().to_owned();
        if config.is_empty() {
            self.message = "Choose a NOVA TOML configuration path first.".into();
            return;
        }
        match self.validate_config(&config) {
            Ok(_) => {}
            Err(error) => {
                self.message =
                    format!("Configuration validation failed; VM was not launched.\n{error}");
                return;
            }
        }
        match self.run_cli(&["launch", "--detach", &config]) {
            Ok(output) => self.message = output,
            Err(error) => self.message = error,
        }
        self.refresh_registry_without_replacing_message();
    }

    fn rows(&self) -> Vec<VmRow> {
        self.registry_output
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                let line = line.strip_prefix("- ")?;
                let columns = line.split(" | ").collect::<Vec<_>>();
                if columns.len() < 4 {
                    return None;
                }
                Some(VmRow {
                    name: columns[0].trim().to_owned(),
                    pid: columns[1].trim().to_owned(),
                    executable: columns[2].trim().to_owned(),
                    identity: columns[3..].join(" | "),
                })
            })
            .collect()
    }
}

struct ConfigTextOptions<'a> {
    name: &'a str,
    memory_mib: u32,
    vcpu_count: u16,
    qemu_executable: &'a str,
    disk_image: &'a str,
    cdrom_iso: &'a str,
    display: bool,
    disk_format: &'a str,
    accelerator: &'a str,
    firmware_path: &'a str,
    cpu_model: &'a str,
    disk_read_only: bool,
}

fn build_config_text(options: ConfigTextOptions<'_>) -> String {
    let mut config = format!(
        "name = {}\nworkload = \"system_vm\"\nmemory_mib = {}\nvcpu_count = {}\nqemu_executable = {}\ndisk_image = {}\ndisk_format = {}\nmachine_type = \"q35\"\naccelerator = {}\n",
        toml_string(options.name),
        options.memory_mib,
        options.vcpu_count,
        toml_string(options.qemu_executable),
        toml_string(options.disk_image),
        toml_string(options.disk_format),
        toml_string(options.accelerator)
    );
    if !options.cdrom_iso.trim().is_empty() {
        config.push_str(&format!(
            "cdrom_iso = {}\n",
            toml_string(options.cdrom_iso.trim())
        ));
    }
    if options.display {
        config.push_str("display = true\n");
    }
    if !options.firmware_path.trim().is_empty() {
        config.push_str(&format!(
            "firmware = {}\n",
            toml_string(options.firmware_path.trim())
        ));
    }
    if !options.cpu_model.trim().is_empty() {
        config.push_str(&format!(
            "cpu_model = {}\n",
            toml_string(options.cpu_model.trim())
        ));
    }
    if options.disk_read_only {
        config.push_str("disk_read_only = true\n");
    }
    config
}

fn ensure_parent_directory(path: &Path) -> Result<(), String> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "Could not create disk image directory '{}': {error}",
                parent.display()
            )
        })?;
    }
    Ok(())
}

fn validate_disk_size(value: &str) -> Result<String, String> {
    let value = value.trim();
    let split_at = value
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(value.len());
    let (amount, suffix) = value.split_at(split_at);
    if amount.is_empty() || !suffix.is_empty() && suffix.len() != 1 {
        return Err("Disk size must be a positive integer with an optional K, M, G, or T suffix (for example, 20G).".into());
    }
    let amount = amount
        .parse::<u64>()
        .map_err(|_| "Disk size is outside the supported numeric range.".to_owned())?;
    if amount == 0
        || !matches!(
            suffix.to_ascii_uppercase().as_str(),
            "" | "K" | "M" | "G" | "T"
        )
    {
        return Err("Disk size must be greater than zero and use bytes, K, M, G, or T.".into());
    }
    Ok(value.to_owned())
}

fn toml_string(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    format!("\"{escaped}\"")
}

fn requires_confirmation(action: &str) -> bool {
    matches!(action, "stop" | "restart" | "forget")
}

fn is_verified_running(identity: &str) -> bool {
    identity == "running (process identity verified)"
}

fn is_definitively_stopped(identity: &str) -> bool {
    identity == "stopped (process ID not found)"
}

fn qemu_settings_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))?;
    Some(base.join("NOVA").join("desktop-qemu.txt"))
}

fn load_qemu_settings() -> (Option<String>, Option<String>) {
    let Some(path) = qemu_settings_path() else {
        return (None, None);
    };
    let Ok(content) = std::fs::read_to_string(path) else {
        return (None, None);
    };
    let mut lines = content.lines();
    let system = lines
        .next()
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned);
    let image = lines
        .next()
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned);
    (system, image)
}

fn save_qemu_settings(system: &str, image: &str) -> Result<PathBuf, String> {
    let path = qemu_settings_path()
        .ok_or_else(|| "no per-user application data directory is available".to_owned())?;
    let parent = path
        .parent()
        .ok_or_else(|| "settings path has no parent directory".to_owned())?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let content = format!("{}\n{}\n", system.trim(), image.trim());
    std::fs::write(&path, content).map_err(|error| error.to_string())?;
    Ok(path)
}

fn executable_on_path(name: &str) -> Option<PathBuf> {
    let candidate = Path::new(name);
    if candidate.components().count() > 1 && candidate.is_file() {
        return std::fs::canonicalize(candidate)
            .ok()
            .or_else(|| Some(candidate.to_path_buf()));
    }
    for directory in std::env::split_paths(&std::env::var_os("PATH")?) {
        let path = directory.join(name);
        if path.is_file() {
            return std::fs::canonicalize(&path).ok().or(Some(path));
        }
    }
    None
}

fn qemu_install_candidates(name: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(program_files) = std::env::var("ProgramFiles") {
        paths.push(PathBuf::from(program_files).join("qemu").join(name));
    }
    if let Ok(program_files_x86) = std::env::var("ProgramFiles(x86)") {
        paths.push(PathBuf::from(program_files_x86).join("qemu").join(name));
    }
    paths.push(PathBuf::from(r"C:\QEMU").join(name));
    if let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
    {
        paths.push(parent.join(name));
    }
    paths
}

fn discover_named_qemu_tool(name: &str) -> Option<String> {
    qemu_install_candidates(name)
        .into_iter()
        .find(|path| path.is_file())
        .or_else(|| executable_on_path(name))
        .map(|path| path.to_string_lossy().into_owned())
}

fn discover_qemu_executable() -> Option<String> {
    discover_named_qemu_tool(if cfg!(windows) {
        "qemu-system-x86_64.exe"
    } else {
        "qemu-system-x86_64"
    })
}

fn discover_qemu_img_executable() -> Option<String> {
    discover_named_qemu_tool(if cfg!(windows) {
        "qemu-img.exe"
    } else {
        "qemu-img"
    })
}

fn sibling_qemu_img(system: &Path) -> Option<String> {
    let name = if cfg!(windows) {
        "qemu-img.exe"
    } else {
        "qemu-img"
    };
    let sibling = system.parent()?.join(name);
    sibling
        .is_file()
        .then(|| sibling.to_string_lossy().into_owned())
}

fn verify_executable(executable: &str, args: &[&str]) -> Result<String, String> {
    let executable = executable.trim();
    if executable.is_empty() {
        return Err("no executable path is configured".into());
    }
    let output = Command::new(executable)
        .args(args)
        .output()
        .map_err(|error| format!("could not start '{executable}': {error}"))?;
    if !output.status.success() {
        return Err(format!("'{executable}' exited with {}", output.status));
    }
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let version = if stdout.is_empty() { stderr } else { stdout };
    if version.is_empty() {
        Err(format!("'{executable}' returned no version information"))
    } else {
        Ok(version.lines().next().unwrap_or(&version).to_owned())
    }
}

fn default_cli_path() -> PathBuf {
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .map(|parent| {
            parent.join(if cfg!(windows) {
                "nova-cli.exe"
            } else {
                "nova-cli"
            })
        });
    sibling.filter(|path| path.is_file()).unwrap_or_else(|| {
        PathBuf::from(if cfg!(windows) {
            "nova-cli.exe"
        } else {
            "nova-cli"
        })
    })
}

impl eframe::App for NovaDesktop {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.last_refresh.elapsed() >= Duration::from_secs(5) {
            self.refresh_registry_without_replacing_message();
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));

        egui::Panel::top("header").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("NOVA VM");
                ui.separator();
                ui.label("Windows desktop manager");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Recover registry").clicked() {
                        match self.run_cli(&["vm", "recover"]) {
                            Ok(output) => self.message = output,
                            Err(error) => self.message = error,
                        }
                    }
                    if ui.button("Refresh").clicked() {
                        self.refresh();
                    }
                });
            });
        });

        egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(290.0)
            .show(ui, |ui| {
                ui.heading("Connection");
                ui.label("NOVA CLI executable");
                ui.text_edit_singleline(&mut self.cli_path);
                ui.label("The desktop app sends lifecycle requests to this local CLI.");
                ui.add_space(16.0);
                ui.separator();
                ui.heading("Create a VM");
                ui.label("Configuration file to create");
                ui.text_edit_singleline(&mut self.config_path);
                ui.label("VM name");
                ui.text_edit_singleline(&mut self.vm_name);
                ui.horizontal(|ui| {
                    ui.label("Memory (MiB)");
                    ui.text_edit_singleline(&mut self.memory_mib);
                    ui.label("vCPUs");
                    ui.text_edit_singleline(&mut self.vcpu_count);
                });
                ui.collapsing("QEMU setup and readiness", |ui| {
                    ui.label("QEMU system emulator");
                    ui.text_edit_singleline(&mut self.qemu_executable);
                    ui.label("QEMU image utility");
                    ui.text_edit_singleline(&mut self.qemu_img_executable);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Discover QEMU tools").clicked() { self.discover_qemu_tools(); }
                        if ui.button("Verify tools").clicked() { self.verify_qemu_tools(); }
                        if ui.button("Save paths").clicked() { self.save_qemu_settings(); }
                        if ui.button("Test WHPX").clicked() { self.test_whpx(); }
                    });
                    ui.small("WHPX testing attempts a real QEMU accelerator initialization; it does not enable Windows features or change system settings.");
                    ui.monospace(&self.qemu_setup_output);
                });
                ui.label("Guest disk image path");
                ui.text_edit_singleline(&mut self.disk_image);
                ui.label("Installer ISO path (optional)");
                ui.text_edit_singleline(&mut self.installer_iso);
                ui.checkbox(&mut self.show_qemu_window, "Open graphical guest window");
                ui.horizontal(|ui| {
                    ui.label("Virtual disk size");
                    ui.text_edit_singleline(&mut self.disk_size);
                });
                if ui.button("Create empty guest disk image").clicked() {
                    self.create_disk_image();
                }
                egui::ComboBox::from_label("Disk format")
                    .selected_text(&self.disk_format)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.disk_format, "qcow2".into(), "qcow2");
                        ui.selectable_value(&mut self.disk_format, "raw".into(), "raw");
                    });
                egui::ComboBox::from_label("Windows accelerator")
                    .selected_text(&self.accelerator)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.accelerator, "tcg".into(), "TCG (software)");
                        ui.selectable_value(
                            &mut self.accelerator,
                            "whpx".into(),
                            "WHPX (hardware)",
                        );
                    });
                egui::CollapsingHeader::new("Advanced boot options")
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.label("UEFI firmware image (optional)");
                        ui.text_edit_singleline(&mut self.firmware_path);
                        ui.label("QEMU CPU model (optional, e.g. max)");
                        ui.text_edit_singleline(&mut self.cpu_model);
                        ui.checkbox(&mut self.disk_read_only, "Attach guest disk read-only");
                    });
                if ui.button("Create & validate configuration").clicked() {
                    self.generate_config();
                }
                ui.horizontal(|ui| {
                    if ui.button("Validate existing file").clicked() {
                        let config = self.config_path.trim().to_owned();
                        if config.is_empty() {
                            self.message = "Choose a NOVA TOML configuration path first.".into();
                        } else {
                            self.message = match self.validate_config(&config) {
                                Ok(output) => output,
                                Err(error) => format!("Configuration validation failed.\n{error}"),
                            };
                        }
                    }
                    if ui.button("Launch detached").clicked() {
                        self.launch_config();
                    }
                });
                ui.small(
                    "Create a new disk image here, or select an existing one. Existing files are never overwritten.",
                );
                ui.add_space(16.0);
                ui.separator();
                ui.heading("Host diagnostics");
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "{} · {}",
                        std::env::consts::OS,
                        std::env::consts::ARCH
                    ));
                    if ui.small_button("Probe again").clicked() {
                        self.refresh_host();
                    }
                });
                egui::ScrollArea::vertical()
                    .max_height(150.0)
                    .show(ui, |ui| {
                        ui.monospace(&self.host_output);
                    });
                ui.add_space(12.0);
                ui.label(
                    "Windows acceleration uses the existing QEMU WHPX backend when available.",
                );
            });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Virtual machines");
            ui.label("Registered NOVA VMs and their verified host-process identity.");
            ui.add_space(8.0);

            let rows = self.rows();
            if rows.is_empty() {
                ui.group(|ui| {
                    ui.label("No registered VMs were found.");
                    ui.label("Launch a VM from a TOML configuration, or check the CLI path and registry.");
                    if !self.registry_output.is_empty() {
                        ui.monospace(&self.registry_output);
                    }
                });
            } else {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for row in rows {
                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                ui.strong(&row.name);
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(&row.identity);
                                });
                            });
                            ui.label(format!("{} · {}", row.pid, row.executable));
                            ui.horizontal_wrapped(|ui| {
                                let verified_running = is_verified_running(&row.identity);
                                for (label, action) in [
                                    ("Pause", "pause"),
                                    ("Resume", "resume"),
                                    ("Restart", "restart"),
                                    ("Stop", "stop"),
                                ] {
                                    let enabled = match action {
                                        "pause" | "resume" | "stop" => verified_running,
                                        _ => true,
                                    };
                                    if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                                        self.request_vm_action(action, &row.name);
                                    }
                                }
                                if ui.button("Inspect").clicked() {
                                    match self.run_cli(&["vm", "inspect", &row.name]) {
                                        Ok(output) => self.message = output,
                                        Err(error) => self.message = error,
                                    }
                                }
                                if ui.button("Guest status").clicked() {
                                    match self.run_cli(&["vm", "guest-status", &row.name]) {
                                        Ok(output) => self.message = output,
                                        Err(error) => self.message = error,
                                    }
                                }
                                if ui
                                    .add_enabled(
                                        is_definitively_stopped(&row.identity),
                                        egui::Button::new("Forget"),
                                    )
                                    .clicked()
                                {
                                    self.request_vm_action("forget", &row.name);
                                }
                            });
                        });
                        ui.add_space(6.0);
                    }
                });
            }

            ui.add_space(12.0);
            ui.separator();
            ui.heading("Activity");
            egui::ScrollArea::vertical()
                .max_height(130.0)
                .show(ui, |ui| {
                    ui.label(&self.message);
                });
        });

        if let Some((action, name)) = self.pending_confirmation.clone() {
            egui::Window::new("Confirm VM action")
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.label(format!("Are you sure you want to {action} VM '{name}'?"));
                    if action == "stop" {
                        ui.label("The guest will be asked to shut down; NOVA may force-stop it after the timeout.");
                    } else if action == "restart" {
                        ui.label("The VM will be shut down and started again using its saved launch arguments.");
                    } else if action == "forget" {
                        ui.label("This removes registry metadata only. It does not delete the VM disk or other files.");
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Confirm").clicked() {
                            self.confirm_vm_action();
                        }
                        if ui.button("Cancel").clicked() {
                            self.pending_confirmation = None;
                        }
                    });
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_builder_omits_unset_advanced_options() {
        let config = build_config_text(ConfigTextOptions {
            name: "test-vm",
            memory_mib: 2048,
            vcpu_count: 2,
            qemu_executable: "qemu-system-x86_64",
            disk_image: "guest.qcow2",
            cdrom_iso: "",
            display: false,
            disk_format: "qcow2",
            accelerator: "tcg",
            firmware_path: "",
            cpu_model: "  ",
            disk_read_only: false,
        });
        assert_eq!(config.lines().count(), 9);
        assert!(config.contains("workload = \"system_vm\"\n"));
        assert!(!config.contains("firmware ="));
        assert!(!config.contains("cpu_model ="));
        assert!(!config.contains("disk_read_only"));
    }

    #[test]
    fn config_builder_includes_and_escapes_advanced_options() {
        let config = build_config_text(ConfigTextOptions {
            name: "test-vm",
            memory_mib: 2048,
            vcpu_count: 2,
            qemu_executable: "qemu-system-x86_64",
            disk_image: "guest.qcow2",
            cdrom_iso: "",
            display: false,
            disk_format: "qcow2",
            accelerator: "whpx",
            firmware_path: "C:\\firmware\\OVMF_CODE.fd",
            cpu_model: "max",
            disk_read_only: true,
        });
        assert!(config.contains("firmware = \"C:\\\\firmware\\\\OVMF_CODE.fd\""));
        assert!(config.contains("cpu_model = \"max\""));
        assert!(config.contains("disk_read_only = true"));
    }

    #[test]
    fn config_builder_includes_installer_iso_and_graphical_display() {
        let config = build_config_text(ConfigTextOptions {
            name: "installer-vm",
            memory_mib: 4096,
            vcpu_count: 4,
            qemu_executable: "qemu-system-x86_64.exe",
            disk_image: "guest.qcow2",
            cdrom_iso: "installer.iso",
            display: true,
            disk_format: "qcow2",
            accelerator: "whpx",
            firmware_path: "",
            cpu_model: "",
            disk_read_only: false,
        });
        assert!(config.contains("cdrom_iso = \"installer.iso\"\n"));
        assert!(config.contains("display = true\n"));
    }

    #[test]
    fn creates_missing_parent_directories_for_disk_images() {
        let root = std::env::temp_dir().join(format!(
            "nova-desktop-disk-parent-test-{}",
            std::process::id()
        ));
        let disk = root.join("images").join("nested").join("guest.qcow2");

        ensure_parent_directory(&disk).unwrap();

        assert!(disk.parent().unwrap().is_dir());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn disk_size_accepts_supported_qemu_units() {
        assert_eq!(validate_disk_size("20G").unwrap(), "20G");
        assert_eq!(validate_disk_size("512M").unwrap(), "512M");
        assert_eq!(validate_disk_size("4096").unwrap(), "4096");
        assert_eq!(validate_disk_size("2t").unwrap(), "2t");
    }

    #[test]
    fn disk_size_rejects_zero_and_malformed_values() {
        for value in ["0", "0G", "-1G", "1.5G", "10GB", "1G;format=raw", "G"] {
            assert!(validate_disk_size(value).is_err(), "accepted {value}");
        }
    }

    #[test]
    fn toml_string_escapes_quotes_and_newlines() {
        assert_eq!(toml_string("guest\"name"), "\"guest\\\"name\"");
        assert_eq!(toml_string("line\nbreak"), "\"line\\nbreak\"");
    }

    #[test]
    fn only_disruptive_vm_actions_require_confirmation() {
        assert!(requires_confirmation("stop"));
        assert!(requires_confirmation("restart"));
        assert!(requires_confirmation("forget"));
        assert!(!requires_confirmation("pause"));
        assert!(!requires_confirmation("resume"));
    }

    #[test]
    fn lifecycle_controls_require_a_verified_process_state() {
        assert!(is_verified_running("running (process identity verified)"));
        assert!(!is_verified_running("stale (process identity mismatch)"));
        assert!(!is_verified_running("unverified"));
        assert!(is_definitively_stopped("stopped (process ID not found)"));
        assert!(!is_definitively_stopped(
            "running (process identity verified)"
        ));
        assert!(!is_definitively_stopped(
            "stale (process identity mismatch)"
        ));
    }

    #[test]
    fn parses_registered_vm_rows() {
        let app = NovaDesktop {
            cli_path: "nova-cli.exe".into(),
            config_path: String::new(),
            vm_name: String::new(),
            memory_mib: "2048".into(),
            vcpu_count: "2".into(),
            qemu_executable: String::new(),
            qemu_img_executable: "qemu-img.exe".into(),
            qemu_setup_output: String::new(),
            disk_image: String::new(),
            installer_iso: String::new(),
            show_qemu_window: true,
            disk_size: "20G".into(),
            disk_format: "qcow2".into(),
            accelerator: "tcg".into(),
            firmware_path: String::new(),
            cpu_model: String::new(),
            disk_read_only: false,
            host_output: String::new(),
            registry_output: "VM registry: C:\\NOVA\\registry.toml\nRegistered VMs:\n- dev-box | PID 1234 | C:\\qemu.exe | running (process identity verified)\n".into(),
            message: String::new(),
            pending_confirmation: None,
            last_refresh: Instant::now(),
        };
        let rows = app.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "dev-box");
        assert_eq!(rows[0].pid, "PID 1234");
        assert!(rows[0].identity.contains("running"));
    }

    #[test]
    fn ignores_registry_headers_and_empty_rows() {
        let app = NovaDesktop {
            cli_path: "nova-cli.exe".into(),
            config_path: String::new(),
            vm_name: String::new(),
            memory_mib: "2048".into(),
            vcpu_count: "2".into(),
            qemu_executable: String::new(),
            qemu_img_executable: "qemu-img.exe".into(),
            qemu_setup_output: String::new(),
            disk_image: String::new(),
            installer_iso: String::new(),
            show_qemu_window: true,
            disk_size: "20G".into(),
            disk_format: "qcow2".into(),
            accelerator: "tcg".into(),
            firmware_path: String::new(),
            cpu_model: String::new(),
            disk_read_only: false,
            host_output: String::new(),
            registry_output: "VM registry: path\nNo VMs are registered.\n".into(),
            message: String::new(),
            pending_confirmation: None,
            last_refresh: Instant::now(),
        };
        assert!(app.rows().is_empty());
    }
}
