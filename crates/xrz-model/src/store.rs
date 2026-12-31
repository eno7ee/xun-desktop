use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[cfg(not(target_arch = "wasm32"))]
use serde::Serialize;

use crate::node::Node;
use crate::settings::Settings;

#[derive(Debug)]
pub struct CorruptFallback {
    pub file: ConfigFile,
    pub cause: LoadFailure,
    pub backup: std::io::Result<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConfigFile {
    Nodes,
    Settings,
    NodePrefs,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct NodePrefs {
    pub favorites: HashSet<String>,
    pub pinned: HashSet<String>,
}

#[derive(Debug)]
pub enum LoadFailure {
    Unreadable(std::io::Error),
    InvalidContent,
}

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    recovery: Arc<Mutex<Recovery>>,
}

#[derive(Debug, Default)]
struct Recovery {
    events: Vec<CorruptFallback>,
    protected: HashSet<ConfigFile>,
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            recovery: Arc::default(),
        }
    }

    pub fn take_corrupt_fallbacks(&self) -> Vec<CorruptFallback> {
        let mut state = self.recovery.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut state.events)
    }

    pub fn writable_path(&self, file: ConfigFile) -> std::io::Result<PathBuf> {
        let state = self.recovery.lock().unwrap_or_else(|e| e.into_inner());
        if state.protected.contains(&file) {
            return Err(std::io::Error::new(
                ErrorKind::PermissionDenied,
                "请先保留并修复原配置文件，再重新打开应用",
            ));
        }
        Ok(match file {
            ConfigFile::Nodes => self.nodes_path(),
            ConfigFile::Settings => self.settings_path(),
            ConfigFile::NodePrefs => self.node_prefs_path(),
        })
    }

    pub fn nodes_path(&self) -> PathBuf {
        self.dir.join("nodes.json")
    }

    pub fn settings_path(&self) -> PathBuf {
        self.dir.join("settings.json")
    }

    pub fn node_prefs_path(&self) -> PathBuf {
        self.dir.join("node-prefs.json")
    }

    pub fn load_node_prefs(&self) -> NodePrefs {
        self.load_or_backup(ConfigFile::NodePrefs, &self.node_prefs_path(), |text| {
            if !text.trim_start().starts_with('{') {
                return None;
            }
            serde_json::from_str(text).ok()
        })
    }

    pub fn load_nodes(&self) -> Vec<Node> {
        self.load_or_backup(ConfigFile::Nodes, &self.nodes_path(), |text| {
            serde_json::from_str(text).ok()
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn save_nodes(&self, nodes: &[Node]) -> std::io::Result<()> {
        self.save_atomic(&self.writable_path(ConfigFile::Nodes)?, nodes)
    }

    #[cfg(target_arch = "wasm32")]
    pub fn save_nodes(&self, nodes: &[Node]) -> std::io::Result<()> {
        let _ = nodes;
        Ok(())
    }

    pub fn load_settings(&self) -> Settings {
        self.load_or_backup(ConfigFile::Settings, &self.settings_path(), |text| {
            let value: serde_json::Value = serde_json::from_str(text).ok()?;
            if !value.is_object() {
                return None;
            }
            serde_json::from_value(value).ok()
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn save_settings(&self, settings: &Settings) -> std::io::Result<()> {
        self.save_atomic(&self.writable_path(ConfigFile::Settings)?, settings)
    }

    #[cfg(target_arch = "wasm32")]
    pub fn save_settings(&self, settings: &Settings) -> std::io::Result<()> {
        let _ = settings;
        Ok(())
    }

    fn load_or_backup<T: Default>(
        &self,
        file: ConfigFile,
        path: &Path,
        parse: impl FnOnce(&str) -> Option<T>,
    ) -> T {
        let read = match Self::require_regular_file(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => return T::default(),
            Err(error) => Err(error),
            Ok(()) => std::fs::read(path),
        };
        let cause = match read {
            Ok(bytes) => match std::str::from_utf8(&bytes).ok().and_then(parse) {
                Some(value) => return value,
                None => LoadFailure::InvalidContent,
            },
            Err(error) => LoadFailure::Unreadable(error),
        };
        let backup = match &cause {
            LoadFailure::Unreadable(error) => Err(error.kind().into()),
            LoadFailure::InvalidContent => {
                Self::require_regular_file(path).and_then(|()| Self::backup_corrupt(path))
            }
        };
        let mut state = self.recovery.lock().unwrap_or_else(|e| e.into_inner());
        if backup.is_err() {
            state.protected.insert(file);
        }
        state.events.push(CorruptFallback {
            file,
            cause,
            backup,
        });
        T::default()
    }

    fn require_regular_file(path: &Path) -> std::io::Result<()> {
        let metadata = path.symlink_metadata()?;
        if metadata.is_file() {
            Ok(())
        } else if metadata.is_dir() {
            Err(ErrorKind::IsADirectory.into())
        } else {
            Err(ErrorKind::InvalidInput.into())
        }
    }

    fn backup_corrupt(path: &Path) -> std::io::Result<PathBuf> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let backup = path.with_added_extension(format!("corrupt-{stamp}"));
        std::fs::rename(path, &backup)?;
        Ok(backup)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_atomic<T: Serialize + ?Sized>(&self, path: &Path, value: &T) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(value)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        write_private(path, text.as_bytes())
    }
}

pub fn write_private(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    PreparedWrite::new(path, contents)?.commit()
}

pub struct PreparedWrite {
    destination: PathBuf,
    temporary: PathBuf,
}

impl PreparedWrite {
    pub fn new(path: &Path, contents: &[u8]) -> std::io::Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            create_private_dir(parent)?;
        }
        let (tmp, mut file) = create_staging_file(path)?;
        let written = file.write_all(contents).and_then(|()| file.sync_all());
        drop(file);
        let staged = Self {
            destination: path.to_owned(),
            temporary: tmp,
        };
        written?;
        Ok(staged)
    }

    pub fn path(&self) -> &Path {
        &self.temporary
    }

    pub fn commit(mut self) -> std::io::Result<()> {
        std::fs::rename(&self.temporary, &self.destination)?;
        self.temporary.clear();
        Ok(())
    }
}

impl Drop for PreparedWrite {
    fn drop(&mut self) {
        if !self.temporary.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.temporary);
        }
    }
}

fn create_staging_file(path: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_extension(format!("{}-{id}.tmp", std::process::id()));
        match options.open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

fn create_private_dir(parent: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(parent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::Node;
    use crate::settings::{Settings, SysProxyPrefs};
    use xrz_share::parse;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "xrz-model-{}-{}-{}",
            tag,
            std::process::id(),
            Node::new_id()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn sample_node(tag: &str) -> Node {
        let url = parse(
            "vless://a2c0b0e6-8f9c-4d1e-9a3b-2f6f8e7d5c4b@example.com:443\
             ?type=tcp&security=reality&pbk=SbVKOEMjK0s2lw0U6Wg3Zkca9zNtOOaBjmjGBMn7mmm\
             &sid=6ba85179&sni=www.microsoft.com&fp=chrome&flow=xtls-rprx-vision#HK%2001",
        )
        .expect("parse");
        let mut node = Node::from(url);
        node.id = format!("test-{tag}");
        node
    }

    #[test]
    fn nodes_round_trip() {
        let dir = temp_dir("nodes-rt");
        let store = Store::new(&dir);
        let nodes = vec![sample_node("rt1"), sample_node("rt2")];
        store.save_nodes(&nodes).expect("save");
        let loaded = store.load_nodes();
        assert_eq!(loaded, nodes);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn settings_round_trip() {
        let dir = temp_dir("settings-rt");
        let store = Store::new(&dir);
        let settings = Settings {
            socks_port: 10801,
            current_node: Some("abc".into()),
            geo_asset_dir: Some(std::path::PathBuf::from("/opt/geo")),
            sysproxy: SysProxyPrefs {
                enabled: true,
                ..SysProxyPrefs::default()
            },
            ..Settings::default()
        };
        store.save_settings(&settings).expect("save");
        assert_eq!(store.load_settings(), settings);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn node_prefs_accept_missing_fields_and_deduplicate_ids() {
        let dir = temp_dir("prefs");
        let store = Store::new(&dir);
        assert_eq!(store.load_node_prefs(), NodePrefs::default());
        assert!(!store.node_prefs_path().exists());
        std::fs::write(
            store.node_prefs_path(),
            r#"{"favorites":["a","a"],"extra":1}"#,
        )
        .unwrap();
        let prefs = store.load_node_prefs();
        assert_eq!(prefs.favorites, HashSet::from(["a".to_owned()]));
        assert!(prefs.pinned.is_empty());
        assert!(store.take_corrupt_fallbacks().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_node_prefs_never_partially_load() {
        for bytes in [
            b"\xff".as_slice(),
            b"[]",
            br#"{"pinned":null}"#,
            br#"{"favorites":["a",42],"pinned":["b"]}"#,
        ] {
            let dir = temp_dir("invalid-prefs");
            let store = Store::new(&dir);
            std::fs::write(store.node_prefs_path(), bytes).unwrap();
            assert_eq!(store.load_node_prefs(), NodePrefs::default());
            let events = store.take_corrupt_fallbacks();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].file, ConfigFile::NodePrefs);
            assert!(matches!(events[0].cause, LoadFailure::InvalidContent));
            assert_eq!(
                std::fs::read(events[0].backup.as_ref().unwrap()).unwrap(),
                bytes
            );
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn node_prefs_backup_refuses_a_replacement_directory() {
        let dir = temp_dir("prefs-replaced");
        let store = Store::new(&dir);
        let path = store.node_prefs_path();
        std::fs::write(&path, "{").unwrap();
        store.load_or_backup(ConfigFile::NodePrefs, &path, |_| {
            std::fs::remove_file(&path).unwrap();
            std::fs::create_dir(&path).unwrap();
            None::<NodePrefs>
        });
        let event = store.take_corrupt_fallbacks().pop().unwrap();
        assert!(matches!(event.cause, LoadFailure::InvalidContent));
        assert!(event.backup.is_err());
        assert!(path.is_dir());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn dangling_node_prefs_link_is_not_a_missing_file() {
        let dir = temp_dir("prefs-link");
        let store = Store::new(&dir);
        std::os::unix::fs::symlink(dir.join("missing"), store.node_prefs_path()).unwrap();
        assert_eq!(store.load_node_prefs(), NodePrefs::default());
        let event = store.take_corrupt_fallbacks().pop().unwrap();
        assert!(matches!(event.cause, LoadFailure::Unreadable(_)));
        assert!(event.backup.is_err());
        assert!(store.node_prefs_path().is_symlink());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_files_return_defaults_without_backup() {
        let dir = temp_dir("missing");
        let store = Store::new(&dir);
        assert!(store.load_nodes().is_empty());
        assert_eq!(store.load_settings(), Settings::default());
        assert!(
            std::fs::read_dir(&dir).expect("dir").next().is_none(),
            "缺失文件不应产生备份"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn corrupt_fallbacks_are_reported_once_with_backup_path() {
        let dir = temp_dir("corrupt-events");
        let store = Store::new(&dir);
        assert!(store.take_corrupt_fallbacks().is_empty(), "正常启动无事件");
        std::fs::write(store.nodes_path(), "{ not json").expect("seed corrupt nodes");
        std::fs::write(store.settings_path(), "[]").expect("seed corrupt settings");
        let _ = store.load_nodes();
        let _ = store.load_settings();
        let events = store.take_corrupt_fallbacks();
        assert_eq!(events.len(), 2);
        for event in &events {
            assert!(matches!(event.cause, LoadFailure::InvalidContent));
            let backup = event.backup.as_ref().unwrap();
            assert!(backup.is_file());
            assert!(
                backup
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().contains(".corrupt-")),
                "备份路径应含 *.corrupt-<ns>：{:?}",
                event.backup
            );
        }
        assert!(store.take_corrupt_fallbacks().is_empty(), "事件只取走一次");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn vanished_source_does_not_produce_a_fictitious_backup() {
        let dir = temp_dir("vanished");
        let store = Store::new(&dir);
        let path = store.nodes_path();
        std::fs::write(&path, "invalid").unwrap();
        store.load_or_backup(ConfigFile::Nodes, &path, |_| {
            std::fs::remove_file(&path).unwrap();
            None::<Vec<Node>>
        });
        let event = store.take_corrupt_fallbacks().pop().unwrap();
        assert!(matches!(event.cause, LoadFailure::InvalidContent));
        assert_eq!(event.backup.unwrap_err().kind(), ErrorKind::NotFound);
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn corrupt_nodes_is_backed_up_and_returns_empty() {
        let dir = temp_dir("corrupt-nodes");
        let store = Store::new(&dir);
        std::fs::write(store.nodes_path(), "{ not json").expect("seed corrupt");
        assert!(store.load_nodes().is_empty(), "损坏 → 空表");
        let backups: Vec<_> = std::fs::read_dir(&dir)
            .expect("dir")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .collect();
        assert_eq!(backups.len(), 1, "应恰好一个备份文件");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn corrupt_settings_is_backed_up_and_returns_default() {
        let dir = temp_dir("corrupt-settings");
        let store = Store::new(&dir);
        std::fs::write(store.settings_path(), "[]").expect("seed corrupt");
        assert_eq!(store.load_settings(), Settings::default());
        let has_backup = std::fs::read_dir(&dir)
            .expect("dir")
            .filter_map(|e| e.ok())
            .any(|e| e.file_name().to_string_lossy().contains(".corrupt-"));
        assert!(has_backup);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn non_utf8_file_is_backed_up_and_reported() {
        let dir = temp_dir("corrupt-utf8");
        let store = Store::new(&dir);
        std::fs::write(store.nodes_path(), b"{\"name\":\"\xe4\xb8\"}").expect("seed torn write");
        assert!(store.load_nodes().is_empty(), "非 UTF-8 → 空表");
        let events = store.take_corrupt_fallbacks();
        assert_eq!(events.len(), 1, "非 UTF-8 必须记损坏事件");
        let backups: Vec<_> = std::fs::read_dir(&dir)
            .expect("dir")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .collect();
        assert_eq!(backups.len(), 1, "撕裂文件应留证备份");
        store.save_nodes(&[sample_node("utf8")]).expect("save");
        assert_eq!(store.load_nodes().len(), 1, "备份后可正常写回");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn unreadable_file_stays_protected_after_notification_and_permission_recovery() {
        let dir = temp_dir("corrupt-unreadable");
        let store = Store::new(&dir);
        std::fs::create_dir(store.nodes_path()).expect("用目录占位 nodes.json");
        assert!(store.load_nodes().is_empty(), "读不出 → 空表");
        let events = store.take_corrupt_fallbacks();
        assert_eq!(events.len(), 1, "读不出必须记事件");
        assert!(matches!(events[0].cause, LoadFailure::Unreadable(_)));
        assert!(events[0].backup.is_err());
        std::fs::remove_dir(store.nodes_path()).unwrap();
        std::fs::write(store.nodes_path(), b"[ ]").unwrap();
        assert!(
            store
                .clone()
                .save_nodes(&[sample_node("unreadable")])
                .is_err()
        );
        assert_eq!(std::fs::read(store.nodes_path()).unwrap(), b"[ ]");
        store.save_settings(&Settings::default()).unwrap();
        let reopened = Store::new(&dir);
        assert!(reopened.load_nodes().is_empty());
        reopened.save_nodes(&[sample_node("reopened")]).unwrap();
        assert_eq!(reopened.load_nodes().len(), 1);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn failed_backup_protects_restored_settings_after_events_are_taken() {
        let dir = temp_dir("blocked-settings");
        let store = Store::new(&dir);
        let path = store.settings_path();
        std::fs::write(&path, "{").unwrap();
        store.load_or_backup(ConfigFile::Settings, &path, |_| {
            std::fs::remove_file(&path).unwrap();
            None::<Settings>
        });
        assert!(store.take_corrupt_fallbacks()[0].backup.is_err());
        std::fs::write(&path, b"{ }").unwrap();
        assert!(store.save_settings(&Settings::default()).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"{ }");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn abandoned_preparation_never_publishes_or_leaves_a_copy() {
        let dir = temp_dir("abort");
        let path = dir.join("config.json");
        write_private(&path, b"old").unwrap();
        let candidate = PreparedWrite::new(&path, b"next").unwrap();
        assert_eq!(std::fs::read(candidate.path()).unwrap(), b"next");
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        drop(candidate);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn replacement_never_overwrites_an_unrelated_temporary_file() {
        let dir = temp_dir("replace");
        let path = dir.join("nodes.json");
        let unrelated = dir.join("nodes.tmp");
        std::fs::write(&unrelated, b"another writer").unwrap();
        write_private(&path, b"old").unwrap();
        write_private(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(std::fs::read(&unrelated).unwrap(), b"another writer");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_replacement_removes_only_its_own_staging_file() {
        let dir = temp_dir("failed-replace");
        let path = dir.join("settings.json");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("keep"), b"original").unwrap();
        assert!(write_private(&path, b"replacement").is_err());
        assert_eq!(std::fs::read(path.join("keep")).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn atomic_save_leaves_no_tmp_residue() {
        let dir = temp_dir("no-tmp");
        let store = Store::new(&dir);
        store.save_nodes(&[sample_node("tmp1")]).expect("save");
        store.save_settings(&Settings::default()).expect("save");
        let residue: Vec<_> = std::fs::read_dir(&dir)
            .expect("dir")
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().is_some_and(|ext| ext == "tmp"))
            .collect();
        assert!(residue.is_empty(), "不应残留 .tmp：{residue:?}");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn save_creates_missing_directory() {
        let root = temp_dir("mkdir");
        let dir = root.join("nested/deeper");
        let store = Store::new(&dir);
        store.save_nodes(&[sample_node("mkdir")]).expect("save");
        assert!(store.nodes_path().exists());
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn saved_json_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("private-json");
        let store = Store::new(&dir);
        store
            .save_nodes(&[sample_node("private")])
            .expect("save nodes");
        store
            .save_settings(&Settings::default())
            .expect("save settings");

        for path in [store.nodes_path(), store.settings_path()] {
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode & 0o600, 0o600, "{path:?} 应属主可读写");
            assert_eq!(mode & 0o077, 0, "{path:?} 不得向组/其他用户开放");
        }
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn write_private_is_owner_only_and_leaves_no_tmp() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("private-config");
        let path = dir.join("config.json");
        write_private(&path, br#"{"token":"x"}"#).expect("write");

        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode & 0o600, 0o600, "config.json 应属主可读写");
        assert_eq!(mode & 0o077, 0, "config.json 不得向组/其他用户开放");
        assert_eq!(
            std::fs::read(&path).expect("read"),
            br#"{"token":"x"}"#,
            "内容应原样写入"
        );
        assert!(
            !path.with_extension("tmp").exists(),
            "改名成功后不应残留 tmp"
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }
}
