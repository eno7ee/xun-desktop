use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use xrz_model::Settings;
use xrz_model::geo::{GeoAssets, GeoFile};
use xrz_model::store::PreparedWrite;

const GEO_DIR: &str = "geo";
const SETTINGS_FILE: &str = "settings.json";
pub(crate) const STARTER: &[u8] = include_bytes!("../../../../resources/geo/geosite.dat");

pub(crate) fn is_starter(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() == STARTER.len() as u64)
        && fs::read(path).is_ok_and(|bytes| bytes == STARTER)
}

pub(crate) fn stage_bundled_site(dir: &Path) -> Result<bool, String> {
    if is_starter(&dir.join("geosite.dat")) {
        return Ok(false);
    }
    xrz_model::write_private(&dir.join("geosite.dat.part"), STARTER)
        .map_err(|_| "无法写入内置域名库，请检查目录权限".to_owned())?;
    Ok(true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Outcome {
    Skipped,
    Imported,
    Failed(String),
}

pub(super) fn import_if_fresh_from(data_dir: &Path, source: Option<&Path>) -> Outcome {
    if !is_fresh(data_dir) {
        return Outcome::Skipped;
    }
    let Some(source) = source.map(Path::to_path_buf).or_else(bundled_geo_dir) else {
        return Outcome::Skipped;
    };
    import_from(data_dir, &source)
}

fn is_fresh(data_dir: &Path) -> bool {
    match fs::symlink_metadata(data_dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Ok(metadata) if metadata.file_type().is_dir() => fs::read_dir(data_dir)
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(false),
        _ => false,
    }
}

fn bundled_geo_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    geo_dir_from_exe(&exe, cfg!(target_os = "macos"))
}

fn geo_dir_from_exe(exe: &Path, macos: bool) -> Option<PathBuf> {
    let exe_dir = exe.parent()?;
    if !macos {
        return Some(exe_dir.join("bin").join(GEO_DIR));
    }
    if exe.file_name() != Some(OsStr::new("XUNDesktop"))
        || exe_dir.file_name() != Some(OsStr::new("MacOS"))
    {
        return None;
    }
    let contents = exe_dir.parent()?;
    if contents.file_name() != Some(OsStr::new("Contents")) {
        return None;
    }
    let app = contents.parent()?;
    if app.extension() != Some(OsStr::new("app")) {
        return None;
    }
    Some(contents.join("Resources").join(GEO_DIR))
}

fn import_from(data_dir: &Path, source: &Path) -> Outcome {
    match fs::symlink_metadata(source) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Outcome::Skipped,
        Err(_) => return Outcome::Failed("无法读取随包 geo 目录".to_owned()),
        Ok(metadata) if !metadata.file_type().is_dir() => {
            return Outcome::Failed("随包 geo 目录无效".to_owned());
        }
        Ok(_) => {}
    }
    let files: &[GeoFile] = if is_starter(&source.join("geosite.dat"))
        && fs::symlink_metadata(source.join("geoip.dat"))
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        &[GeoFile::GeoSite]
    } else {
        &[GeoFile::GeoSite, GeoFile::GeoIp]
    };
    for &file in files {
        if !is_nonempty_file(&source.join(file.file_name())) {
            return Outcome::Failed(format!("随包 geo 资产无效：{}", file.file_name()));
        }
    }
    let assets = GeoAssets::load(source);
    for &file in files {
        if !assets.readable(file) {
            return Outcome::Failed(format!("随包 geo 资产无法识别：{}", file.file_name()));
        }
    }
    let mut contents = Vec::new();
    for &file in files {
        match fs::read(source.join(file.file_name())) {
            Ok(bytes) if !bytes.is_empty() && (files.len() == 2 || bytes == STARTER) => {
                contents.push((file, bytes))
            }
            Ok(_) => {
                return Outcome::Failed(format!("随包 geo 资产无效：{}", file.file_name()));
            }
            Err(error) => {
                return Outcome::Failed(format!(
                    "读取随包 geo 资产失败：{}",
                    crate::io_copy::reason(&error)
                ));
            }
        }
    }
    let geo_dir = data_dir.join(GEO_DIR);
    let settings = Settings {
        geo_asset_dir: Some(geo_dir.clone()),
        ..Settings::default()
    };
    let Ok(settings_bytes) = serde_json::to_vec_pretty(&settings) else {
        return Outcome::Failed("无法生成 geo 目录设置".to_owned());
    };
    let mut staged = Vec::new();
    for (file, bytes) in &contents {
        let stage_target = data_dir.join(format!(".bundled-{}", file.file_name()));
        match PreparedWrite::new(&stage_target, bytes) {
            Ok(prepared) => staged.push((*file, prepared)),
            Err(error) => {
                return Outcome::Failed(format!(
                    "准备 geo 资产失败：{}",
                    crate::io_copy::reason(&error)
                ));
            }
        }
    }
    let settings_stage = data_dir.join(".bundled-settings.json");
    let settings_write = match PreparedWrite::new(&settings_stage, &settings_bytes) {
        Ok(prepared) => prepared,
        Err(error) => {
            return Outcome::Failed(format!(
                "准备 geo 目录设置失败：{}",
                crate::io_copy::reason(&error)
            ));
        }
    };
    match create_geo_dir(&geo_dir) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Outcome::Skipped;
        }
        Err(error) => {
            return Outcome::Failed(format!(
                "创建 geo 目录失败：{}",
                crate::io_copy::reason(&error)
            ));
        }
    }
    let mut created = Vec::new();
    for (file, prepared) in &staged {
        let dest = geo_dir.join(file.file_name());
        match fs::hard_link(prepared.path(), &dest) {
            Ok(()) => created.push(dest),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                cleanup_geo(&geo_dir, &created);
                return Outcome::Skipped;
            }
            Err(error) => {
                cleanup_geo(&geo_dir, &created);
                return Outcome::Failed(format!(
                    "写入 geo 资产失败：{}",
                    crate::io_copy::reason(&error)
                ));
            }
        }
    }
    match fs::hard_link(settings_write.path(), data_dir.join(SETTINGS_FILE)) {
        Ok(()) => Outcome::Imported,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            cleanup_geo(&geo_dir, &created);
            Outcome::Skipped
        }
        Err(error) => {
            cleanup_geo(&geo_dir, &created);
            Outcome::Failed(format!(
                "保存 geo 目录设置失败：{}",
                crate::io_copy::reason(&error)
            ))
        }
    }
}

fn is_nonempty_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_file() && metadata.len() > 0)
        .unwrap_or(false)
}

fn create_geo_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder.create(path)
    }
    #[cfg(not(unix))]
    {
        fs::DirBuilder::new().create(path)
    }
}

fn cleanup_geo(geo_dir: &Path, created: &[PathBuf]) {
    for path in created {
        let _ = fs::remove_file(path);
    }
    let _ = fs::remove_dir(geo_dir);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::DataStore;
    use nsh_core::prelude::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    use xrz_model::{Node, Store, assemble_with_nodes};

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "xrz-bundled-geo-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        fs::create_dir_all(&root).expect("mkdir root");
        root
    }

    fn geo_dat(names: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for name in names {
            let mut entry = vec![0x0a, name.len() as u8];
            entry.extend_from_slice(name.as_bytes());
            out.push(0x0a);
            out.push(entry.len() as u8);
            out.extend_from_slice(&entry);
        }
        out
    }

    fn write_bundle(source: &Path, geosite: Option<&[u8]>, geoip: Option<&[u8]>) {
        fs::create_dir_all(source).expect("mkdir source");
        if let Some(bytes) = geosite {
            fs::write(source.join("geosite.dat"), bytes).expect("write geosite");
        }
        if let Some(bytes) = geoip {
            fs::write(source.join("geoip.dat"), bytes).expect("write geoip");
        }
    }

    fn test_node() -> Node {
        Node {
            id: "node-1".to_owned(),
            name: "节点".to_owned(),
            address: "127.0.0.1".to_owned(),
            port: 443,
            uuid: "b831381d-6324-4d53-ad4f-8cda48b30811".to_owned(),
            flow: xrz_share::Flow::None,
            network: xrz_share::Network::Tcp,
            security: xrz_share::Security::None,
            reality: None,
            tls: None,
            transport: None,
            note: None,
        }
    }

    #[test]
    fn bundled_dir_follows_each_platform_layout() {
        assert_eq!(
            geo_dir_from_exe(&Path::new("XUN Desktop").join("XUN Desktop.exe"), false),
            Some(Path::new("XUN Desktop").join("bin").join("geo"))
        );
        assert_eq!(
            geo_dir_from_exe(&Path::new("xun-desktop").join("XUNDesktop"), false),
            Some(Path::new("xun-desktop").join("bin").join("geo"))
        );
        let app = Path::new("XUN Desktop.app");
        let mac_exe = app.join("Contents").join("MacOS").join("XUNDesktop");
        assert_eq!(
            geo_dir_from_exe(&mac_exe, true),
            Some(app.join("Contents").join("Resources").join("geo"))
        );
        assert!(
            geo_dir_from_exe(&app.join("Contents").join("MacOS").join("other"), true).is_none()
        );
        assert!(geo_dir_from_exe(Path::new("XUNDesktop"), true).is_none());
    }

    #[test]
    fn fresh_import_copies_assets_and_saves_geo_dir_across_restart() {
        let root = temp_root("normal");
        let data_dir = root.join("data");
        let source = root.join("XUN Desktop").join("bin").join("geo");
        let site = geo_dat(&["cn", "openai"]);
        let ip = geo_dat(&["private", "cn"]);
        write_bundle(&source, Some(site.as_slice()), Some(ip.as_slice()));

        assert_eq!(
            import_if_fresh_from(&data_dir, Some(&source)),
            Outcome::Imported
        );
        assert_eq!(fs::read(data_dir.join("geo/geosite.dat")).unwrap(), site);
        assert_eq!(fs::read(data_dir.join("geo/geoip.dat")).unwrap(), ip);
        assert_eq!(fs::read(source.join("geosite.dat")).unwrap(), site);

        let geo_dir = data_dir.join("geo");
        let saved = Store::new(&data_dir).load_settings();
        assert_eq!(saved.geo_asset_dir.as_deref(), Some(geo_dir.as_path()));
        let assets = GeoAssets::load(saved.geo_asset_dir.as_deref().expect("geo dir"));
        assert_eq!(assets.contains(GeoFile::GeoSite, "openai"), Some(true));
        assert_eq!(assets.contains(GeoFile::GeoIp, "private"), Some(true));

        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let data = DataStore::open_in(&data_dir);
            assert_eq!(data.settings().geo_asset_dir, Some(geo_dir.clone()));
            assert!(data.bundled_geo_failure().is_none());
            let nodes = data.nodes();
            let cfg = assemble_with_nodes(Some(&test_node()), &data.settings(), nodes.as_slice())
                .expect("assemble");
            assert_eq!(
                cfg.json["routing"]["geoAssetDir"],
                geo_dir.to_string_lossy().as_ref()
            );
        });

        let changed = root.join("changed");
        let changed_site = geo_dat(&["telegram"]);
        write_bundle(&changed, Some(changed_site.as_slice()), Some(ip.as_slice()));
        assert_eq!(
            import_if_fresh_from(&data_dir, Some(&changed)),
            Outcome::Skipped
        );
        assert_eq!(fs::read(data_dir.join("geo/geosite.dat")).unwrap(), site);
        assert_eq!(Store::new(&data_dir).load_settings(), saved);
        let mut entries: Vec<String> = fs::read_dir(&data_dir)
            .expect("read data dir")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        entries.sort();
        assert_eq!(entries.join(","), "geo,settings.json");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn starter_import_is_offline_complete_and_does_not_need_geoip() {
        let root = temp_root("starter");
        let data = root.join("new");
        let source = root.join("source");
        write_bundle(&source, Some(STARTER), None);
        assert_eq!(
            import_if_fresh_from(&data, Some(&source)),
            Outcome::Imported
        );
        let geo = data.join("geo");
        assert!(is_starter(&geo.join("geosite.dat")));
        assert!(!geo.join("geoip.dat").exists());
        let assets = GeoAssets::load(&geo);
        for rule in xrz_model::RULE_PRESETS
            .iter()
            .flat_map(|preset| preset.rules)
        {
            if let Some(name) = rule.pattern.strip_prefix("geosite:") {
                assert_eq!(
                    assets.contains(GeoFile::GeoSite, name),
                    Some(true),
                    "{name}"
                );
            }
        }
        assert_eq!(assets.search_sites("广告"), ["category-ads-all"]);
        assert_eq!(assets.search_sites("git"), ["github"]);
        assert_eq!(import_if_fresh_from(&data, Some(&source)), Outcome::Skipped);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn broken_bundle_fails_without_partial_copy_or_settings() {
        let root = temp_root("broken");
        let empty: &[u8] = &[];
        let bad: &[u8] = b"not protobuf";
        fn invalid_case(root: &Path, tag: &str, setup: impl FnOnce(&Path)) {
            let data_dir = root.join(format!("data-{tag}"));
            let source = root.join(format!("geo-{tag}"));
            setup(&source);
            assert!(matches!(
                import_if_fresh_from(&data_dir, Some(&source)),
                Outcome::Failed(_)
            ));
            assert!(!data_dir.exists(), "{tag} 失败不应留下文件");
        }
        invalid_case(&root, "missing-geosite", |source| {
            let ip = geo_dat(&["private"]);
            write_bundle(source, None, Some(ip.as_slice()));
        });
        invalid_case(&root, "missing-geoip", |source| {
            let site = geo_dat(&["cn"]);
            write_bundle(source, Some(site.as_slice()), None);
        });
        invalid_case(&root, "empty-geosite", |source| {
            let ip = geo_dat(&["private"]);
            write_bundle(source, Some(empty), Some(ip.as_slice()));
        });
        invalid_case(&root, "unreadable-geosite", |source| {
            let ip = geo_dat(&["private"]);
            write_bundle(source, Some(bad), Some(ip.as_slice()));
        });
        #[cfg(unix)]
        invalid_case(&root, "symlink-geosite", |source| {
            let target = root.join("real-geosite");
            fs::write(&target, geo_dat(&["cn"])).expect("write target");
            let ip = geo_dat(&["private"]);
            write_bundle(source, None, Some(ip.as_slice()));
            std::os::unix::fs::symlink(&target, source.join("geosite.dat")).expect("symlink");
        });
        let missing_data = root.join("data-absent-source");
        assert_eq!(
            import_if_fresh_from(&missing_data, Some(&root.join("absent"))),
            Outcome::Skipped
        );
        assert!(!missing_data.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_import_is_reported_without_writing_defaults() {
        let root = temp_root("notice");
        let data_dir = root.join("data");
        let source = root.join("geo");
        let site = geo_dat(&["cn"]);
        write_bundle(&source, Some(site.as_slice()), None);
        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let data = DataStore::open_in_with_bundle(&data_dir, Some(&source));
            let reason = data.bundled_geo_failure().expect("应记录导入失败原因");
            assert!(reason.contains("geoip.dat"), "{reason}");
            assert_eq!(data.settings(), Settings::default());
            assert!(data.nodes().is_empty());
        });
        assert!(!data_dir.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn existing_directories_settings_and_user_files_are_untouched() {
        let root = temp_root("existing");
        let source = root.join("bundle");
        let site = geo_dat(&["cn"]);
        let ip = geo_dat(&["private"]);
        write_bundle(&source, Some(site.as_slice()), Some(ip.as_slice()));

        let downloaded = root.join("downloaded");
        fs::create_dir_all(downloaded.join("geo")).expect("mkdir geo");
        fs::write(downloaded.join("geo/geosite.dat"), b"old-site").expect("seed site");
        assert_eq!(
            import_if_fresh_from(&downloaded, Some(&source)),
            Outcome::Skipped
        );
        assert_eq!(
            fs::read(downloaded.join("geo/geosite.dat")).unwrap(),
            b"old-site"
        );
        assert!(!downloaded.join("geo/geoip.dat").exists());
        assert!(!downloaded.join("settings.json").exists());

        let configured = root.join("configured");
        fs::create_dir_all(&configured).expect("mkdir configured");
        let saved = Settings {
            accent: "custom".to_owned(),
            ..Settings::default()
        };
        Store::new(&configured)
            .save_settings(&saved)
            .expect("save settings");
        let before = fs::read(configured.join("settings.json")).expect("read settings");
        assert_eq!(
            import_if_fresh_from(&configured, Some(&source)),
            Outcome::Skipped
        );
        assert_eq!(
            fs::read(configured.join("settings.json")).expect("read settings"),
            before
        );
        assert!(!configured.join("geo").exists());

        let corrupt = root.join("corrupt");
        fs::create_dir_all(&corrupt).expect("mkdir corrupt");
        fs::write(corrupt.join("settings.json"), b"[]").expect("seed corrupt");
        assert_eq!(
            import_if_fresh_from(&corrupt, Some(&source)),
            Outcome::Skipped
        );
        assert_eq!(fs::read(corrupt.join("settings.json")).unwrap(), b"[]");
        assert!(!corrupt.join("geo").exists());

        let user = root.join("user");
        fs::create_dir_all(&user).expect("mkdir user");
        fs::write(user.join("node-prefs.json"), b"{}").expect("seed user file");
        assert_eq!(import_if_fresh_from(&user, Some(&source)), Outcome::Skipped);
        assert_eq!(fs::read(user.join("node-prefs.json")).unwrap(), b"{}");
        assert!(!user.join("geo").exists());
        assert!(!user.join("settings.json").exists());

        #[cfg(unix)]
        {
            let linked = root.join("linked");
            fs::create_dir_all(&linked).expect("mkdir linked");
            std::os::unix::fs::symlink(linked.join("missing"), linked.join("geo"))
                .expect("broken geo link");
            assert_eq!(
                import_if_fresh_from(&linked, Some(&source)),
                Outcome::Skipped
            );
            assert!(
                fs::symlink_metadata(linked.join("geo"))
                    .expect("link metadata")
                    .file_type()
                    .is_symlink()
            );
            assert!(!linked.join("settings.json").exists());

            let settings_linked = root.join("settings-linked");
            fs::create_dir_all(&settings_linked).expect("mkdir settings linked");
            std::os::unix::fs::symlink(
                settings_linked.join("missing"),
                settings_linked.join("settings.json"),
            )
            .expect("broken settings link");
            assert_eq!(
                import_if_fresh_from(&settings_linked, Some(&source)),
                Outcome::Skipped
            );
            assert!(
                fs::symlink_metadata(settings_linked.join("settings.json"))
                    .expect("link metadata")
                    .file_type()
                    .is_symlink()
            );
            assert!(!settings_linked.join("geo").exists());
        }
        let _ = fs::remove_dir_all(&root);
    }
}
