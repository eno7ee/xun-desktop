use crate::common;

use std::time::Duration;

use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

use crate::common::EnvGuard;

fn preset_empty_dir(tag: &str) -> std::path::PathBuf {
    let dir = common::temp_data_dir(tag);
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };
    dir
}

const TOKYO_LINK: &str = "vless://b831381d-6324-4d53-ad4f-8cda48b30811@tokyo.example.com:443\
         ?type=tcp&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg\
         &sid=6ba85179&sni=www.microsoft.com&fp=chrome&flow=xtls-rprx-vision#Tokyo%2001";

const IMPORT_WRITE_WAIT: Duration = Duration::from_secs(30);

fn claimed_root() -> Root {
    let mut links = nsh_core::url_scheme::AppLinks::default();
    links.set_schemes(["xun-desktop"]);
    Root::of::<xrz_app::App>().links(links)
}

fn wait_for_import_dialog(app: &mut Headless) {
    app.wait_for_within("text:导入节点", Duration::from_secs(10))
        .unwrap();
}

fn open_import_dialog(app: &mut Headless) {
    app.press("id:console-empty-guidance >> text:导入节点…")
        .unwrap();
    wait_for_import_dialog(app);
}

fn open_import_dialog_with_nodes(app: &mut Headless) {
    app.press("id:console-add-node").unwrap();
    wait_for_import_dialog(app);
}

fn paste_clipboard(app: &mut Headless, clipboard: impl Into<String>) {
    app.set_clipboard(Some(clipboard.into()));
    app.press("text:从剪贴板粘贴").unwrap();
}

fn assert_empty_paste_has_no_persistent_hints(app: &Headless) {
    for selector in ["text:在上方粘贴链接即可预览", "text:粘贴链接后即可预览"] {
        assert_eq!(app.screen().count(selector).unwrap(), 0, "{selector}");
    }
    assert_eq!(
        app.screen().count("label:节点链接（每行一条）").unwrap(),
        1,
        "空输入仍应保留粘贴框辅助名"
    );
}

fn assert_icon_only_add_node(app: &Headless) {
    common::assert_button_names(app, &["添加节点"]);
    let menu = app
        .screen()
        .accessibility(Some("id:console-menu"))
        .unwrap()
        .unwrap();
    assert_eq!(menu.name, "更多操作");
    assert_eq!(app.screen().count("id:console-add-node").unwrap(), 1);
    assert_eq!(app.screen().count("role:button[添加节点]").unwrap(), 1);
    assert_eq!(
        app.screen().count("text:添加节点").unwrap(),
        0,
        "有节点时添加入口应为纯加号"
    );
}

fn assert_more_menu_has_no_import_entries(app: &mut Headless) {
    app.press("id:console-menu").unwrap();
    app.wait_for_within("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    for selector in [
        "role:menuitem[导入节点…]",
        "role:menuitem[从剪贴板导入…]",
        "text:导入节点…",
        "text:从剪贴板导入…",
    ] {
        assert_eq!(app.screen().count(selector).unwrap(), 0, "{selector}");
    }
}

fn choose_manual_setting(app: &mut Headless, id: &str, value: &str) {
    app.press(&format!("id:{id}")).unwrap();
    let option = format!("role:option[{value}]");
    app.press(&option).unwrap();
    app.wait_for_gone(&option, Duration::from_secs(2)).unwrap();
}

#[test]
fn manual_form_fits_small_window_across_protocols() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-manual-layout");
    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(640.0),
        nsh_core::Points(480.0),
    ))
    .unwrap();
    open_import_dialog(&mut app);
    common::assert_dialog_actions(&app, "id:node-import-card", &["取消", "校验配置", "导入"]);
    let paste = app
        .screen()
        .layout("id:paste-input")
        .unwrap()
        .unwrap()
        .bounds;
    let footer = app
        .screen()
        .layout("id:node-import-footer")
        .unwrap()
        .unwrap()
        .bounds;
    assert_eq!(footer.top().0 - paste.bottom().0, 20.);
    app.press("text:手动填写").unwrap();
    for (network, security) in [
        ("TCP", "REALITY"),
        ("HTTPUpgrade", "TLS"),
        ("XHTTP", "REALITY"),
    ] {
        choose_manual_setting(&mut app, "m-network", network);
        choose_manual_setting(&mut app, "m-security", security);
        let nodes = app.screen().layout_nodes();
        let bounds = |id: &str| {
            &nodes
                .iter()
                .find(|node| node.test_id.as_deref() == Some(id))
                .unwrap()
                .bounds
        };
        let viewport = bounds("manual-form-scroll");
        let content = bounds("manual-form-fields");
        let footer = bounds("node-import-footer");
        common::assert_dialog_actions(&app, "id:node-import-card", &["取消", "导入"]);
        assert!(
            content.size.height.0 <= viewport.size.height.0 + 1.0,
            "{network} / {security}：表单高 {}，可视高度 {}",
            content.size.height.0,
            viewport.size.height.0
        );
        assert!(viewport.origin.y.0 + viewport.size.height.0 <= footer.origin.y.0);
        assert!(footer.origin.y.0 + footer.size.height.0 <= 480.0);
    }
    let anchors = |app: &Headless| {
        ["id:m-address", "id:node-import-footer"]
            .map(|selector| app.screen().layout(selector).unwrap().unwrap().bounds)
    };
    let initial = anchors(&app);
    app.press("role:button[导入]").unwrap();
    app.wait_for("text:REALITY 需要公钥 pbk").unwrap();
    assert_eq!(anchors(&app), initial);
    common::assert_dialog_actions(&app, "id:node-import-card", &["取消", "导入"]);
    app.press("text:取消").unwrap();
    app.wait_for_gone("id:node-import-card", Duration::from_secs(10))
        .unwrap();
    let _ = std::fs::remove_dir_all(&data_dir);
}

fn assert_manual_error(app: &Headless, selector: &str, message: &str, invalid: bool) {
    let screen = app.screen();
    assert_eq!(
        screen.accessibility_state(selector).unwrap().invalid,
        invalid,
        "{selector}"
    );
    assert_eq!(
        screen
            .accessibility_description(selector)
            .unwrap()
            .as_deref(),
        invalid.then_some(message),
        "{selector}"
    );
    assert_eq!(
        screen.count(&format!("text:{message}")).unwrap(),
        usize::from(invalid),
        "{message}"
    );
    if matches!(
        selector,
        "id:m-address" | "id:m-port" | "id:m-uuid" | "id:m-pbk"
    ) {
        let target = screen.accessibility_described_by(selector).unwrap();
        assert_eq!(target.is_some(), invalid, "{selector}");
        if let Some(target) = target {
            let text = format!("text:{message}");
            assert!(
                screen.id(&text).unwrap() == target
                    || screen.matches(&format!("view:{target} >> {text}")).unwrap(),
                "{selector} 指向的提示应包含 {message}"
            );
        }
    }
}

#[test]
fn link_preview_keeps_input_origin_and_footer_stable() -> Result<(), String> {
    let _data = common::DataDirGuard::acquire("link-preview-layout");
    let mut app = common::desktop_app();
    app.wait_for("已停止")?;
    open_import_dialog(&mut app);
    app.wait_for("id:paste-input")?;
    let positions = |app: &Headless| {
        [
            "id:node-import-card",
            "id:paste-input",
            "id:node-import-footer",
        ]
        .map(|id| app.screen().layout(id).unwrap().unwrap().bounds.origin)
    };
    let initial = positions(&app);
    let batch = format!("{TOKYO_LINK}\ninvalid");
    for (input, preview) in [
        ("invalid", "text:/链接解析失败/"),
        (TOKYO_LINK, "text:tokyo.example.com:443"),
        (batch.as_str(), "text:共 2 行 · 可导入 1 行"),
    ] {
        app.paste("id:paste-input", &nsh_core::PasteEvent::new(input))?;
        app.wait_for(preview)?;
        assert_eq!(positions(&app), initial);
        app.clear("id:paste-input")?;
        app.wait_for_gone(preview, Duration::from_secs(3))?;
        assert_eq!(positions(&app), initial);
    }
    Ok(())
}

#[test]
fn short_reality_form_keeps_uuid_stable_during_validation() -> Result<(), String> {
    let _data = common::DataDirGuard::acquire("manual-uuid-layout");
    for scale in [1., 1.5] {
        for network in ["TCP", "XHTTP"] {
            let mut config = common::desktop_config(Root::of::<xrz_app::App>());
            config.environment.font_scale = scale;
            let mut app = Headless::start(config).map_err(|error| error.to_string())?;
            app.wait_for("已停止")?;
            app.set_viewport(nsh_core::Size::new(
                nsh_core::Points(640.),
                nsh_core::Points(480.),
            ))?;
            open_import_dialog(&mut app);
            app.press("text:手动填写")?;
            choose_manual_setting(&mut app, "m-network", network);
            choose_manual_setting(&mut app, "m-security", "REALITY");
            app.settle();
            let bounds =
                |app: &Headless, id: &str| app.screen().layout(id).unwrap().unwrap().bounds;
            let anchors = |app: &Headless| {
                ["id:m-address", "id:m-uuid", "id:node-import-footer"].map(|id| bounds(app, id))
            };
            let initial = anchors(&app);
            let check = |app: &Headless| {
                assert_eq!(anchors(app), initial, "{network}，字号 {scale}");
                common::assert_dialog_actions(app, "id:node-import-card", &["取消", "导入"]);
            };
            app.press("role:button[导入]")?;
            app.wait_for("text:UUID 不能为空")?;
            check(&app);
            app.type_text("id:m-port", "0")?;
            let zero = "端口不能为 0：请填写服务器的实际端口";
            assert_manual_error(&app, "id:m-port", zero, true);
            assert!(bounds(&app, &format!("text:{zero}")).bottom() <= initial[1].top());
            check(&app);
            app.type_text("id:m-address", "192.0.2.42")?;
            check(&app);
            app.clear("id:m-port")?;
            app.type_text("id:m-port", "8443")?;
            check(&app);
            app.clear("id:m-address")?;
            app.wait_for("text:地址不能为空")?;
            check(&app);
            app.type_text("id:m-address", "192.0.2.42")?;
            app.press_key("tab")?;
            app.press_key("tab")?;
            app.press_key("a")?;
            assert_eq!(app.screen().input_text("id:m-uuid")?, Some("a"));
            check(&app);
            if bounds(&app, "id:m-fp").bottom() > bounds(&app, "id:manual-form-scroll").bottom() {
                app.scroll("id:manual-form-scroll", nsh_core::Points(800.))?;
            }
            app.settle();
            assert!(
                bounds(&app, "id:m-fp").is_contained_within(&bounds(&app, "id:manual-form-scroll"))
            );
            assert_eq!(bounds(&app, "id:node-import-footer"), initial[2]);
        }
    }
    Ok(())
}

#[test]
fn manual_protocol_conflicts_keep_the_form_in_place_at_large_type() -> Result<(), String> {
    let _data = common::DataDirGuard::acquire("manual-protocol-layout");
    let mut config = common::desktop_config(Root::of::<xrz_app::App>());
    config.environment.font_scale = 1.5;
    let mut app = Headless::start(config).map_err(|error| error.to_string())?;
    app.wait_for("已停止")?;
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(560.),
        nsh_core::Points(720.),
    ))?;
    open_import_dialog(&mut app);
    app.press("text:手动填写")?;
    choose_manual_setting(&mut app, "m-network", "XHTTP");
    choose_manual_setting(&mut app, "m-security", "REALITY");
    let message = "REALITY 只能搭配 TCP 传输；ws/httpupgrade 等场景应使用 TLS";
    assert_manual_error(&app, "id:m-security", message, false);
    let anchors = |app: &Headless| {
        [
            "id:m-address",
            "id:m-uuid",
            "id:m-pbk",
            "id:node-import-footer",
        ]
        .map(|selector| {
            app.screen()
                .layout(selector)
                .unwrap()
                .unwrap()
                .bounds
                .origin
        })
    };
    app.settle();
    let initial = anchors(&app);
    app.press("role:button[导入]")?;
    app.wait_for("text:REALITY 需要公钥 pbk")?;
    assert_manual_error(&app, "id:m-security", message, true);
    assert_eq!(anchors(&app), initial);
    app.type_text("id:m-address", "192.0.2.42")?;
    app.type_text("id:m-port", "8443")?;
    assert_eq!(anchors(&app), initial);
    Ok(())
}

#[test]
fn import_dialog_manual_errors_land_on_their_fields() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-manual-errors");

    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);
    app.press("text:手动填写").unwrap();
    app.wait_for_within("id:m-address", Duration::from_secs(10))
        .unwrap();

    let address = "地址不能为空";
    let port = "端口需为 1–65535 的数字";
    let uuid = "UUID 不能为空";
    let positions = |app: &Headless| {
        [
            "id:m-address",
            "id:m-port",
            "id:m-uuid",
            "id:m-network",
            "id:node-import-footer",
        ]
        .map(|id| app.screen().layout(id).unwrap().unwrap().bounds.origin)
    };
    app.settle();
    let initial = positions(&app);
    assert_manual_error(&app, "id:m-address", address, false);
    app.press("text:导入").unwrap();
    assert_eq!(positions(&app), initial);
    assert_manual_error(&app, "id:m-address", address, true);
    assert_manual_error(&app, "id:m-port", port, true);
    assert_manual_error(&app, "id:m-uuid", uuid, true);

    app.type_text("id:m-address", "192.0.2.10").unwrap();
    assert_eq!(positions(&app), initial);
    assert_manual_error(&app, "id:m-address", address, false);
    assert_manual_error(&app, "id:m-port", port, true);
    assert_manual_error(&app, "id:m-uuid", uuid, true);
    app.type_text("id:m-port", "8443").unwrap();
    assert_eq!(positions(&app), initial);
    assert_manual_error(&app, "id:m-port", port, false);
    let malformed = "UUID 格式不对：应为 8-4-4-4-12 的十六进制（连字符可有可无）";
    app.type_text("id:m-uuid", "b831381d").unwrap();
    assert_manual_error(&app, "id:m-uuid", malformed, true);
    app.type_text("id:m-uuid", "-6324-4d53-ad4f-8cda48b30811")
        .unwrap();
    assert_manual_error(&app, "id:m-uuid", malformed, false);
    app.clear("id:m-uuid").unwrap();
    assert_manual_error(&app, "id:m-uuid", uuid, true);
    app.type_text("id:m-uuid", "b831381d-6324-4d53-ad4f-8cda48b30811")
        .unwrap();
    assert_manual_error(&app, "id:m-uuid", uuid, false);
    assert_eq!(positions(&app), initial);
    assert_eq!(app.screen().count("text:UUID 不能为空").unwrap(), 0);
    choose_manual_setting(&mut app, "m-network", "WS");
    choose_manual_setting(&mut app, "m-flow", "Vision");
    choose_manual_setting(&mut app, "m-security", "REALITY");
    app.press("text:导入").unwrap();
    let flow_error = "vision flow 只能搭配 TCP 传输";
    let security_error = "REALITY 只能搭配 TCP 传输；ws/httpupgrade 等场景应使用 TLS";
    assert_manual_error(&app, "id:m-flow", flow_error, true);
    assert_manual_error(&app, "id:m-security", security_error, true);
    for message in [
        "REALITY 只能搭配 TCP 传输；ws/httpupgrade 等场景应使用 TLS",
        "REALITY 需要公钥 pbk",
    ] {
        app.wait_for_within(&format!("text:{message}"), Duration::from_secs(10))
            .unwrap();
    }
    choose_manual_setting(&mut app, "m-network", "TCP");
    assert_manual_error(&app, "id:m-flow", flow_error, false);
    assert_manual_error(&app, "id:m-security", security_error, false);
    assert_manual_error(&app, "id:m-pbk", "REALITY 需要公钥 pbk", true);
    app.type_text("id:m-pbk", "ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg")
        .unwrap();
    assert_manual_error(&app, "id:m-pbk", "REALITY 需要公钥 pbk", false);
    app.clear("id:m-pbk").unwrap();
    assert_manual_error(&app, "id:m-pbk", "REALITY 需要公钥 pbk", true);

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn import_dialog_reopens_manual_draft_without_submission_errors() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-manual-reopen");
    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);
    app.press("text:手动填写").unwrap();
    app.type_text("id:m-port", "0").unwrap();
    let zero = "端口不能为 0：请填写服务器的实际端口";
    assert_manual_error(&app, "id:m-port", zero, false);
    app.press("text:导入").unwrap();
    assert_manual_error(&app, "id:m-port", zero, true);
    app.press("text:取消").unwrap();
    app.wait_for_gone("id:node-import-card", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);
    app.wait_for("id:m-port").unwrap();
    assert_eq!(app.screen().input_text("id:m-port").unwrap(), Some("0"));
    assert_manual_error(&app, "id:m-port", zero, false);
    app.press("text:导入").unwrap();
    assert_manual_error(&app, "id:m-port", zero, true);

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn import_dialog_validate_button_stays_visible_with_reason() {
    let _guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN），跳过校验测试");
        return;
    };
    unsafe { std::env::set_var("XC_KERNEL_BIN", &kernel) };
    let data_dir = preset_empty_dir("import-validate-reason");

    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);
    app.wait_for_within("id:paste-input", Duration::from_secs(10))
        .unwrap();
    assert_empty_paste_has_no_persistent_hints(&app);

    let second = TOKYO_LINK.replace("tokyo.example.com", "osaka.example.com");
    app.type_text("id:paste-input", &format!("{TOKYO_LINK}\n{second}"))
        .unwrap();
    app.wait_for_within("text:Tokyo 01", Duration::from_secs(10))
        .unwrap();
    let error = app
        .press("text:校验配置")
        .expect_err("多条链接时校验按钮应禁用");
    assert!(error.contains("disabled"), "实际错误：{error}");
    app.wait_for_within("text:/配置校验仅支持单条/", Duration::from_secs(10))
        .unwrap();

    app.clear("id:paste-input").unwrap();
    app.settle();
    assert_empty_paste_has_no_persistent_hints(&app);
    app.type_text("id:paste-input", TOKYO_LINK).unwrap();
    app.wait_for_within("text:tokyo.example.com:443", Duration::from_secs(10))
        .unwrap();
    app.press("text:校验配置").unwrap();
    app.wait_for_within("text:校验通过", Duration::from_secs(20))
        .unwrap();
    app.clear("id:paste-input").unwrap();
    app.type_text("id:paste-input", "invalid").unwrap();
    app.wait_for_gone("text:校验通过", Duration::from_secs(5))
        .expect("另一条输入不能继承校验结果");
    app.wait_for_within(
        "text:/链接解析失败 · 修正后可校验/",
        Duration::from_secs(10),
    )
    .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn import_dialog_link_flow_adds_node() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-link");

    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);

    app.type_text("id:paste-input", TOKYO_LINK).unwrap();
    app.wait_for_within("text:tokyo.example.com:443", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:www.microsoft.com", Duration::from_secs(10))
        .unwrap();

    app.press("text:导入").unwrap();
    app.wait_for_gone("text:导入节点", IMPORT_WRITE_WAIT)
        .unwrap();
    app.wait_for_within("text:Tokyo 01", IMPORT_WRITE_WAIT)
        .unwrap();
    let settings = xrz_model::Store::new(&data_dir).load_settings();
    assert!(
        settings.current_node.is_some(),
        "对话框首次导入应把首个节点设为当前"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn first_selection_failure_keeps_the_saved_node_and_closes_import() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-selection");
    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);
    app.type_text("id:paste-input", TOKYO_LINK).unwrap();
    let settings = data_dir.join("settings.json");
    if settings.is_file() {
        std::fs::rename(&settings, data_dir.join("original.json")).unwrap();
    }
    std::fs::create_dir(settings).unwrap();
    app.press("text:导入").unwrap();
    app.wait_for_within("text:/节点已导入，但设为当前失败/", IMPORT_WRITE_WAIT)
        .unwrap();
    app.wait_for_gone("text:导入节点", IMPORT_WRITE_WAIT)
        .unwrap();
    let nodes = xrz_model::Store::new(&data_dir).load_nodes();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].name, "Tokyo 01");
    std::fs::remove_dir_all(data_dir).unwrap();
}

#[test]
fn import_dialog_cancel_preserves_paste_draft() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-draft");

    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);

    app.type_text("id:paste-input", TOKYO_LINK).unwrap();
    app.wait_for_within("text:tokyo.example.com:443", Duration::from_secs(10))
        .unwrap();

    app.press("text:取消").unwrap();
    app.wait_for_gone("text:导入节点", Duration::from_secs(10))
        .unwrap();

    open_import_dialog(&mut app);
    assert_eq!(
        app.screen().input_text("id:paste-input").unwrap(),
        Some(TOKYO_LINK),
        "取消后重新打开应保留粘贴草稿"
    );
    app.wait_for_within("text:tokyo.example.com:443", Duration::from_secs(10))
        .unwrap();
    paste_clipboard(
        &mut app,
        TOKYO_LINK.replace("tokyo.example.com", "osaka.example.com"),
    );
    app.wait_for_within("text:/已保留粘贴草稿/", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().count("id:node-import-card").unwrap(),
        1,
        "草稿冲突时导入框应保持打开"
    );
    assert_eq!(
        app.screen().input_text("id:paste-input").unwrap(),
        Some(TOKYO_LINK),
        "不同剪贴板内容不得覆盖粘贴草稿"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn import_dialog_manual_form_adds_node() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-manual");

    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);

    app.press("text:手动填写").unwrap();
    app.type_text("id:m-address", "192.0.2.10").unwrap();
    app.type_text("id:m-port", "8443").unwrap();
    app.type_text("id:m-uuid", "b831381d-6324-4d53-ad4f-8cda48b30811")
        .unwrap();

    choose_manual_setting(&mut app, "m-security", "REALITY");
    app.wait_for_within("id:m-pbk", Duration::from_secs(10))
        .unwrap();
    app.type_text("id:m-sni", "www.microsoft.com").unwrap();
    app.type_text("id:m-pbk", "ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg")
        .unwrap();

    app.press("text:导入").unwrap();
    app.wait_for_gone("text:导入节点", IMPORT_WRITE_WAIT)
        .unwrap();
    app.wait_for_within("text:192.0.2.10:8443", IMPORT_WRITE_WAIT)
        .unwrap();
    let settings = xrz_model::Store::new(&data_dir).load_settings();
    assert!(
        settings.current_node.is_some(),
        "手动首次导入也应把首个节点设为当前"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn import_dialog_validate_reports_kernel_conclusion() {
    let _guard = EnvGuard::acquire();
    let Some(kernel) = common::kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN），跳过校验测试");
        return;
    };
    unsafe { std::env::set_var("XC_KERNEL_BIN", &kernel) };
    let data_dir = preset_empty_dir("import-validate");

    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);

    app.type_text("id:paste-input", TOKYO_LINK).unwrap();
    app.wait_for_within("text:tokyo.example.com:443", Duration::from_secs(10))
        .unwrap();
    app.press("text:校验配置").unwrap();
    app.wait_for_within("text:校验通过", Duration::from_secs(20))
        .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn import_dialog_batch_adds_good_lines_and_keeps_failures() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-batch");

    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);

    let second = TOKYO_LINK
        .replace("tokyo.example.com:443", "osaka.example.com:443")
        .replace("Tokyo%2001", "Osaka%2002");
    let batch = format!("{TOKYO_LINK}\n{second}\nnot-a-url");
    app.type_text("id:paste-input", &batch).unwrap();

    app.wait_for_within("text:/#3/", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:Tokyo 01", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:Osaka 02", Duration::from_secs(10))
        .unwrap();

    app.press("只看待修正 · 1").unwrap();
    app.wait_for_gone("text:Osaka 02", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/#3/", Duration::from_secs(10))
        .unwrap();
    app.press("text:导入 2 个节点").unwrap();
    app.wait_for_within("text:/已导入 2 个节点/", IMPORT_WRITE_WAIT)
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:paste-input").unwrap(),
        Some("not-a-url")
    );
    let stored = xrz_model::Store::new(&data_dir).load_nodes();
    let settings = xrz_model::Store::new(&data_dir).load_settings();
    assert_eq!(
        settings.current_node.as_deref(),
        Some(stored[0].id.as_str()),
        "批量首次导入应把第一条成功入库的节点设为当前"
    );

    app.clear("id:paste-input").unwrap();
    app.type_text("id:paste-input", TOKYO_LINK).unwrap();
    app.wait_for_within(
        "text:已有相同连接目标的节点，已跳过",
        Duration::from_secs(10),
    )
    .unwrap();
    let error = app
        .press("text:导入")
        .expect_err("预览已判重的链接不应还能导入");
    assert!(
        error.contains("disabled"),
        "判重后的导入按钮应禁用，实际 {error}"
    );
    app.press("text:取消").unwrap();
    app.wait_for_gone("text:导入节点", Duration::from_secs(10))
        .unwrap();

    app.press("更多操作").unwrap();
    app.press("高级视图").unwrap();
    common::wait_for_saved_view(&mut app, &data_dir, xrz_model::ConsoleView::Advanced);
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(640.),
        nsh_core::Points(720.),
    ))
    .unwrap();
    app.wait_for_within("管理节点", Duration::from_secs(10))
        .unwrap();
    app.wait_for_gone("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    app.press("管理节点").unwrap();
    app.wait_for_within("text:Tokyo 01", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:Osaka 02", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        xrz_model::Store::new(&data_dir).load_nodes().len(),
        2,
        "重复链接不得产生第二个节点"
    );

    drop(app);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn pending_batch_disables_old_actions_and_yields_to_single_input() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let dir = preset_empty_dir("import-pending");
    let mut config = common::desktop_config(Root::of::<xrz_app::App>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(config).map_err(|error| error.to_string())?;
    app.wait_for("已停止")?;
    open_import_dialog(&mut app);
    app.wait_for("id:paste-input")?;
    app.pause_clock()?;
    app.paste("id:paste-input", &nsh_core::PasteEvent::new(TOKYO_LINK))?;
    assert_eq!(app.screen().count("text:tokyo.example.com:443")?, 1);
    app.paste(
        "id:paste-input",
        &nsh_core::PasteEvent::new("\nbad".repeat(1999)),
    )?;
    assert_eq!(app.screen().count("正在解析链接…")?, 1);
    assert_eq!(app.screen().count("text:tokyo.example.com:443")?, 0);
    for action in ["text:校验配置", "text:导入"] {
        let error = app.press(action).expect_err("解析期间不能使用旧预览");
        assert!(error.contains("disabled"), "{error}");
    }
    app.clear("id:paste-input")?;
    app.type_text("id:paste-input", "invalid")?;
    assert_eq!(app.screen().count("text:/链接解析失败：/")?, 1);
    app.run_for(Duration::from_millis(200))?;
    assert_eq!(app.screen().count("text:/链接解析失败：/")?, 1);
    assert_eq!(app.screen().count("text:/共 2000 行/")?, 0);
    assert!(xrz_model::Store::new(&dir).load_nodes().is_empty());
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn paged_import_filters_before_paging_and_submits_the_whole_batch() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let dir = preset_empty_dir("import-paged");
    let mut app = common::desktop_app();
    app.wait_for("已停止")?;
    open_import_dialog(&mut app);
    let second = TOKYO_LINK.replace("tokyo.example.com", "osaka.example.com");
    let invalid = (1..=51)
        .map(|i| format!("bad-{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let batch = format!("{TOKYO_LINK}\n{invalid}\n{second}\n{TOKYO_LINK}");
    app.paste("id:paste-input", &nsh_core::PasteEvent::new(batch))?;
    app.wait_for("共 54 行 · 可导入 2 行")?;
    let previous = "role:navigation[节点导入预览分页] >> role:button[上一页]";
    let next = "role:navigation[节点导入预览分页] >> role:button[下一页]";
    let last = "role:button[末页]";
    app.wait_for("text:第 1 / 2 页")?;
    for width in [450., 960.] {
        app.set_viewport(nsh_core::Size::new(
            nsh_core::Points(width),
            nsh_core::Points(600.),
        ))?;
        app.settle();
        let card = app.screen().layout("id:node-import-card")?.unwrap().bounds;
        for item in [previous, "text:第 1 / 2 页", next, last] {
            let layout = app.screen().layout(item)?.unwrap();
            assert!(
                !layout.hidden && !layout.clipped && layout.bounds.is_contained_within(&card),
                "{width} {item}: {layout:?}"
            );
        }
    }
    assert!(!app.screen().enabled(previous)?);
    assert!(app.screen().enabled(next)?);
    assert!(app.screen().enabled(last)?);
    app.press(next)?;
    app.wait_for("text:#54")?;
    assert!(!app.screen().enabled(next)?);
    assert!(!app.screen().enabled(last)?);
    app.wait_for(xrz_app::import::DUPLICATE_LINE)?;
    app.press("只看待修正 · 51")?;
    app.wait_for("text:#2")?;
    assert_eq!(app.screen().count("text:#1")?, 0);
    assert!(!app.screen().enabled(previous)?);
    app.press(next)?;
    app.wait_for("text:#52")?;
    assert_eq!(app.screen().count("text:/^#[0-9]+$/")?, 1);
    assert!(!app.screen().enabled(next)?);
    app.press(previous)?;
    app.wait_for("text:#2")?;
    app.press("显示全部")?;
    app.wait_for("text:#1")?;
    app.press("只看待修正 · 51")?;
    app.press("text:导入 2 个节点")?;
    app.wait_for_within("text:/已导入 2 个节点，1 行重复已跳过/", IMPORT_WRITE_WAIT)?;
    assert_eq!(
        app.screen().input_text("id:paste-input")?,
        Some(invalid.as_str())
    );
    assert_eq!(xrz_model::Store::new(&dir).load_nodes().len(), 2);
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn next_batch_stays_in_the_input_after_import() {
    let _guard = EnvGuard::acquire();
    let dir = preset_empty_dir("import-next-batch");
    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);
    let next = TOKYO_LINK.replace("tokyo.example.com", "osaka.example.com");
    let batch = format!(
        "{TOKYO_LINK}{}{next}",
        "\n".repeat(xrz_app::import::MAX_IMPORT_LINES)
    );
    app.paste("id:paste-input", &nsh_core::PasteEvent::new(batch))
        .unwrap();
    app.wait_for_within("text:/1 行留在输入框/", Duration::from_secs(10))
        .unwrap();
    app.settle();
    app.press("role:button[导入]").unwrap();
    app.wait_for_within("text:osaka.example.com:443", IMPORT_WRITE_WAIT)
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:paste-input").unwrap(),
        Some(next.as_str())
    );
    assert_eq!(xrz_model::Store::new(&dir).load_nodes().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_dialog_flags_an_existing_link_and_skips_it_in_a_batch() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-duplicate");
    let store = xrz_model::Store::new(&data_dir);
    let node = xrz_share::parse(TOKYO_LINK)
        .map(|url| xrz_model::Node::from(&url))
        .expect("parse");
    store
        .save_nodes(std::slice::from_ref(&node))
        .expect("save nodes");

    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog_with_nodes(&mut app);

    app.type_text("id:paste-input", TOKYO_LINK).unwrap();
    app.wait_for_within("id:paste-duplicate", Duration::from_secs(10))
        .unwrap();
    let error = app
        .press("text:导入")
        .expect_err("全部为重复时导入按钮应禁用");
    assert!(error.contains("disabled"), "重复链接不应还能导入：{error}");

    let fresh = TOKYO_LINK
        .replace("tokyo.example.com:443", "osaka.example.com:443")
        .replace("Tokyo%2001", "Osaka%2002");
    app.clear("id:paste-input").unwrap();
    app.type_text("id:paste-input", &format!("{TOKYO_LINK}\n{fresh}"))
        .unwrap();
    app.wait_for_within("text:/共 2 行 · 可导入 1 行/", Duration::from_secs(10))
        .unwrap();
    app.press("text:导入 1 个节点").unwrap();
    app.wait_for_within("text:/已导入 1 个节点，1 行重复已跳过/", IMPORT_WRITE_WAIT)
        .unwrap();
    app.wait_for_gone("text:导入节点", IMPORT_WRITE_WAIT)
        .unwrap();

    let stored = xrz_model::Store::new(&data_dir).load_nodes();
    assert_eq!(stored.len(), 2, "重复行不得入库");
    assert_eq!(stored[0].id, node.id, "已有节点不被替换或重复");
    assert!(stored[1].name.contains("Osaka"));

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn deep_link_launch_opens_import_with_the_link() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-deep-link");

    let mut app = Headless::start_with_link(
        EngineConfig::new(claimed_root()),
        &format!("xun-desktop://{TOKYO_LINK}"),
    )
    .unwrap();
    app.wait_for_within("text:导入节点", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:tokyo.example.com:443", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:paste-input").unwrap(),
        Some(TOKYO_LINK),
        "导入框应预填深链里的分享链接"
    );

    app.press("text:导入").unwrap();
    app.wait_for_gone("text:导入节点", IMPORT_WRITE_WAIT)
        .unwrap();
    app.wait_for_within("text:Tokyo 01", IMPORT_WRITE_WAIT)
        .unwrap();

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn deep_links_during_sharing_keep_the_first_request_until_consumed() {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("sharing-links", &["本地节点"]);
    let mut app = Headless::start(EngineConfig::new(claimed_root())).unwrap();
    app.wait_for_within("id:console-menu", Duration::from_secs(10))
        .unwrap();
    app.press("id:console-menu").unwrap();
    app.press("id:share-view").unwrap();
    app.wait_for_within("id:private-workspace", Duration::from_secs(10))
        .unwrap();
    let other = TOKYO_LINK.replace("tokyo.example.com", "other.example.com");
    for link in [TOKYO_LINK, &other, TOKYO_LINK] {
        app.send_url_scheme(&format!("xun-desktop://{link}"));
        app.settle();
        assert_eq!(app.screen().count("id:paste-input").unwrap(), 0);
        assert_eq!(app.screen().count("text:/example.com/").unwrap(), 0);
    }
    app.press("id:leave-share-view").unwrap();
    wait_for_import_dialog(&mut app);
    app.wait_for_within("text:/请重新导入其余链接/", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:paste-input").unwrap(),
        Some(TOKYO_LINK)
    );
    app.press("text:取消").unwrap();
    app.settle();
    assert_eq!(app.screen().count("id:paste-input").unwrap(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn deep_links_preserve_open_editor_and_closed_paste_draft() {
    let _guard = EnvGuard::acquire();
    let dir = preset_empty_dir("import-preserve-links");
    let mut app = Headless::start(EngineConfig::new(claimed_root())).unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);
    let url = format!("xun-desktop://{TOKYO_LINK}");
    app.send_url_scheme(&url);
    app.wait_for_within("text:/请先完成当前编辑/", Duration::from_secs(5))
        .unwrap();
    assert_eq!(
        app.screen()
            .input_text("id:paste-input")
            .unwrap()
            .unwrap_or_default(),
        ""
    );
    app.type_text("id:paste-input", "草稿").unwrap();
    app.press("text:取消").unwrap();
    app.send_url_scheme(&url);
    app.wait_for_within("text:/已保留粘贴草稿/", Duration::from_secs(5))
        .unwrap();
    assert_eq!(app.screen().count("id:paste-input").unwrap(), 0);
    open_import_dialog(&mut app);
    assert_eq!(
        app.screen().input_text("id:paste-input").unwrap(),
        Some("草稿")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn deep_link_without_a_share_link_explains_why_import_stays_closed() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-deep-link-empty");

    let mut app =
        Headless::start_with_link(EngineConfig::new(claimed_root()), "xun-desktop://settings")
            .unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/深链里没有 vless:// 链接/", Duration::from_secs(10))
        .unwrap();
    assert!(
        app.screen().matches("text:导入节点") != Ok(true),
        "不带分享链接的深链不应打开导入框"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn import_dialog_clipboard_paste_extracts_links_from_mixed_text() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-clipboard");

    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);
    paste_clipboard(&mut app, format!("服务器清单\n{TOKYO_LINK}\n随便一句\n"));
    app.wait_for_within("text:tokyo.example.com:443", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().input_text("id:paste-input").unwrap(),
        Some(TOKYO_LINK),
        "混合文本只应提取分享链接"
    );
    assert_eq!(
        app.screen().count("id:node-import-card").unwrap(),
        1,
        "粘贴后导入框应保持打开"
    );

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn import_dialog_clipboard_paste_reports_an_empty_clipboard() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-clipboard-empty");

    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    open_import_dialog(&mut app);
    paste_clipboard(&mut app, "这里没有可导入的链接");
    app.wait_for_within("text:/剪贴板里没有 vless:// 链接/", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        app.screen().count("id:node-import-card").unwrap(),
        1,
        "剪贴板没有链接时导入框应保持打开"
    );
    assert_eq!(app.screen().input_text("id:paste-input").unwrap(), Some(""));
    assert_empty_paste_has_no_persistent_hints(&app);

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn add_node_icon_replaces_removed_menu_imports_in_both_views() {
    let _guard = EnvGuard::acquire();
    let (data_dir, _) = common::preset_data_dir("import-entries", &["香港 01"]);
    let mut app = common::desktop_app();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1120.0),
        nsh_core::Points(760.0),
    ))
    .unwrap();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:console-add-node", Duration::from_secs(10))
        .unwrap();
    assert_icon_only_add_node(&app);
    app.press("id:console-add-node").unwrap();
    wait_for_import_dialog(&mut app);
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:paste-input", Duration::from_secs(10))
        .unwrap();

    assert_more_menu_has_no_import_entries(&mut app);
    app.press("高级视图").unwrap();
    app.wait_for_gone("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("id:node-list", Duration::from_secs(10))
        .unwrap();
    common::wait_for_saved_view(&mut app, &data_dir, xrz_model::ConsoleView::Advanced);
    app.wait_for_within("id:console-add-node", Duration::from_secs(10))
        .unwrap();
    assert_icon_only_add_node(&app);
    app.press("id:console-add-node").unwrap();
    wait_for_import_dialog(&mut app);
    app.press_key("escape").unwrap();
    app.wait_for_gone("id:paste-input", Duration::from_secs(10))
        .unwrap();

    assert_more_menu_has_no_import_entries(&mut app);
    app.press("默认视图").unwrap();
    app.wait_for_gone("role:menuitem[设置…]", Duration::from_secs(10))
        .unwrap();
    common::wait_for_saved_view(&mut app, &data_dir, xrz_model::ConsoleView::Default);

    drop(app);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn import_update_preview_keeps_local_name_note_and_identity() {
    let _guard = EnvGuard::acquire();
    let data_dir = preset_empty_dir("import-update");
    let store = xrz_model::Store::new(&data_dir);
    let mut node = xrz_share::parse(TOKYO_LINK)
        .map(|url| xrz_model::Node::from(&url))
        .expect("parse");
    let original_id = node.id.clone();
    node.name = "本地名称".to_owned();
    node.note = Some("本地备注".to_owned());
    store
        .save_nodes(std::slice::from_ref(&node))
        .expect("save nodes");
    let updated = TOKYO_LINK.replace("&flow=xtls-rprx-vision", "");
    let mut settings = store.load_settings();
    settings.current_node = Some(original_id.clone());
    store.save_settings(&settings).unwrap();
    let _probe = common::stub_refused_probe();

    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))
        .unwrap();
    app.press("运行检测").unwrap();
    app.wait_for_within("text:TCP 端口被拒绝", Duration::from_secs(10))
        .unwrap();
    open_import_dialog_with_nodes(&mut app);
    app.type_text("id:paste-input", &updated).unwrap();
    app.wait_for_within("id:paste-update", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "text:更新仅替换连接参数，保留本地名称和备注",
        Duration::from_secs(10),
    )
    .unwrap();
    app.wait_for_within("text:/flow：Vision → 无/", Duration::from_secs(10))
        .unwrap();
    app.press("text:导入").unwrap();
    app.wait_for_within(
        "text:/已更新 本地名称，保留本地名称和备注/",
        IMPORT_WRITE_WAIT,
    )
    .unwrap();
    app.wait_for_gone("text:导入节点", IMPORT_WRITE_WAIT)
        .unwrap();

    let stored = xrz_model::Store::new(&data_dir).load_nodes();
    assert_eq!(stored.len(), 1);
    app.wait_for_gone("id:console-probe-receipt", Duration::from_secs(5))
        .unwrap();
    assert_eq!(stored[0].id, original_id);
    assert_eq!(stored[0].name, "本地名称");
    assert_eq!(stored[0].note.as_deref(), Some("本地备注"));
    assert_eq!(stored[0].flow, xrz_model::Flow::None);

    let _ = std::fs::remove_dir_all(&data_dir);
}

fn exit_for_draft_check(app: &mut Headless) -> Option<nsh_core::AlertDialogRequest> {
    app.answer_dialogs_myself();
    app.quit_request().unwrap();
    app.pending_dialog().cloned()
}

fn answer_exit(app: &mut Headless, label: &str) {
    app.answer_dialog(nsh_testing::DialogAnswer::Press(label.to_owned()))
        .unwrap_or_else(|error| panic!("无法回答 {label}：{error}"));
}

#[test]
fn exit_confirmation_lists_node_draft_scopes_without_clearing_on_cancel() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let dir = preset_empty_dir("import-exit-draft");
    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))?;

    open_import_dialog(&mut app);
    app.press("text:手动填写")?;
    app.type_text("id:m-address", "192.0.2.10")?;
    let dialog = exit_for_draft_check(&mut app).expect("未提交手动草稿应先确认");
    let message = dialog.message.unwrap_or_default();
    assert!(message.contains("手动填写的节点"), "{message}");
    assert!(message.contains("尚未保存"), "{message}");
    assert!(
        !message.contains("192.0.2.10"),
        "退出确认不得泄露输入：{message}"
    );
    answer_exit(&mut app, "返回编辑");
    assert_eq!(
        app.screen().input_text("id:m-address")?,
        Some("192.0.2.10"),
        "取消退出必须保留未提交输入"
    );
    assert!(app.screen().count("id:node-import-card")? == 1);
    assert!(xrz_model::Store::new(&dir).load_nodes().is_empty());

    app.press("text:取消")?;
    app.wait_for_gone("id:node-import-card", Duration::from_secs(10))?;
    let dialog = exit_for_draft_check(&mut app).expect("关闭对话框后草稿仍未提交");
    assert!(
        dialog
            .message
            .unwrap_or_default()
            .contains("手动填写的节点")
    );
    answer_exit(&mut app, "返回编辑");
    open_import_dialog(&mut app);
    assert_eq!(
        app.screen().input_text("id:m-address")?,
        Some("192.0.2.10"),
        "取消不清理，重开仍应看到原草稿"
    );
    app.press("text:取消")?;
    app.wait_for_gone("id:node-import-card", Duration::from_secs(10))?;
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn edited_node_exit_checks_changes_and_explicit_discard() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let (dir, _) = common::preset_data_dir("exit-node-edit", &["香港 01"]);
    let mut app = common::desktop_app();
    app.wait_for("id:console-node-edit")?;
    app.press("id:console-node-edit")?;
    app.wait_for("text:编辑节点")?;
    app.clear("id:m-name")?;
    app.type_text("id:m-name", "敏感的节点名")?;
    let message = exit_for_draft_check(&mut app).unwrap().message.unwrap();
    assert!(message.contains("正在编辑的节点") && !message.contains("敏感"));
    answer_exit(&mut app, "返回编辑");
    assert_eq!(app.screen().input_text("id:m-name")?, Some("敏感的节点名"));
    app.press("text:取消")?;
    app.wait_for_gone("text:编辑节点", Duration::from_secs(5))?;
    app.press("id:console-node-edit")?;
    app.wait_for("text:编辑节点")?;
    assert_eq!(app.screen().input_text("id:m-name")?, Some("香港 01"));
    assert!(exit_for_draft_check(&mut app).is_none());
    assert_eq!(xrz_model::Store::new(&dir).load_nodes()[0].name, "香港 01");
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
    Ok(())
}

#[test]
fn saved_manual_draft_does_not_trigger_exit_confirmation() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let dir = preset_empty_dir("import-exit-saved");
    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))?;
    open_import_dialog(&mut app);
    app.press("text:手动填写")?;
    app.type_text("id:m-address", "192.0.2.10")?;
    app.type_text("id:m-port", "8443")?;
    app.type_text("id:m-uuid", "b831381d-6324-4d53-ad4f-8cda48b30811")?;
    app.press("text:导入")?;
    app.wait_for_gone("text:导入节点", IMPORT_WRITE_WAIT)?;
    assert_eq!(xrz_model::Store::new(&dir).load_nodes().len(), 1);

    let dialog = exit_for_draft_check(&mut app);
    assert!(dialog.is_none(), "保存完成后不应再要求放弃草稿：{dialog:?}");
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn abandoned_exit_clears_node_draft_after_confirmation() -> Result<(), String> {
    let _guard = EnvGuard::acquire();
    let dir = preset_empty_dir("import-exit-discard");
    let mut app = common::desktop_app();
    app.wait_for_within("已停止", Duration::from_secs(10))?;
    open_import_dialog(&mut app);
    app.type_text("id:paste-input", TOKYO_LINK)?;
    app.wait_for_within("text:tokyo.example.com:443", Duration::from_secs(10))?;
    let dialog = exit_for_draft_check(&mut app).expect("未导入链接应触发确认");
    let message = dialog.message.unwrap_or_default();
    assert!(message.contains("未导入链接"), "{message}");
    assert!(!message.contains("tokyo.example.com"), "{message}");
    answer_exit(&mut app, "放弃并退出");
    app.wait_for_within("text:/退出|正在退出|清理完成/", Duration::from_secs(10))?;
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}
