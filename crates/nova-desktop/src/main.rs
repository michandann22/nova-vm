use eframe::egui;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 760.0])
            .with_min_inner_size([820.0, 560.0]),
        ..Default::default()
    };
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
    registry_output: String,
    host_output: String,
    message: String,
    pending_confirmation: Option<(String, String)>,
    last_refresh: Instant,
}

impl Default for NovaDesktop {
    fn default() -> Self {
        let cli_path = default_cli_path().to_string_lossy().into_owned();
        let mut app = Self {
            cli_path,
            config_path: String::new(),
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

    fn validate_config(&self, path: &str) -> Result<String, String> {
        self.run_cli(&["validate", path])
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

fn requires_confirmation(action: &str) -> bool {
    matches!(action, "stop" | "restart" | "forget")
}

fn is_verified_running(identity: &str) -> bool {
    identity == "running (process identity verified)"
}

fn is_definitively_stopped(identity: &str) -> bool {
    identity == "stopped (process ID not found)"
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
                ui.heading("Launch a VM");
                ui.label("TOML configuration file");
                ui.text_edit_singleline(&mut self.config_path);
                ui.horizontal(|ui| {
                    if ui.button("Validate configuration").clicked() {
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
            host_output: String::new(),
            registry_output: "VM registry: path\nNo VMs are registered.\n".into(),
            message: String::new(),
            pending_confirmation: None,
            last_refresh: Instant::now(),
        };
        assert!(app.rows().is_empty());
    }
}
