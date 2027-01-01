//! Persistent metadata for NOVA-managed virtual machines.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

/// Durable metadata for one VM process. Process liveness must be verified with
/// the operating system; a stored PID alone is not proof that a VM is running.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmRecord {
    pub name: String,
    pub process_id: u32,
    /// Operating-system process start time in Unix seconds, used with the PID
    /// and executable path to detect stale records and PID reuse.
    #[serde(default)]
    pub process_start_time_unix_secs: Option<u64>,
    pub executable: PathBuf,
    /// Loopback-only QMP TCP port used for graceful shutdown, when available.
    #[serde(default)]
    pub qmp_port: Option<u16>,
    /// Exact QEMU arguments needed to restart this VM without a shell.
    #[serde(default)]
    pub launch_args: Vec<String>,
    pub created_at_unix_secs: u64,
}

/// A local registry keyed by VM name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VmRegistry {
    #[serde(default)]
    records: BTreeMap<String, VmRecord>,
}

impl VmRegistry {
    /// Load the registry, treating a missing file as an empty registry.
    pub fn load(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref();
        let content = match fs::read_to_string(path) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error),
        };
        toml::from_str(&content)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
    }

    /// Persist the registry using a temporary file and same-directory rename.
    pub fn save(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let path = path.as_ref();
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let content = toml::to_string_pretty(self)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        // Stage beside the registry so publication uses a same-filesystem rename.
        // Unique names prevent separate NOVA processes from sharing a temp file.
        let file_name = path
            .file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new("vm-registry"));
        let (temporary, mut file) = loop {
            let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let temporary = parent.join(format!(
                "{}.{}.{}.tmp",
                file_name.to_string_lossy(),
                std::process::id(),
                id
            ));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
            {
                Ok(file) => break (temporary, file),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        };

        let write_result = file
            .write_all(content.as_bytes())
            .and_then(|()| file.sync_all());
        drop(file);
        if let Err(error) = write_result {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        if let Err(error) = fs::rename(&temporary, path) {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }

        // Flush the directory entry where directory syncing is supported.
        #[cfg(unix)]
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    }

    pub fn upsert(&mut self, record: VmRecord) -> std::io::Result<()> {
        if record.name.trim().is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "VM name must not be empty",
            ));
        }
        if record.process_id == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "process ID must be greater than zero",
            ));
        }
        self.records.insert(record.name.clone(), record);
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&VmRecord> {
        self.records.get(name)
    }

    pub fn remove(&mut self, name: &str) -> Option<VmRecord> {
        self.records.remove(name)
    }

    pub fn records(&self) -> impl Iterator<Item = &VmRecord> {
        self.records.values()
    }
}

/// Return NOVA's per-user registry location.
pub fn default_registry_path() -> std::io::Result<PathBuf> {
    #[cfg(windows)]
    let root = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);

    #[cfg(not(windows))]
    let root = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));

    let root = root.ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "could not determine the per-user application data directory",
        )
    })?;
    Ok(root.join("NOVA").join("vm-registry.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(1);

    fn test_path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "nova-registry-{}-{}.toml",
            std::process::id(),
            NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn record(name: &str, process_id: u32) -> VmRecord {
        VmRecord {
            name: name.into(),
            process_id,
            process_start_time_unix_secs: Some(1_798_740_000),
            executable: PathBuf::from("qemu-system-x86_64.exe"),
            qmp_port: Some(4444),
            launch_args: vec!["-name".into(), name.into()],
            created_at_unix_secs: 1_798_740_000,
        }
    }

    #[test]
    fn missing_registry_loads_as_empty() {
        let registry = VmRegistry::load(test_path()).unwrap();
        assert_eq!(registry.records().count(), 0);
    }

    #[test]
    fn registry_round_trips_records_across_loads() {
        let path = test_path();
        let mut registry = VmRegistry::default();
        registry.upsert(record("dev-vm", 4321)).unwrap();
        registry.save(&path).unwrap();
        let loaded = VmRegistry::load(&path).unwrap();
        assert_eq!(loaded.get("dev-vm"), Some(&record("dev-vm", 4321)));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn registry_replaces_existing_file_without_leaving_staging_files() {
        let path = test_path();
        let mut registry = VmRegistry::default();
        registry.upsert(record("first-vm", 4321)).unwrap();
        registry.save(&path).unwrap();

        registry.remove("first-vm");
        registry.upsert(record("second-vm", 8765)).unwrap();
        registry.save(&path).unwrap();

        let loaded = VmRegistry::load(&path).unwrap();
        assert!(loaded.get("first-vm").is_none());
        assert_eq!(loaded.get("second-vm"), Some(&record("second-vm", 8765)));

        let prefix = format!("{}.", path.file_name().unwrap().to_string_lossy());
        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry.file_name().to_string_lossy().starts_with(&prefix)
                    && entry
                        .path()
                        .extension()
                        .is_some_and(|extension| extension == "tmp")
            })
            .collect();
        assert!(leftovers.is_empty(), "staging files were left behind");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn registry_replaces_and_removes_records_by_name() {
        let mut registry = VmRegistry::default();
        registry.upsert(record("dev-vm", 4321)).unwrap();
        registry.upsert(record("dev-vm", 8765)).unwrap();
        assert_eq!(registry.get("dev-vm").unwrap().process_id, 8765);
        assert_eq!(registry.remove("dev-vm").unwrap().process_id, 8765);
        assert!(registry.get("dev-vm").is_none());
    }

    #[test]
    fn registry_rejects_invalid_records() {
        let mut registry = VmRegistry::default();
        assert_eq!(
            registry.upsert(record(" ", 4321)).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
        assert_eq!(
            registry.upsert(record("dev-vm", 0)).unwrap_err().kind(),
            std::io::ErrorKind::InvalidInput
        );
    }
}
