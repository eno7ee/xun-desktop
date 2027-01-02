use crate::common;

use crate::common::EnvGuard;
use std::sync::Mutex;
use std::time::Duration;

use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

const VALID_SITE: &[u8] = b"\x0a\x0c\x0a\x02CN\x12\x06\x08\x02\x12\x02cn";
const VALID_IP: &[u8] = b"\x0a\x0e\x0a\x02CN\x12\x08\x0a\x04\xc0\x00\x02\x00\x10\x18";

fn asset_bytes(name: &str) -> &'static [u8] {
    match name {
        "geosite.dat" => VALID_SITE,
        "geoip.dat" => VALID_IP,
        _ => panic!("unexpected asset: {name}"),
    }
}

fn supplemented_site() -> Vec<u8> {
    let starter = include_bytes!("../../../../resources/geo/geosite.dat");
    [
        VALID_SITE,
        xrz_model::GeoAssets::site_section(starter, "midjourney").unwrap(),
    ]
    .concat()
}

fn fake_downloader_writes_files() -> xrz_app::geo_manager::Downloader {
    std::sync::Arc::new(|_endpoint, _asset_url, _checksum, asset, dest, progress| {
        std::fs::create_dir_all(dest).expect("mkdir geo dir");
        let part_path = dest.join(format!("{asset}.part"));
        std::fs::write(&part_path, asset_bytes(asset)).expect("write fake geo asset");
        let received = 12;
        let cancelled = !(progress(xrz_app::update::Progress {
            received,
            total: Some(received),
        }));
        if cancelled {
            return Err("已取消".to_owned());
        }
        Ok(())
    })
}

struct DownloaderGuard;

impl Drop for DownloaderGuard {
    fn drop(&mut self) {
        xrz_app::geo_manager::clear_downloader();
    }
}

fn start_kernel_settings() -> Headless {
    let root = super::section_root(super::SettingsSection::Kernel);
    desktop_viewport(Headless::start(EngineConfig::new(root)).unwrap())
}

fn assert_custom_geo_saved(data_dir: &std::path::Path) {
    let geo = data_dir.join("geo");
    assert_eq!(std::fs::read(geo.join("geosite.dat")).unwrap(), VALID_SITE);
    assert_eq!(std::fs::read(geo.join("geoip.dat")).unwrap(), VALID_IP);
    let meta = xrz_app::geo_manager::read_meta(&geo).expect("两份规则库应记录相同的更新来源和时间");
    assert_eq!(meta.source, "自定义");
}

fn desktop_viewport(mut app: Headless) -> Headless {
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(xrz_app::DESKTOP_WINDOW_SIZE.0 as f32),
        nsh_core::Points(xrz_app::DESKTOP_WINDOW_SIZE.1 as f32),
    ))
    .unwrap();
    app
}

fn recording_downloader() -> (
    xrz_app::geo_manager::Downloader,
    std::sync::Arc<Mutex<Vec<String>>>,
) {
    let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
    let captured = seen.clone();
    let downloader: xrz_app::geo_manager::Downloader = std::sync::Arc::new(
        move |_endpoint, asset_url, checksum_url, asset, dest, progress| {
            captured
                .lock()
                .expect("capture")
                .push(format!("{asset_url} {checksum_url}"));
            std::fs::create_dir_all(dest).expect("mkdir geo dir");
            let part_path = dest.join(format!("{asset}.part"));
            std::fs::write(&part_path, asset_bytes(asset)).expect("write fake geo asset");
            let received = 12;
            let cancelled = !(progress(xrz_app::update::Progress {
                received,
                total: Some(received),
            }));
            if cancelled {
                return Err("已取消".to_owned());
            }
            Ok(())
        },
    );
    (downloader, seen)
}

fn assert_geo_selection(app: &Headless, selected: &str) {
    for source in ["Loyalsoldier", "MetaCubeX", "自定义"] {
        let state = app
            .screen()
            .accessibility_state(&format!("label:geo 来源：{source}"))
            .unwrap();
        let expected = if source == selected {
            nsh_core::Checked::True
        } else {
            nsh_core::Checked::False
        };
        assert_eq!(state.checked, Some(expected), "geo 来源：{source}");
    }
}

#[test]
fn custom_geo_source_rejects_http_and_invalid_without_saving() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _port) = common::preset_data_dir("geo-source-validation", &[]);
    let store = xrz_model::Store::new(&data_dir);
    let (downloader, seen) = recording_downloader();
    xrz_app::geo_manager::set_downloader(downloader);
    let _downloader = DownloaderGuard;

    let mut app = start_kernel_settings();
    app.wait_for_within("text:更新来源", Duration::from_secs(10))
        .unwrap();

    app.press("label:geo 来源：自定义").unwrap();
    app.wait_for_within("id:geo-source-url", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/链接尚不完整，未保存/", Duration::from_secs(5))
        .unwrap();
    assert_geo_selection(&app, "自定义");
    assert!(!app.screen().enabled("保存来源").unwrap());

    app.type_text("id:geo-source-url", "http://mirror.example.com/geo/")
        .unwrap();
    app.wait_for_within("text:/需使用 HTTPS/", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:geo-source-url").unwrap(),
        Some("http://mirror.example.com/geo/")
    );
    assert!(!app.screen().enabled("保存来源").unwrap());
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::Loyalsoldier
    );

    app.press("全部更新").unwrap();
    app.wait_for_within("text:/先补全并保存自定义 geo 链接/", Duration::from_secs(5))
        .unwrap();
    assert!(seen.lock().expect("capture").is_empty());
    assert_eq!(store.load_settings().geo_asset_dir, None);

    app.clear("id:geo-source-url").unwrap();
    app.type_text("id:geo-source-url", "https://mirror.example.com /geo/")
        .unwrap();
    app.wait_for_within("text:/链接格式无效/", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:geo-source-url").unwrap(),
        Some("https://mirror.example.com /geo/")
    );
    assert!(!app.screen().enabled("保存来源").unwrap());
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::Loyalsoldier
    );

    app.press("label:geo 来源：MetaCubeX").unwrap();
    app.wait_for_gone("id:geo-source-url-error", Duration::from_secs(5))
        .unwrap();
    assert_geo_selection(&app, "MetaCubeX");
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::MetaCubeX
    );

    app.press("label:geo 来源：自定义").unwrap();
    app.wait_for_within("text:/链接格式无效/", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:geo-source-url").unwrap(),
        Some("https://mirror.example.com /geo/")
    );
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::MetaCubeX
    );

    app.clear("id:geo-source-url").unwrap();
    app.type_text("id:geo-source-url", "https://mirror.example.com/geo/")
        .unwrap();
    app.wait_for_within("text:/链接已修改，未保存/", Duration::from_secs(5))
        .unwrap();
    assert!(app.screen().enabled("保存来源").unwrap());
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::MetaCubeX
    );

    app.press("全部更新").unwrap();
    assert!(seen.lock().expect("capture").is_empty());
    assert_eq!(store.load_settings().geo_asset_dir, None);

    app.set_environment("放大规则库提示", |env| env.font_scale = 1.5)
        .unwrap();
    let files = |app: &Headless| app.screen().layout("id:geo-files").unwrap().unwrap().bounds;
    let before = files(&app);
    app.press("保存来源").unwrap();
    common::wait_enabled(&mut app, "保存来源", false, "保存来源后应禁用");
    app.wait_for_gone("id:geo-source-url-error", Duration::from_secs(5))
        .unwrap();
    assert_eq!(files(&app), before);
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::Custom {
            url: "https://mirror.example.com/geo/".to_owned(),
        }
    );

    app.press("全部更新").unwrap();
    app.wait_for_within("text:/已更新 · /", Duration::from_secs(10))
        .unwrap();
    assert_custom_geo_saved(&data_dir);
    let urls = seen.lock().expect("capture").clone();
    assert_eq!(
        urls,
        vec![
            "https://mirror.example.com/geo/geosite.dat https://mirror.example.com/geo/geosite.dat.sha256sum",
            "https://mirror.example.com/geo/geoip.dat https://mirror.example.com/geo/geoip.dat.sha256sum",
        ]
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn invalid_or_unsaved_custom_draft_blocks_download_instead_of_using_saved_old_source() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _port) = common::preset_data_dir("geo-source-old", &[]);
    let store = xrz_model::Store::new(&data_dir);
    let mut settings = store.load_settings();
    settings.geo_source = xrz_model::geo::GeoSource::Custom {
        url: "https://old.example.com/geo".to_owned(),
    };
    store.save_settings(&settings).expect("保存旧源设置");
    let (downloader, seen) = recording_downloader();
    xrz_app::geo_manager::set_downloader(downloader);
    let _downloader = DownloaderGuard;

    let mut app = start_kernel_settings();
    app.wait_for_within("id:geo-source-url", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:geo-source-url").unwrap(),
        Some("https://old.example.com/geo")
    );
    assert!(!app.screen().enabled("保存来源").unwrap());

    app.clear("id:geo-source-url").unwrap();
    app.type_text("id:geo-source-url", "http://new.example.com/geo")
        .unwrap();
    app.wait_for_within("text:/需使用 HTTPS/", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::Custom {
            url: "https://old.example.com/geo".to_owned(),
        }
    );

    app.press("全部更新").unwrap();
    app.wait_for_within("text:/先补全并保存自定义 geo 链接/", Duration::from_secs(5))
        .unwrap();
    assert!(seen.lock().expect("capture").is_empty());
    assert_eq!(store.load_settings().geo_asset_dir, None);

    app.clear("id:geo-source-url").unwrap();
    app.type_text("id:geo-source-url", "https://new.example.com/geo/")
        .unwrap();
    app.wait_for_within("text:/链接已修改，未保存/", Duration::from_secs(5))
        .unwrap();
    assert!(app.screen().enabled("保存来源").unwrap());
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::Custom {
            url: "https://old.example.com/geo".to_owned(),
        }
    );

    app.press("全部更新").unwrap();
    assert!(seen.lock().expect("capture").is_empty());
    assert_eq!(store.load_settings().geo_asset_dir, None);

    app.press("label:geo 来源：MetaCubeX").unwrap();
    app.wait_for_gone("id:geo-source-url-error", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::MetaCubeX
    );

    app.press("label:geo 来源：自定义").unwrap();
    app.wait_for_within("text:/链接已修改，未保存/", Duration::from_secs(5))
        .unwrap();
    assert!(app.screen().enabled("保存来源").unwrap());
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::MetaCubeX
    );

    app.press("全部更新").unwrap();
    assert!(seen.lock().expect("capture").is_empty());
    assert_eq!(store.load_settings().geo_asset_dir, None);

    app.press("保存来源").unwrap();
    common::wait_enabled(&mut app, "保存来源", false, "保存来源后应禁用");
    app.wait_for_gone("id:geo-source-url-error", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::Custom {
            url: "https://new.example.com/geo/".to_owned(),
        }
    );

    app.press("全部更新").unwrap();
    app.wait_for_within("text:/已更新 · /", Duration::from_secs(10))
        .unwrap();
    assert_custom_geo_saved(&data_dir);
    let urls = seen.lock().expect("capture").clone();
    assert_eq!(
        urls,
        vec![
            "https://new.example.com/geo/geosite.dat https://new.example.com/geo/geosite.dat.sha256sum",
            "https://new.example.com/geo/geoip.dat https://new.example.com/geo/geoip.dat.sha256sum",
        ]
    );
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn routing_geo_download_rejects_an_unsaved_directory_without_overwriting_saved_assets() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("geo-dir-cross-section", &[]);
    let store = xrz_model::Store::new(&dir);
    let mut settings = store.load_settings();
    let saved = dir.join("saved");
    std::fs::create_dir_all(&saved).unwrap();
    std::fs::write(saved.join("geosite.dat"), b"original").unwrap();
    settings.geo_asset_dir = Some(saved.clone());
    store.save_settings(&settings).unwrap();
    let (downloader, seen) = recording_downloader();
    xrz_app::geo_manager::set_downloader(downloader);
    let _downloader = DownloaderGuard;
    let mut app = common::manual_ui(Root::of::<xrz_app::settings_window::SettingsPreview>());
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(760.),
        nsh_core::Points(600.),
    ))
    .unwrap();
    let timeout = Duration::from_secs(5);
    app.wait_for_within("id:settings-nav-item-kernel", timeout)
        .unwrap();
    app.press("id:settings-nav-item-kernel").unwrap();
    app.wait_for_within("id:geo-dir", timeout).unwrap();
    app.clear("id:geo-dir").unwrap();
    app.type_text("id:geo-dir", &dir.to_string_lossy()).unwrap();
    app.press("id:settings-nav-item-routing").unwrap();
    app.press("从预设添加").unwrap();
    app.wait_for_within("id:routing-geo-toggle", timeout)
        .unwrap();
    app.press("id:routing-geo-toggle").unwrap();
    app.wait_for_within("全部更新", timeout).unwrap();
    app.press("全部更新").unwrap();
    app.wait_for_within("text:/先保存 geo 资产目录/", timeout)
        .unwrap();
    assert!(seen.lock().unwrap().is_empty());
    assert_eq!(
        std::fs::read(saved.join("geosite.dat")).unwrap(),
        b"original"
    );
    assert_eq!(store.load_settings().geo_asset_dir, Some(saved));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn geo_completion_after_directory_change_does_not_report_success_for_new_target() {
    finish_after_directory_change(false);
}

#[test]
fn geo_partial_update_of_previous_directory_is_still_reported() {
    finish_after_directory_change(true);
}

fn finish_after_directory_change(partial: bool) {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("geo-dir-in-flight", &[]);
    if partial {
        std::fs::create_dir_all(dir.join("geo/geoip.dat")).unwrap();
    }
    let (release, wait) = std::sync::mpsc::channel();
    let wait = Mutex::new(wait);
    let downloader = fake_downloader_writes_files();
    xrz_app::geo_manager::set_downloader(std::sync::Arc::new(
        move |endpoint, url, checksum, file, target, progress| {
            if file == "geosite.dat" {
                wait.lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap();
            }
            downloader(endpoint, url, checksum, file, target, progress)
        },
    ));
    let _downloader = DownloaderGuard;
    let mut app = start_kernel_settings();
    let timeout = Duration::from_secs(5);
    app.wait_for_within("全部更新", timeout).unwrap();
    app.press("全部更新").unwrap();
    app.wait_for_within("取消下载", timeout).unwrap();
    app.clear("id:geo-dir").unwrap();
    app.type_text("id:geo-dir", &dir.to_string_lossy()).unwrap();
    app.press("保存").unwrap();
    app.wait_for_within("text:资产目录已保存", timeout).unwrap();
    release.send(()).unwrap();
    app.wait_for_within("全部更新", timeout).unwrap();
    if partial {
        app.wait_for_within("text:/原目录的 geo 资产只更新了一部分/", timeout)
            .unwrap();
        assert!(
            !app.screen()
                .matches("text:/geosite.dat 已更新，geoip.dat 未换/")
                .unwrap()
        );
    }
    assert!(dir.join("geo/geosite.dat").is_file());
    assert!(!dir.join("geosite.dat").exists());
    assert!(!app.screen().matches("text:/已更新 · /").unwrap());
    assert!(!app.screen().matches("text:/geo 资产已更新/").unwrap());
    assert_eq!(
        xrz_model::Store::new(&dir).load_settings().geo_asset_dir,
        Some(dir.clone())
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn routing_geo_download_blocks_invalid_and_unsaved_custom_draft() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _port) = common::preset_data_dir("geo-source-cross-section", &[]);
    let store = xrz_model::Store::new(&data_dir);
    let (downloader, seen) = recording_downloader();
    xrz_app::geo_manager::set_downloader(downloader);
    let _downloader = DownloaderGuard;

    let mut app = common::manual_ui(Root::of::<xrz_app::settings_window::SettingsPreview>());
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(760.0),
        nsh_core::Points(600.0),
    ))
    .unwrap();
    app.wait_for_within("id:settings-nav-item-kernel", Duration::from_secs(10))
        .unwrap();
    app.press("id:settings-nav-item-kernel").unwrap();
    app.wait_for_within("text:更新来源", Duration::from_secs(10))
        .unwrap();

    app.press("label:geo 来源：自定义").unwrap();
    app.wait_for_within("id:geo-source-url", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:geo-source-url", "http://mirror.example.com/geo/")
        .unwrap();
    app.wait_for_within("text:/需使用 HTTPS/", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::Loyalsoldier
    );

    app.press("id:settings-nav-item-routing").unwrap();
    app.press("从预设添加").unwrap();
    app.wait_for_within("id:routing-geo-toggle", Duration::from_secs(10))
        .unwrap();
    app.press("id:routing-geo-toggle").unwrap();
    app.wait_for_within("text:全部更新", Duration::from_secs(5))
        .unwrap();
    app.press("全部更新").unwrap();
    app.wait_for_within("text:/先补全并保存自定义 geo 链接/", Duration::from_secs(5))
        .unwrap();
    assert!(seen.lock().expect("capture").is_empty());
    assert_eq!(store.load_settings().geo_asset_dir, None);

    app.press("id:settings-nav-item-kernel").unwrap();
    app.wait_for_within("id:geo-source-url", Duration::from_secs(10))
        .unwrap();
    app.clear("id:geo-source-url").unwrap();
    app.type_text("id:geo-source-url", "https://mirror.example.com/geo/")
        .unwrap();
    app.wait_for_within("text:/链接已修改，未保存/", Duration::from_secs(5))
        .unwrap();
    assert!(app.screen().enabled("保存来源").unwrap());
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::Loyalsoldier
    );

    app.press("id:settings-nav-item-routing").unwrap();
    app.press("从预设添加").unwrap();
    app.wait_for_within("id:routing-geo-toggle", Duration::from_secs(10))
        .unwrap();
    app.press("id:routing-geo-toggle").unwrap();
    app.wait_for_within("text:全部更新", Duration::from_secs(5))
        .unwrap();
    app.press("全部更新").unwrap();
    app.wait_for_within("text:/链接已修改，未保存/", Duration::from_secs(5))
        .unwrap();
    assert!(seen.lock().expect("capture").is_empty());
    assert_eq!(store.load_settings().geo_asset_dir, None);

    app.press("id:settings-nav-item-kernel").unwrap();
    app.wait_for_within("id:geo-source-url", Duration::from_secs(10))
        .unwrap();
    app.press("保存来源").unwrap();
    common::wait_enabled(&mut app, "保存来源", false, "保存来源后应禁用");
    assert_eq!(
        store.load_settings().geo_source,
        xrz_model::geo::GeoSource::Custom {
            url: "https://mirror.example.com/geo/".to_owned(),
        }
    );

    app.press("id:settings-nav-item-routing").unwrap();
    app.press("从预设添加").unwrap();
    app.wait_for_within("id:routing-geo-toggle", Duration::from_secs(10))
        .unwrap();
    app.press("id:routing-geo-toggle").unwrap();
    app.wait_for_within("text:全部更新", Duration::from_secs(5))
        .unwrap();
    app.press("全部更新").unwrap();
    let geo_dir = data_dir.join("geo");
    let published = geo_dir.clone();
    app.wait_until("geo 下载完成", Duration::from_secs(10), move |_| {
        published.join("geosite.dat").is_file() && published.join("geoip.dat").is_file()
    })
    .unwrap();
    let urls = seen.lock().expect("capture").clone();
    assert_eq!(
        urls,
        vec![
            "https://mirror.example.com/geo/geosite.dat https://mirror.example.com/geo/geosite.dat.sha256sum",
            "https://mirror.example.com/geo/geoip.dat https://mirror.example.com/geo/geoip.dat.sha256sum",
        ]
    );
    assert_eq!(store.load_settings().geo_asset_dir, Some(geo_dir.clone()));
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn saved_http_custom_source_is_flagged_and_not_used_for_download() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _port) = common::preset_data_dir("geo-source-legacy", &[]);
    let store = xrz_model::Store::new(&data_dir);
    let mut settings = store.load_settings();
    settings.geo_source = xrz_model::geo::GeoSource::Custom {
        url: "http://legacy.example.com/geo".to_owned(),
    };
    store.save_settings(&settings).expect("保存旧版设置");
    let (downloader, seen) = recording_downloader();
    xrz_app::geo_manager::set_downloader(downloader);
    let _downloader = DownloaderGuard;

    let mut app = start_kernel_settings();
    app.wait_for_within("id:geo-source-url", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/需使用 HTTPS/", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:geo-source-url").unwrap(),
        Some("http://legacy.example.com/geo")
    );
    assert!(!app.screen().enabled("保存来源").unwrap());

    app.press("全部更新").unwrap();
    app.wait_for_within("text:/先补全并保存自定义 geo 链接/", Duration::from_secs(5))
        .unwrap();
    assert!(seen.lock().expect("capture").is_empty());
    assert_eq!(store.load_settings().geo_asset_dir, None);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn failed_directory_backfill_prevents_download_until_settings_are_writable() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("geo-backfill-failure", &[]);
    let (downloader, seen) = recording_downloader();
    xrz_app::geo_manager::set_downloader(downloader);
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            xrz_app::geo_manager::clear_downloader();
        }
    }
    let _downloader = Guard;
    let mut app = start_kernel_settings();
    app.wait_for_within("text:更新来源", Duration::from_secs(10))
        .unwrap();
    let store = xrz_model::Store::new(&dir);
    let path = store.settings_path();
    std::fs::rename(&path, dir.join("saved-settings")).unwrap();
    std::fs::create_dir(&path).unwrap();
    app.press("全部更新").unwrap();
    app.wait_for_within("text:/未能保存 geo 资产目录/", Duration::from_secs(5))
        .unwrap();
    assert!(!app.screen().matches("text:/开始下载 geo 资产/").unwrap());
    assert_eq!(app.screen().count("id:geo-progress"), Ok(0));
    assert!(seen.lock().unwrap().is_empty());
    assert!(!dir.join("geo").exists());
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(dir.join("saved-settings"), &path).unwrap();
    app.press("全部更新").unwrap();
    app.wait_for_within("text:/已更新 · /", Duration::from_secs(10))
        .unwrap();
    assert_eq!(store.load_settings().geo_asset_dir, Some(dir.join("geo")));
    assert_eq!(seen.lock().unwrap().len(), 2);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn offline_site_then_ip_only_preserves_the_other_library() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("geo-single", &[]);
    let (download, seen) = recording_downloader();
    xrz_app::geo_manager::set_downloader(download);
    let _downloader = DownloaderGuard;
    let mut app = start_kernel_settings();
    let wait = Duration::from_secs(5);
    app.wait_for_within("使用内置域名库", wait).unwrap();
    app.press("使用内置域名库").unwrap();
    app.press("确认使用").unwrap();
    app.wait_for_within("text:/内置基础库/", wait).unwrap();
    let site = dir.join("geo/geosite.dat");
    let original = std::fs::read(&site).unwrap();
    assert_eq!(
        original,
        include_bytes!("../../../../resources/geo/geosite.dat")
    );
    assert!(!dir.join("geo/geoip.dat").exists());
    assert!(seen.lock().unwrap().is_empty());
    app.press("下载 IP 库").unwrap();
    app.wait_for_within("更新 IP 库", wait).unwrap();
    app.wait_for_within("id:geo-all >> text:全部更新", wait)
        .unwrap();
    assert_eq!(std::fs::read(&site).unwrap(), original);
    assert_eq!(std::fs::read(dir.join("geo/geoip.dat")).unwrap(), VALID_IP);
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert!(seen.lock().unwrap()[0].contains("/geoip.dat "));
    app.press("更新域名库").unwrap();
    app.wait_for_gone("text:/内置基础库/", wait).unwrap();
    app.wait_for_within("id:geo-row-geosite >> text:已就绪", wait)
        .unwrap();
    app.wait_for_within("id:geo-all >> text:全部更新", wait)
        .unwrap();
    assert_eq!(
        app.screen().count("id:geo-row-geosite >> text:域名库"),
        Ok(1)
    );
    assert_eq!(std::fs::read(&site).unwrap(), supplemented_site());
    assert_eq!(std::fs::read(dir.join("geo/geoip.dat")).unwrap(), VALID_IP);
    assert_eq!(seen.lock().unwrap().len(), 2);
    assert!(seen.lock().unwrap()[1].contains("/geosite.dat "));
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn missing_category_in_new_site_keeps_old_files_and_history() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("geo-conflict", &[]);
    let store = xrz_model::Store::new(&dir);
    let mut settings = store.load_settings();
    let geo = dir.join("geo");
    std::fs::create_dir_all(&geo).unwrap();
    let original = include_bytes!("../../../../resources/geo/geosite.dat");
    std::fs::write(geo.join("geosite.dat"), original).unwrap();
    std::fs::write(geo.join("geo-meta.json"), b"history").unwrap();
    settings.geo_asset_dir = Some(geo.clone());
    settings
        .dns
        .add_host("geosite:github", vec!["192.0.2.4".into()])
        .unwrap();
    store.save_settings(&settings).unwrap();
    xrz_app::geo_manager::set_downloader(fake_downloader_writes_files());
    let _downloader = DownloaderGuard;
    let mut app = start_kernel_settings();
    let wait = Duration::from_secs(5);
    app.wait_for_within("更新域名库", wait).unwrap();
    app.press("更新域名库").unwrap();
    app.wait_for_within("text:/新库缺少已使用的 geosite:github/", wait)
        .unwrap();
    assert_eq!(std::fs::read(geo.join("geosite.dat")).unwrap(), original);
    assert_eq!(
        std::fs::read(geo.join("geo-meta.json")).unwrap(),
        b"history"
    );
    assert!(!geo.join("geosite.dat.part").exists());
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn settings_page_downloads_geo_assets_with_default_dir_backfill() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _port) = common::preset_data_dir("geo", &[]);

    xrz_app::geo_manager::set_downloader(fake_downloader_writes_files());
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            xrz_app::geo_manager::clear_downloader();
        }
    }
    let _downloader = Guard;

    let mut app = start_kernel_settings();
    app.wait_for_within("text:更新来源", Duration::from_secs(10))
        .unwrap();

    app.press("全部更新").unwrap();
    app.wait_for_within("text:/已更新 · /", Duration::from_secs(10))
        .unwrap();

    let geo_dir = data_dir.join("geo");
    assert!(
        geo_dir.join("geosite.dat").is_file(),
        "geosite.dat 应已落盘"
    );
    assert!(geo_dir.join("geoip.dat").is_file(), "geoip.dat 应已落盘");
    assert!(geo_dir.join("geo-meta.json").is_file(), "meta 应已落盘");
    let settings = xrz_model::Store::new(&data_dir).load_settings();
    assert_eq!(
        settings.geo_asset_dir,
        Some(geo_dir.clone()),
        "缺省目录应回填进设置"
    );
    assert_eq!(
        settings.geo_source,
        xrz_model::geo::GeoSource::Loyalsoldier,
        "缺省来源 Loyalsoldier"
    );
    app.clear("id:geo-dir").unwrap();
    app.type_text("id:geo-dir", &data_dir.to_string_lossy())
        .unwrap();
    app.wait_for_gone("text:/已更新 · /", Duration::from_secs(5))
        .unwrap();
    app.press("保存").unwrap();
    app.wait_for_within("text:资产目录已保存", Duration::from_secs(5))
        .unwrap();
    assert!(!app.screen().matches("text:/已更新 · /").unwrap());
    assert_eq!(
        app.screen().count("id:geo-row-geosite >> text:域名库"),
        Ok(1)
    );
    assert_eq!(app.screen().count("id:geo-row-geosite >> text:缺失"), Ok(1));

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn geo_update_times_do_not_imply_probe_expiration() {
    use std::time::SystemTime;
    use xrz_app::geo_manager::GeoMeta;

    let _data = common::DataDirGuard::acquire("geo-update-times");
    let dir = xrz_app::data::data_dir();
    let geo = dir.join("geo");
    std::fs::create_dir_all(&geo).unwrap();
    let store = xrz_model::Store::new(&dir);
    let mut settings = store.load_settings();
    settings.geo_asset_dir = Some(geo.clone());
    store.save_settings(&settings).unwrap();
    let now = SystemTime::now();
    let history = [
        (
            "geosite.dat",
            GeoMeta {
                source: "Loyalsoldier".into(),
                updated_at: now - Duration::from_secs(13 * 60),
            },
        ),
        (
            "geoip.dat",
            GeoMeta {
                source: "MetaCubeX".into(),
                updated_at: now - Duration::from_secs(2 * 86400),
            },
        ),
    ];
    for (name, _) in &history {
        std::fs::write(geo.join(name), asset_bytes(name)).unwrap();
    }
    std::fs::write(
        geo.join("geo-meta.json"),
        serde_json::to_vec(&std::collections::BTreeMap::from(history)).unwrap(),
    )
    .unwrap();
    let mut app = start_kernel_settings();
    app.wait_for("id:geo-row-geoip >> text:已就绪").unwrap();
    for (id, expected) in [
        ("geosite", "13 分钟前更新 · Loyalsoldier"),
        ("geoip", "2 天前更新 · MetaCubeX"),
    ] {
        let row = format!("id:geo-row-{id}");
        assert_eq!(
            app.screen()
                .count(&format!("{row} >> text:/过期|历史读数/")),
            Ok(0)
        );
        assert_eq!(
            app.screen().count(&format!("{row} >> text:{expected}")),
            Ok(1)
        );
    }
}

#[test]
fn geo_status_line_shows_meta_source_and_age_after_download() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _port) = common::preset_data_dir("geo-meta", &[]);

    xrz_app::geo_manager::set_downloader(fake_downloader_writes_files());
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            xrz_app::geo_manager::clear_downloader();
        }
    }
    let _downloader = Guard;

    let mut app = start_kernel_settings();
    app.wait_for_within("text:更新来源", Duration::from_secs(10))
        .unwrap();

    app.press("全部更新").unwrap();
    app.wait_for_within("text:/已更新 · /", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "id:geo-files >> text:/刚刚更新 · Loyalsoldier/",
        Duration::from_secs(10),
    )
    .unwrap();
    for (id, file, action) in [
        ("geosite", "域名库", "更新域名库"),
        ("geoip", "IP 库", "更新 IP 库"),
    ] {
        for selector in [
            format!("text:{file}"),
            "text:已就绪".into(),
            "text:/刚刚更新 · Loyalsoldier/".into(),
            format!("label:{action}"),
        ] {
            assert_eq!(
                app.screen()
                    .count(&format!("id:geo-row-{id} >> {selector}")),
                Ok(1),
                "{id} {selector}"
            );
        }
    }

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn geo_actions_align_with_each_library_at_compact_and_desktop_widths() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("geo-layout", &[]);
    let mut app = start_kernel_settings();
    let wait = Duration::from_secs(5);
    app.wait_for_within("使用内置域名库", wait).unwrap();
    app.press("使用内置域名库").unwrap();
    app.press("确认使用").unwrap();
    app.wait_for_within("id:geo-row-geosite >> text:/内置基础库/", wait)
        .unwrap();
    assert_eq!(
        app.screen().count("id:geo-row-geosite >> label:更新域名库"),
        Ok(1)
    );
    assert_eq!(
        app.screen().count("id:geo-row-geoip >> label:下载 IP 库"),
        Ok(1)
    );
    for (width, scale) in [(960., 1.), (450., 1.), (450., 1.5)] {
        app.set_viewport(nsh_core::Size::new(
            nsh_core::Points(width),
            nsh_core::Points(720.),
        ))
        .unwrap();
        app.set_environment("规则库文字大小", move |env| env.font_scale = scale)
            .unwrap();
        let bounds = |id: &str| {
            app.screen()
                .layout(&format!("id:{id}"))
                .unwrap()
                .unwrap()
                .bounds
        };
        let all = bounds("geo-all");
        let site = bounds("geo-state-geosite");
        let ip = bounds("geo-state-geoip");
        let source = app
            .screen()
            .layout("label:geo 来源：自定义")
            .unwrap()
            .unwrap()
            .bounds;
        let files = bounds("geo-files");
        assert!(
            source.origin.x.0 + source.size.width.0 <= files.origin.x.0 + files.size.width.0 + 1.,
            "{source:?} {files:?}"
        );
        assert!(
            source.origin.x.0 + source.size.width.0 <= all.origin.x.0
                || source.origin.y.0 + source.size.height.0 <= all.origin.y.0,
            "{source:?} {all:?}"
        );
        assert!((site.origin.x.0 - ip.origin.x.0).abs() <= 1.);
        assert!(site.size.width.0 > 80.);
        for id in ["geosite", "geoip"] {
            let row = bounds(&format!("geo-row-{id}"));
            let action = bounds(&format!("geo-action-{id}"));
            assert!(
                (action.origin.x.0 - all.origin.x.0).abs() <= 1.,
                "{action:?} {all:?}"
            );
            assert_eq!(action.size, all.size);
            assert!(action.size.height.0 >= 32.);
            assert!(action.origin.x.0 + action.size.width.0 <= width);
            assert!(
                action.origin.y.0 >= row.origin.y.0
                    && action.origin.y.0 + action.size.height.0
                        <= row.origin.y.0 + row.size.height.0 + 1.
            );
        }
    }
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn geo_download_failure_shows_reason_and_allows_retry() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _port) = common::preset_data_dir("geo-fail", &[]);

    xrz_app::geo_manager::set_downloader(std::sync::Arc::new(|_, _, _, _, _, _| {
        Err("网络不可达".to_owned())
    }));
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            xrz_app::geo_manager::clear_downloader();
        }
    }
    let _downloader = Guard;

    let mut app = start_kernel_settings();
    app.wait_for_within("text:更新来源", Duration::from_secs(10))
        .unwrap();

    app.press("全部更新").unwrap();
    app.wait_for_within("text:/下载失败：网络不可达/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:全部更新", Duration::from_secs(10))
        .unwrap();
    app.press("label:geo 来源：MetaCubeX").unwrap();
    app.wait_for_gone("id:geo-error", Duration::from_secs(5))
        .unwrap();
    assert_geo_selection(&app, "MetaCubeX");
    app.press("全部更新").unwrap();
    app.wait_for_within("id:geo-error", Duration::from_secs(10))
        .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn geo_download_failure_keeps_old_assets_in_place() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _port) = common::preset_data_dir("geo-tx", &[]);
    let geo_dir = data_dir.join("geo");

    std::fs::create_dir_all(&geo_dir).expect("mkdir geo dir");
    std::fs::write(geo_dir.join("geosite.dat"), b"old").expect("seed geosite");
    std::fs::write(geo_dir.join("geoip.dat"), b"old").expect("seed geoip");

    xrz_app::geo_manager::set_downloader(std::sync::Arc::new(|_, _, _, asset, dest, _| {
        std::fs::create_dir_all(dest).expect("mkdir geo dir");
        if asset == "geosite.dat" {
            std::fs::write(dest.join(format!("{asset}.part")), b"new").expect("stage geosite");
            Ok(())
        } else {
            Err("网络不可达".to_owned())
        }
    }));
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            xrz_app::geo_manager::clear_downloader();
        }
    }
    let _downloader = Guard;

    let mut app = start_kernel_settings();
    app.wait_for_within("text:更新来源", Duration::from_secs(10))
        .unwrap();

    app.press("全部更新").unwrap();
    app.wait_for_within("text:/下载失败：网络不可达/", Duration::from_secs(10))
        .unwrap();

    assert_eq!(
        std::fs::read(geo_dir.join("geosite.dat")).expect("geosite 应在盘"),
        b"old",
        "第二份失败时 geosite.dat 不得被单独替换"
    );
    assert_eq!(
        std::fs::read(geo_dir.join("geoip.dat")).expect("geoip 应在盘"),
        b"old"
    );
    assert!(
        !geo_dir.join("geosite.dat.part").exists(),
        "失败的 staged 文件不得残留"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

fn run_geo_cancel_case(
    data_name: &str,
    wait_asset: &'static str,
    cancel_on_progress: bool,
    expected_calls: &[&str],
) {
    let _guard = EnvGuard::acquire();
    let (data_dir, _port) = common::preset_data_dir(data_name, &[]);
    let geo_dir = data_dir.join("geo");

    std::fs::create_dir_all(&geo_dir).expect("mkdir geo dir");
    std::fs::write(geo_dir.join("geosite.dat"), b"old").expect("seed geosite");
    std::fs::write(geo_dir.join("geoip.dat"), b"old").expect("seed geoip");
    let meta = geo_dir.join("geo-meta.json");
    std::fs::write(&meta, b"old metadata").unwrap();

    let calls = std::sync::Arc::new(Mutex::new(Vec::new()));
    let captured = calls.clone();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    xrz_app::geo_manager::set_downloader(std::sync::Arc::new(
        move |_, _, _, asset, dest, progress| {
            captured.lock().expect("calls lock").push(asset.to_owned());
            std::fs::create_dir_all(dest).map_err(|error| error.to_string())?;
            std::fs::write(dest.join(format!("{asset}.part")), b"new")
                .map_err(|error| error.to_string())?;
            let _ = progress(xrz_app::update::Progress {
                received: 12,
                total: Some(12),
            });
            if asset == wait_asset {
                let _ = started_tx.send(());
                let _ = release_rx
                    .lock()
                    .expect("release lock")
                    .recv_timeout(Duration::from_secs(10));
                if cancel_on_progress
                    && !progress(xrz_app::update::Progress {
                        received: 24,
                        total: Some(24),
                    })
                {
                    return Err("已取消".to_owned());
                }
            }
            Ok(())
        },
    ));
    let _downloader = DownloaderGuard;

    let mut app = start_kernel_settings();
    app.wait_for_within("text:更新来源", Duration::from_secs(10))
        .unwrap();

    app.press("全部更新").unwrap();
    started_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("等待目标下载开始");
    app.wait_for_within("text:取消下载", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("id:geo-all >> text:取消下载"), Ok(1));
    assert_eq!(app.screen().count("text:/开始下载 geo 资产/"), Ok(0));
    assert_eq!(app.screen().enabled("id:geo-action-geosite"), Ok(false));
    assert_eq!(app.screen().enabled("id:geo-action-geoip"), Ok(false));
    app.press("取消下载").unwrap();
    assert_eq!(app.screen().enabled("id:geo-all"), Ok(false));
    assert_eq!(app.screen().count("id:geo-all >> text:正在取消"), Ok(1));
    assert_eq!(app.screen().count("text:已取消下载"), Ok(0));
    release_tx.send(()).expect("放行下载");
    app.wait_for_within("text:已取消下载", Duration::from_secs(10))
        .unwrap();

    assert_eq!(std::fs::read(meta).unwrap(), b"old metadata");
    assert_eq!(
        calls.lock().expect("calls lock").as_slice(),
        expected_calls,
        "取消后的请求序列应符合预期"
    );
    for name in ["geosite.dat", "geoip.dat"] {
        assert_eq!(
            std::fs::read(geo_dir.join(name)).expect("旧资产应在盘"),
            b"old",
            "取消不得替换 {name}"
        );
        assert!(
            !geo_dir.join(format!("{name}.part")).exists(),
            "取消后 {name}.part 不得残留"
        );
    }
    assert_eq!(
        app.screen().count("id:geo-error").unwrap_or(0),
        0,
        "取消后不应留下失败行"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn geo_download_cancel_settles_as_cancelled_without_replacing_pair() {
    run_geo_cancel_case(
        "geo-cancel",
        "geoip.dat",
        true,
        &["geosite.dat", "geoip.dat"],
    );
}

#[test]
fn geo_cancel_after_first_download_skips_second_and_clears_staged() {
    run_geo_cancel_case("geo-cancel-between", "geosite.dat", false, &["geosite.dat"]);
}

#[test]
fn geo_cancel_after_both_downloads_before_promote_settles_cancelled_and_clears_staged() {
    run_geo_cancel_case(
        "geo-cancel-commit",
        "geoip.dat",
        false,
        &["geosite.dat", "geoip.dat"],
    );
}

#[test]
fn geo_metadata_removal_failure_blocks_both_promotions_and_allows_retry() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _) = common::preset_data_dir("geo-meta-blocked", &[]);
    let dir = data_dir.join("geo");
    let meta = dir.join("geo-meta.json");
    std::fs::create_dir_all(&meta).unwrap();
    for name in ["geosite.dat", "geoip.dat"] {
        std::fs::write(dir.join(name), b"old").unwrap();
    }
    xrz_app::geo_manager::set_downloader(fake_downloader_writes_files());
    let _downloader = DownloaderGuard;
    let mut app = start_kernel_settings();
    app.wait_for_within("text:全部更新", Duration::from_secs(10))
        .unwrap();
    app.press("全部更新").unwrap();
    app.wait_for_within(
        "text:/无法清除旧来源和时间，资产未换入/",
        Duration::from_secs(10),
    )
    .unwrap();
    for name in ["geosite.dat", "geoip.dat"] {
        assert_eq!(std::fs::read(dir.join(name)).unwrap(), b"old");
        assert_eq!(
            std::fs::read(dir.join(format!("{name}.part"))).unwrap(),
            if name == "geosite.dat" {
                supplemented_site()
            } else {
                VALID_IP.to_vec()
            }
        );
    }
    std::fs::remove_dir(meta).unwrap();
    app.press("全部更新").unwrap();
    app.wait_for_within("text:/已更新 · /", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        xrz_app::geo_manager::read_meta(&dir).unwrap().source,
        "Loyalsoldier"
    );
    drop(app);
    std::fs::remove_dir_all(data_dir).unwrap();
}

#[test]
fn geo_promote_failure_reports_partially_updated_and_keeps_verified_part() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _port) = common::preset_data_dir("geo-promote", &[]);
    let geo_dir = data_dir.join("geo");

    std::fs::create_dir_all(&geo_dir).expect("mkdir geo dir");
    std::fs::write(geo_dir.join("geosite.dat"), b"old").expect("seed geosite");
    std::fs::create_dir_all(geo_dir.join("geoip.dat")).expect("seed geoip 为目录");
    let old_meta = xrz_app::geo_manager::GeoMeta {
        source: "MetaCubeX".to_owned(),
        updated_at: std::time::SystemTime::UNIX_EPOCH,
    };
    let meta = geo_dir.join("geo-meta.json");
    std::fs::write(&meta, serde_json::to_vec(&old_meta).unwrap()).unwrap();
    assert_eq!(xrz_app::geo_manager::read_meta(&geo_dir), Some(old_meta));

    xrz_app::geo_manager::set_downloader(fake_downloader_writes_files());
    let _downloader = DownloaderGuard;

    let mut app = start_kernel_settings();
    app.wait_for_within("text:更新来源", Duration::from_secs(10))
        .unwrap();

    app.press("全部更新").unwrap();
    app.wait_for_within(
        "text:/geosite.dat 已更新，geoip.dat 未换/",
        Duration::from_secs(10),
    )
    .unwrap();

    assert!(!meta.exists(), "部分换入后不得沿用旧来源和时间");
    assert_eq!(
        std::fs::read(geo_dir.join("geosite.dat")).expect("geosite 应在盘"),
        supplemented_site(),
        "第一份已通过校验并改名，应保持新版"
    );
    assert!(
        geo_dir.join("geoip.dat").is_dir(),
        "geoip.dat 未换（仍是被 rename 拒绝的目录）"
    );
    assert_eq!(
        std::fs::read(geo_dir.join("geoip.dat.part")).expect("已验证的 .part 应保留"),
        VALID_IP,
        "promote 失败不得清掉已验证的数据"
    );
    assert!(
        !geo_dir.join("geosite.dat.part").exists(),
        "geosite 已改名，.part 不应残留"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn geo_request_passes_route_endpoint_to_downloader() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _port) = common::preset_data_dir("geo-route", &[]);

    let seen = std::sync::Arc::new(Mutex::new(None::<String>));
    let captured = seen.clone();
    xrz_app::geo_manager::set_downloader(std::sync::Arc::new(
        move |endpoint: Option<&str>, _asset_url: &str, _checksum: &str, asset, dest, _| {
            *captured.lock().expect("capture") = endpoint.map(str::to_owned);
            std::fs::create_dir_all(dest).expect("mkdir geo dir");
            std::fs::write(dest.join(format!("{asset}.part")), asset_bytes(asset)).expect("stage");
            Ok(())
        },
    ));
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            xrz_app::geo_manager::clear_downloader();
        }
    }
    let _downloader = Guard;

    let mut app = Headless::start(EngineConfig::new(Root::of::<RouteHost>())).unwrap();
    app.wait_for_within("text:全部更新", Duration::from_secs(10))
        .unwrap();
    app.press("全部更新").unwrap();

    let geo_dir = data_dir.join("geo");
    let mut ready = false;
    for _ in 0..100 {
        if geo_dir.join("geosite.dat").is_file() && geo_dir.join("geoip.dat").is_file() {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(ready, "geo 资产应在 5 秒内落盘就绪");

    assert_eq!(
        seen.lock().expect("capture").as_deref(),
        Some("127.0.0.1:9100"),
        "隧道端点应随下载请求到达执行体"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn exit_confirmation_lists_geo_and_log_level_drafts() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _port) = common::preset_data_dir("exit-draft-scopes", &["测试节点"]);
    let saved = xrz_model::Store::new(&data_dir).load_settings();
    let saved_socks = saved.socks_port;
    let saved_http = saved.http_port;
    let mut port = common::free_ports(1)[0];
    for _ in 0..8 {
        if port != saved_socks && port != saved_http {
            break;
        }
        port = common::free_ports(1)[0];
    }
    assert!(port != saved_socks && port != saved_http);
    let mut app = Headless::start(EngineConfig::new(Root::of::<xrz_app::App>())).unwrap();
    app.wait_for_within("id:console-menu", Duration::from_secs(10))
        .unwrap();
    app.press("id:console-menu").unwrap();
    app.wait_for_within("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    app.press("role:menuitem[设置…]").unwrap();
    app.wait_for_within("id:settings-nav-item-network", Duration::from_secs(10))
        .unwrap();
    app.press("id:settings-nav-item-network").unwrap();
    app.wait_for_within("id:socks-port", Duration::from_secs(10))
        .unwrap();
    app.clear("id:socks-port").unwrap();
    app.type_text("id:socks-port", &port.to_string()).unwrap();
    app.wait_for_within("text:端口未保存", Duration::from_secs(5))
        .unwrap();
    app.press("id:settings-nav-item-kernel").unwrap();
    app.wait_for_within("id:geo-dir", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:geo-dir", "/tmp/xrz-exit-draft-geo")
        .unwrap();
    app.press("label:geo 来源：自定义").unwrap();
    app.wait_for_within("id:geo-source-url", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:geo-source-url", "https://mirror.example.com/geo/")
        .unwrap();
    app.press("id:settings-nav-item-diagnostics").unwrap();
    app.press("label:诊断视图：偏好").unwrap();
    app.wait_for_within("记录级别", Duration::from_secs(10))
        .unwrap();
    app.press("label:记录级别：警告").unwrap();
    app.wait_for_within("text:记录级别未保存", Duration::from_secs(10))
        .unwrap();
    app.answer_dialogs_myself();
    app.quit_request().unwrap();
    let dialog = app.pending_dialog().expect("应等待放弃草稿确认");
    let message = dialog.message.as_deref().unwrap_or_default();
    for scope in ["本地端口", "geo 资产目录", "geo 来源", "记录级别"] {
        assert!(message.contains(scope), "退出确认缺少 {scope}：{message}");
    }
    app.answer_dialog(nsh_testing::DialogAnswer::Press("返回编辑".into()))
        .unwrap();
    assert!(!app.quit());
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[component]
fn RouteHost() -> impl IntoElement {
    let data = xrz_app::data::DataStore::open();
    let toasts = xrz_app::ui::Toasts::new();
    let geo = xrz_app::geo_manager::GeoManager::new();
    geo.set_proxy_endpoint(Some("127.0.0.1:9100".to_owned()));
    view()
        .flex_col()
        .child(xrz_app::ui::default_button("全部更新", || true, {
            let (geo, data, toasts) = (geo.clone(), data.clone(), toasts.clone());
            move || geo.request(&data, &toasts)
        }))
}
