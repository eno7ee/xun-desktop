use crate::common;
use crate::common::EnvGuard;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nsh_engine::Root;
use nsh_testing::Headless;
use xrz_model::{
    DefaultOutbound, DnsPrefs, DomainStrategy, RoutingMode, RoutingPrefs, RuleAction,
    RuleConditions, RuleKind, RuleNetwork, RuleProtocol, Settings, Store,
};

fn start_app() -> Headless {
    common::manual_ui(Root::of::<xrz_app::settings_window::SectionRoutingHost>())
}

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn preset(tag: &str, settings: Settings) -> TempDir {
    let dir = common::temp_data_dir(tag);
    let store = Store::new(&dir);
    store.save_settings(&settings).expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };
    TempDir(dir)
}

fn preset_with_nodes(tag: &str, settings: Settings, names: &[&str]) -> TempDir {
    let dir = common::temp_data_dir(tag);
    let store = Store::new(&dir);
    let nodes: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let mut node = common::unreachable_reality_node(name, &format!("n{index}"));
            node.name = (*name).to_owned();
            node
        })
        .collect();
    store.save_nodes(&nodes).expect("保存节点");
    store.save_settings(&settings).expect("保存设置");
    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", &dir) };
    TempDir(dir)
}

fn pump(app: &mut Headless) {
    app.wait(Duration::from_millis(200)).expect("推进 UI 泵");
}

fn wait_settings(dir: &Path, msg: &str, ok: impl Fn(&Settings) -> bool) -> Settings {
    let store = Store::new(dir);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let settings = store.load_settings();
        if ok(&settings) {
            return settings;
        }
        assert!(Instant::now() < deadline, "{msg}（最后读到：{settings:?}）");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn settle(app: &mut Headless, selector: &str) {
    app.wait_for_within(selector, Duration::from_secs(10))
        .unwrap_or_else(|error| panic!("等待 {selector} 失败：{error}"));
}

#[test]
fn strategy_controls_save_full_prefs_preserve_mode_and_restore_history() {
    let _guard = EnvGuard::acquire();
    let mut initial = Settings::default();
    initial.routing.mode = RoutingMode::Global;
    let dir = preset("routing-controls-strategy", initial.clone());
    let mut app = start_app();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1000.0),
        nsh_core::Points(900.0),
    ))
    .unwrap();
    settle(&mut app, "id:routing-strategy");

    app.press("高级策略").unwrap();
    let fixed = "text:固定代理 · 不解析域名匹配规则";
    settle(&mut app, fixed);
    app.press("label:域名策略：按需解析").unwrap();
    settle(
        &mut app,
        "text:/草稿：按需解析，IP 匹配可能查询 DNS，未必命中/",
    );
    app.press("label:默认出口：直连").unwrap();
    common::wait_enabled(&mut app, "保存", true, "策略改动后应可保存");
    app.press("保存").unwrap();

    let saved = wait_settings(&dir.0, "策略与默认出口应落盘", |settings| {
        settings.routing.domain_strategy == DomainStrategy::IpOnDemand
            && settings.routing.default_outbound == DefaultOutbound::Direct
    });
    assert_eq!(saved.routing.mode, RoutingMode::Global);
    settle(&mut app, "id:routing-history-restore");

    app.press("id:routing-history-restore").unwrap();
    settle(&mut app, "id:routing-history-dirty");
    settle(&mut app, fixed);
    let restored_saved = Store::new(&dir.0).load_settings();
    assert_eq!(
        restored_saved.routing.domain_strategy,
        DomainStrategy::IpOnDemand,
        "回退只改草稿，不直接落盘"
    );
    assert_eq!(
        restored_saved.routing.default_outbound,
        DefaultOutbound::Direct
    );

    app.press("label:域名策略：未命中时解析").unwrap();
    let selected = "text:/草稿：未命中时解析，IP 匹配可能查询 DNS，未必命中/";
    settle(&mut app, selected);
    app.wait_for_within("设置未保存", Duration::from_secs(10))
        .unwrap();
    app.press("id:routing-history-restore").unwrap();
    pump(&mut app);
    assert!(
        app.screen().matches("id:routing-history-dirty").unwrap(),
        "草稿有未保存改动时稳定提示应保留"
    );
    assert!(
        app.screen().matches(selected).unwrap(),
        "被拒绝的回退不应覆盖与上次快照不同的草稿编辑"
    );
    assert!(
        app.screen().enabled("保存").unwrap(),
        "有未保存改动时回退应被拒绝，且草稿保持可保存"
    );
    let refused_saved = Store::new(&dir.0).load_settings();
    assert_eq!(
        refused_saved.routing.domain_strategy,
        DomainStrategy::IpOnDemand
    );
    assert_eq!(
        refused_saved.routing.default_outbound,
        DefaultOutbound::Direct
    );

    app.press("保存").unwrap();
    let restored = wait_settings(
        &dir.0,
        "被拒绝后的草稿仍可再次保存",
        |settings| {
            settings.routing.domain_strategy == DomainStrategy::IpIfNonMatch
                && settings.routing.default_outbound == DefaultOutbound::Proxy
        },
    );
    assert_eq!(restored.routing.mode, RoutingMode::Global);
}

#[test]
fn rule_conditions_markers_quality_and_import_preview_stay_complete() {
    let _guard = EnvGuard::acquire();
    let mut settings = Settings::default();
    let second = settings
        .routing
        .add_rule(RuleKind::Domain, "example.com", RuleAction::Proxy)
        .expect("seed rule");
    if let Some(rule) = settings
        .routing
        .rules
        .iter_mut()
        .find(|rule| rule.id == second)
    {
        rule.conditions = RuleConditions {
            ips: vec!["198.51.100.0/24".to_owned()],
            source_ports: vec!["1000-2000".to_owned()],
            network: RuleNetwork::Tcp,
            inbound_tags: vec!["socks-in".to_owned()],
            ..RuleConditions::default()
        };
    }
    let dir = preset("routing-controls-rules", settings);
    let mut app = start_app();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1000.0),
        nsh_core::Points(1100.0),
    ))
    .unwrap();
    settle(&mut app, "id:routing-rule-row");
    app.wait_for_within("text:/IP 198\\.51\\.100\\.0\\/24/", Duration::from_secs(10))
        .unwrap();

    app.press("id:routing-rule-row >> nth=1 >> label:更多操作")
        .unwrap();
    app.press("编辑规则…").unwrap();
    settle(&mut app, "id:rule-pattern");
    app.wait_for_within("4 项高级条件", Duration::from_secs(10))
        .unwrap();
    app.clear("id:rule-pattern").unwrap();
    app.type_text("id:rule-pattern", "full:example.org")
        .unwrap();
    app.press("id:settings-form-actions >> text:更新草稿")
        .unwrap();
    app.wait_for_within("text:full:example.org", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within("text:/来源端口 1000-2000/", Duration::from_secs(10))
        .unwrap();

    app.press("添加规则").unwrap();
    settle(&mut app, "id:rule-pattern");
    app.type_text("id:rule-pattern", "cond.example;extra.example")
        .unwrap();
    app.press("id:rule-advanced-toggle").unwrap();
    assert_eq!(app.screen().count("id:rule-ips"), Ok(0));
    app.press("目标 IP").unwrap();
    app.press("入站标签").unwrap();
    app.press("连接协议").unwrap();
    settle(&mut app, "id:rule-ips");
    assert_eq!(app.screen().count("id:rule-domains"), Ok(0));
    app.type_text("id:rule-ips", "192.0.2.0/24").unwrap();
    app.press("label:网络协议：TCP").unwrap();
    app.type_text("id:rule-inbound-tags", "ghost-in").unwrap();
    app.press("加入草稿").unwrap();
    app.wait_for_within("text:domain:cond.example", Duration::from_secs(10))
        .unwrap();
    settle(&mut app, "text:新增");
    settle(&mut app, "id:routing-quality-issues");
    app.press("查看问题").unwrap();
    app.wait_for_within(
        "text:/入站 tag 不存在于当前本地入站：ghost-in/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.press("id:settings-form-actions >> text:关闭").unwrap();

    app.press("label:启用规则 geoip:private").unwrap();
    app.wait_for_within("text:已修改", Duration::from_secs(10))
        .unwrap();
    app.press("id:routing-rule-row >> nth=0 >> label:下移规则")
        .unwrap();
    app.wait_for_within("text:已移动", Duration::from_secs(10))
        .unwrap();

    common::wait_enabled(&mut app, "保存", true, "规则改动后应可保存");
    app.press("保存").unwrap();
    let saved = wait_settings(&dir.0, "规则改动应落盘", |settings| {
        settings.routing.rules.len() == 3
            && settings
                .routing
                .rules
                .iter()
                .any(|rule| rule.pattern == "domain:cond.example")
    });
    let edited = saved
        .routing
        .rules
        .iter()
        .find(|rule| rule.pattern == "full:example.org")
        .expect("保留条件的规则");
    assert_eq!(edited.conditions.ips, vec!["198.51.100.0/24".to_owned()]);
    assert_eq!(edited.conditions.source_ports, vec!["1000-2000".to_owned()]);
    assert_eq!(edited.conditions.network, RuleNetwork::Tcp);
    assert_eq!(edited.conditions.inbound_tags, vec!["socks-in".to_owned()]);
    let added = saved
        .routing
        .rules
        .iter()
        .find(|rule| rule.pattern == "domain:cond.example")
        .expect("新增组合条件规则");
    assert_eq!(
        added.conditions.domains,
        vec!["domain:extra.example".to_owned()]
    );
    assert_eq!(added.conditions.ips, vec!["192.0.2.0/24".to_owned()]);
    assert_eq!(added.conditions.network, RuleNetwork::Tcp);
    assert_eq!(added.conditions.inbound_tags, vec!["ghost-in".to_owned()]);
    assert_eq!(saved.routing.rules[0].pattern, "full:example.org");
    assert!(!saved.routing.rules[1].enabled);

    app.press("更多").unwrap();
    app.press("导入规则…").unwrap();
    settle(&mut app, "id:rule-import-input");
    let import_json = r#"{
        "format":"xun-routing-rules",
        "version":1,
        "rules":[
            {
                "kind":"domain",
                "pattern":"import.example",
                "action":"proxy",
                "ips":["203.0.113.0/24"],
                "network":"udp"
            }
        ]
    }"#;
    app.type_text("id:rule-import-input", import_json).unwrap();
    settle(&mut app, "id:rule-import-preview");
    app.wait_for_within(
        "text:/IP 203\\.0\\.113\\.0\\/24 · 网络 UDP/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.press("取消").unwrap();
    pump(&mut app);
}

#[test]
fn dns_controls_parse_lists_manage_hosts_cache_and_presets() {
    let _guard = EnvGuard::acquire();
    let dir = preset("routing-controls-dns", Settings::default());
    let mut app = start_app();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1000.0),
        nsh_core::Points(1200.0),
    ))
    .unwrap();
    settle(&mut app, "id:routing-strategy");
    app.press("DNS").unwrap();
    settle(&mut app, "id:dns-hosts");

    app.press("添加服务器").unwrap();
    settle(&mut app, "id:dns-address");
    app.type_text("id:dns-address", "https://dns.example/dns-query")
        .unwrap();
    app.type_text(
        "id:dns-domains",
        "example.com; example.org,full:api.example.net",
    )
    .unwrap();
    app.press("加入草稿").unwrap();
    app.wait_for_within(
        "text:https://dns.example/dns-query",
        Duration::from_secs(10),
    )
    .unwrap();

    app.press("阿里 DNS").unwrap();
    app.wait_for_within("text:udp://223.5.5.5:53", Duration::from_secs(10))
        .unwrap();
    settle(&mut app, "text:阿里 DNS · 全部域名");
    let screen = app.screen();
    let top = |s| screen.layout(s).unwrap().unwrap().bounds.origin.y.0;
    assert!(top("id:dns-transport >> nth=0") < top("text:常用预设"));
    assert!(top("text:常用预设") < top("text:查询策略"));
    assert!(top("text:查询策略") < top("id:dns-hosts"));
    app.press("阿里 DNS").unwrap();
    app.wait_for_within("text:/阿里 DNS 预设已在列表中/", Duration::from_secs(10))
        .unwrap();

    app.press("添加映射").unwrap();
    settle(&mut app, "id:dns-host-domain");
    app.type_text("id:dns-host-domain", "local.test").unwrap();
    app.type_text("id:dns-host-ips", "192.0.2.9, 2001:db8::9")
        .unwrap();
    app.press("加入草稿").unwrap();
    app.wait_for_within("text:local.test", Duration::from_secs(10))
        .unwrap();

    app.press("添加映射").unwrap();
    settle(&mut app, "id:dns-host-domain");
    app.type_text("id:dns-host-domain", "alt.test").unwrap();
    app.type_text("id:dns-host-ips", "192.0.2.10").unwrap();
    app.press("加入草稿").unwrap();
    app.wait_for_within("text:alt.test", Duration::from_secs(10))
        .unwrap();

    app.press("id:dns-host-row >> nth=0 >> label:下移 Hosts")
        .unwrap();
    app.press("id:dns-host-row >> nth=1 >> label:更多操作")
        .unwrap();
    app.press("编辑 Hosts…").unwrap();
    settle(&mut app, "id:dns-host-ips");
    app.clear("id:dns-host-ips").unwrap();
    app.type_text("id:dns-host-ips", "192.0.2.11").unwrap();
    app.press("id:settings-form-actions >> text:更新草稿")
        .unwrap();
    app.wait_for_within("text:/192\\.0\\.2\\.11/", Duration::from_secs(10))
        .unwrap();

    app.press("添加映射").unwrap();
    settle(&mut app, "id:dns-host-domain");
    app.type_text("id:dns-host-domain", "drop.test").unwrap();
    app.type_text("id:dns-host-ips", "192.0.2.12").unwrap();
    app.press("加入草稿").unwrap();
    app.wait_for_within("text:drop.test", Duration::from_secs(10))
        .unwrap();
    app.press("id:dns-host-row >> nth=2 >> label:更多操作")
        .unwrap();
    app.press("删除 Hosts").unwrap();
    app.wait_for_gone("text:drop.test", Duration::from_secs(10))
        .unwrap();

    app.press("label:DNS 缓存：禁用").unwrap();
    common::wait_enabled(&mut app, "保存", true, "DNS 改动后应可保存");
    app.press("保存").unwrap();

    let saved = wait_settings(&dir.0, "DNS 完整改动应落盘", |settings| {
        settings.dns.servers.len() == 2 && settings.dns.disable_cache
    });
    assert_eq!(
        saved.dns.servers[0].address,
        "https://dns.example/dns-query"
    );
    assert_eq!(
        saved.dns.servers[0].domains,
        vec![
            "example.com".to_owned(),
            "example.org".to_owned(),
            "full:api.example.net".to_owned()
        ]
    );
    assert_eq!(saved.dns.servers[1].address, "udp://223.5.5.5:53");
    let hosts = &saved.dns.hosts;
    assert_eq!(hosts.len(), 2);
    assert_eq!(hosts[0].domain, "alt.test");
    assert_eq!(hosts[0].ips, vec!["192.0.2.10".to_owned()]);
    assert_eq!(hosts[1].domain, "local.test");
    assert_eq!(hosts[1].ips, vec!["192.0.2.11".to_owned()]);
    assert_eq!(saved.routing, RoutingPrefs::default());
    assert_ne!(saved.dns, DnsPrefs::default());
}

#[test]
fn protocol_sniffing_guides_only_protocol_rule_and_reports_udp_conflict() {
    let _guard = EnvGuard::acquire();
    let dir = preset("routing-controls-sniffing", Settings::default());
    let mut app = start_app();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1000.0),
        nsh_core::Points(1200.0),
    ))
    .unwrap();
    settle(&mut app, "id:routing-strategy");
    app.press("高级策略").unwrap();
    let scope = "text:仅在本机 SOCKS TCP 和 HTTP CONNECT 隧道中识别 HTTP/TLS 供分流，不解密载荷，调试日志可能含域名。";
    settle(
        &mut app,
        "id:routing-sniffing >> text:SOCKS TCP / HTTP CONNECT · 调试日志可能含域名",
    );
    let panel_details = "id:routing-sniffing >> text:/UDP 和普通 HTTP 代理请求不走嗅探/";
    assert!(!app.screen().matches(panel_details).unwrap());
    app.press("id:routing-sniffing >> label:查看适用范围")
        .unwrap();
    settle(&mut app, panel_details);
    settle(&mut app, &format!("id:routing-sniffing >> {scope}"));
    settle(
        &mut app,
        "id:routing-sniffing >> text:/不记录载荷，不改写拨号目标（routeOnly: true）/",
    );
    app.press("id:routing-sniffing >> label:收起适用范围")
        .unwrap();
    app.wait_for_gone(panel_details, Duration::from_secs(10))
        .unwrap();
    assert!(!app.screen().enabled("保存").unwrap());

    app.press("添加规则").unwrap();
    settle(&mut app, "id:rule-pattern");
    app.press("id:rule-advanced-toggle").unwrap();
    app.press("目标端口").unwrap();
    app.press("连接协议").unwrap();
    settle(&mut app, "id:rule-ports");
    assert_eq!(
        app.screen().count("text:/同类目标可在主输入中批量填写/"),
        Ok(0)
    );
    let comma_hint = "text:/关键词中的逗号会保留/";
    assert!(!app.screen().matches(comma_hint).unwrap());
    app.press("role:button[格式说明]").unwrap();
    settle(&mut app, comma_hint);
    settle(&mut app, "text:/同类目标可在主输入中批量填写/");
    app.press("role:button[收起格式说明]").unwrap();
    app.wait_for_gone(comma_hint, Duration::from_secs(10))
        .unwrap();
    app.press("label:协议条件：TLS").unwrap();
    settle(&mut app, "id:rule-sniffing-guide");
    settle(
        &mut app,
        "id:settings-form-card >> text:整个规则档 · 调试日志可能含域名",
    );
    let exclusions = "id:settings-form-card >> text:/UDP 和普通 HTTP 代理请求不走嗅探/";
    assert!(!app.screen().matches(exclusions).unwrap());
    app.press("id:settings-form-card >> label:查看嗅探详情")
        .unwrap();
    settle(&mut app, &format!("id:settings-form-card >> {scope}"));
    settle(&mut app, exclusions);
    app.press("id:settings-form-card >> label:收起嗅探详情")
        .unwrap();
    app.wait_for_gone(exclusions, Duration::from_secs(10))
        .unwrap();
    settle(&mut app, "text:保存后 · 内核下次启动生效");
    app.press("添加规则时一并开启嗅探").unwrap();
    app.wait_for_gone("id:rule-sniffing-guide", Duration::from_secs(10))
        .unwrap();
    settle(&mut app, "id:rule-sniffing-consent");
    assert!(!app.screen().matches("id:rule-sniffing-enable").unwrap());
    app.wait_for_within("text:嗅探开启 · 仅写入草稿", Duration::from_secs(10))
        .unwrap();

    app.press("label:网络协议：UDP").unwrap();
    settle(&mut app, "id:rule-protocol-udp-warning");
    app.wait_for_within(
        "text:/协议条件只适用于 TCP，不能与 UDP 组合/",
        Duration::from_secs(10),
    )
    .unwrap();
    app.press("label:网络协议：不限").unwrap();
    app.wait_for_gone("id:rule-protocol-udp-warning", Duration::from_secs(10))
        .unwrap();
    settle(&mut app, "id:rule-protocol-only-hint");
    app.press("id:settings-form-actions >> text:加入草稿")
        .unwrap();
    app.wait_for_within("text:仅协议 · TLS", Duration::from_secs(10))
        .unwrap();
    app.wait_for_within(
        "id:routing-rule-row >> nth=1 >> text:条件",
        Duration::from_secs(10),
    )
    .unwrap();
    assert_eq!(
        app.screen()
            .count("id:routing-rule-row >> nth=1 >> text:域名"),
        Ok(0)
    );
    app.wait_for_within("text:出口：跟随当前节点", Duration::from_secs(10))
        .unwrap();

    common::wait_enabled(&mut app, "保存", true, "协议规则改动后应可保存");
    assert_eq!(
        Store::new(&dir.0).load_settings().routing,
        Settings::default().routing
    );
    app.press("保存").unwrap();
    let saved = wait_settings(
        &dir.0,
        "协议嗅探与仅协议规则应落盘",
        |settings| {
            settings.routing.sniffing
                && settings.routing.rules.iter().any(|rule| {
                    rule.pattern.is_empty() && rule.conditions.protocol == Some(RuleProtocol::Tls)
                })
        },
    );
    let rule = saved
        .routing
        .rules
        .iter()
        .find(|rule| rule.conditions.protocol == Some(RuleProtocol::Tls))
        .expect("仅协议规则");
    assert_eq!(rule.action, RuleAction::Proxy);
    assert!(rule.pattern.is_empty());

    app.press("label:协议嗅探").unwrap();
    settle(&mut app, "id:routing-sniffing-refused");
    app.wait_for_within(
        "text:/请先停用或移除后再关闭协议嗅探/",
        Duration::from_secs(10),
    )
    .unwrap();
    let still_on = Store::new(&dir.0).load_settings();
    assert!(still_on.routing.sniffing);

    app.press("添加规则").unwrap();
    settle(&mut app, "id:rule-advanced-toggle");
    app.press("id:rule-advanced-toggle").unwrap();
    app.press("目标端口").unwrap();
    app.press("连接协议").unwrap();
    settle(&mut app, "id:rule-ports");
    app.press("label:协议条件：HTTP").unwrap();
    settle(&mut app, "text:当前草稿已开启协议嗅探。");
    for id in [
        "id:rule-sniffing-guide",
        "id:rule-sniffing-enable",
        "id:rule-sniffing-consent",
    ] {
        assert!(!app.screen().matches(id).unwrap(), "已启用时不应显示 {id}");
    }
    app.press("取消").unwrap();
}

#[test]
fn fixed_outlet_picker_distinguishes_names_and_clears_on_non_proxy() {
    let _guard = EnvGuard::acquire();
    let dir = preset_with_nodes(
        "routing-controls-fixed",
        Settings::default(),
        &["东京", "东京", "香港"],
    );
    let mut app = start_app();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1000.0),
        nsh_core::Points(1300.0),
    ))
    .unwrap();
    settle(&mut app, "id:routing-rule-row");
    app.press("添加规则").unwrap();
    settle(&mut app, "id:rule-pattern");
    app.type_text("id:rule-pattern", "full:fixed.example")
        .unwrap();
    app.press("id:rule-fixed-node").unwrap();
    settle(&mut app, "id:rule-fixed-node-search");
    app.wait_for_within("text:东京 · 节点 02", Duration::from_secs(10))
        .unwrap();
    app.press("text:东京 · 节点 02").unwrap();
    settle(&mut app, "id:rule-fixed-node >> text:东京 · 节点 02");
    app.press("id:settings-form-actions >> text:加入草稿")
        .unwrap();
    app.wait_for_within("text:固定出口：东京 · 节点 02", Duration::from_secs(10))
        .unwrap();

    app.press("id:routing-rule-row >> nth=1 >> label:更多操作")
        .unwrap();
    app.press("编辑规则…").unwrap();
    settle(&mut app, "id:rule-pattern");
    app.wait_for_gone("role:menuitem[编辑规则…]", Duration::from_secs(10))
        .unwrap();
    app.press("id:rule-fixed-node-follow").unwrap();
    settle(&mut app, "id:rule-fixed-node >> text:跟随当前节点");
    app.press("id:rule-fixed-node").unwrap();
    settle(&mut app, "id:rule-fixed-node-search");
    app.press("text:香港").unwrap();
    settle(&mut app, "id:rule-fixed-node >> text:香港");
    app.press("id:settings-form-actions >> text:更新草稿")
        .unwrap();
    app.wait_for_within("text:固定出口：香港", Duration::from_secs(10))
        .unwrap();

    app.press("id:routing-rule-row >> nth=1 >> label:更多操作")
        .unwrap();
    app.press("编辑规则…").unwrap();
    settle(&mut app, "id:rule-pattern");
    app.press("label:规则动作：直连").unwrap();
    app.wait_for_gone("id:rule-fixed-node-row", Duration::from_secs(10))
        .unwrap();
    app.press("id:settings-form-actions >> text:更新草稿")
        .unwrap();
    app.wait_for_within("text:full:fixed.example", Duration::from_secs(10))
        .unwrap();
    assert_eq!(app.screen().count("id:routing-rule-outlet").unwrap(), 0);

    common::wait_enabled(&mut app, "保存", true, "固定出口改动后应可保存");
    app.press("保存").unwrap();
    let saved = wait_settings(&dir.0, "固定出口改动应落盘", |settings| {
        settings.routing.rules.iter().any(|rule| {
            rule.pattern == "full:fixed.example"
                && rule.action == RuleAction::Direct
                && rule.fixed_node_id.is_none()
        })
    });
    assert!(
        saved
            .routing
            .rules
            .iter()
            .all(|rule| rule.fixed_node_id.is_none())
    );
}

#[test]
fn missing_fixed_node_is_visible_without_id_and_blocks_save() {
    let _guard = EnvGuard::acquire();
    let mut settings = Settings::default();
    let id = settings
        .routing
        .add_rule(RuleKind::Domain, "missing.example", RuleAction::Proxy)
        .expect("seed rule");
    if let Some(rule) = settings.routing.rules.iter_mut().find(|rule| rule.id == id) {
        rule.fixed_node_id = Some("ghost-node-xyz".to_owned());
    }
    let dir = preset_with_nodes("routing-controls-missing", settings, &["东京"]);
    let mut app = start_app();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1000.0),
        nsh_core::Points(1200.0),
    ))
    .unwrap();
    settle(&mut app, "text:固定出口：节点已丢失");
    assert!(
        !app.screen().matches("text:/ghost-node-xyz/").unwrap(),
        "界面不得显示固定节点 ID"
    );

    app.press("id:routing-rule-row >> nth=1 >> label:更多操作")
        .unwrap();
    app.press("编辑规则…").unwrap();
    settle(&mut app, "id:rule-fixed-node-missing");
    app.press("取消").unwrap();
    pump(&mut app);

    app.press("高级策略").unwrap();
    app.press("label:域名策略：按需解析").unwrap();
    common::wait_enabled(&mut app, "保存", true, "草稿改动后应可保存");
    app.press("保存").unwrap();
    settle(
        &mut app,
        "text:/固定节点已不存在，请重新选择节点或改为跟随当前节点/",
    );
    assert!(
        app.screen().matches("text:固定出口：节点已丢失").unwrap(),
        "保存失败后草稿缺失提示应保留"
    );
    let stored = Store::new(&dir.0).load_settings();
    assert_eq!(stored.routing.domain_strategy, DomainStrategy::AsIs);
    let rule = stored
        .routing
        .rules
        .iter()
        .find(|rule| rule.pattern == "missing.example")
        .expect("规则仍在已保存设置");
    assert_eq!(rule.fixed_node_id.as_deref(), Some("ghost-node-xyz"));
}

#[test]
fn staged_sniffing_consent_requires_commit_and_resets_on_reopen() {
    let _guard = EnvGuard::acquire();
    let dir = preset("routing-controls-consent", Settings::default());
    let mut app = start_app();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1000.0),
        nsh_core::Points(1200.0),
    ))
    .unwrap();
    settle(&mut app, "高级策略");
    app.press("高级策略").unwrap();
    settle(&mut app, "id:routing-sniffing");
    assert!(!app.screen().enabled("保存").unwrap(), "初始草稿不应可保存");

    app.press("添加规则").unwrap();
    settle(&mut app, "id:rule-pattern");
    app.press("id:rule-advanced-toggle").unwrap();
    app.press("目标端口").unwrap();
    app.press("连接协议").unwrap();
    settle(&mut app, "id:rule-ports");
    app.press("label:协议条件：TLS").unwrap();
    settle(&mut app, "id:rule-sniffing-guide");
    app.press("id:rule-sniffing-enable").unwrap();
    settle(&mut app, "id:rule-sniffing-consent");
    app.press("取消").unwrap();
    pump(&mut app);
    assert!(
        !app.screen().enabled("保存").unwrap(),
        "取消对话框后主面板不应因暂存同意而变脏"
    );
    assert_eq!(
        Store::new(&dir.0).load_settings().routing,
        Settings::default().routing
    );

    app.press("添加规则").unwrap();
    settle(&mut app, "id:rule-pattern");
    app.type_text("id:rule-pattern", "consent.example").unwrap();
    app.press("id:rule-advanced-toggle").unwrap();
    app.press("目标端口").unwrap();
    app.press("连接协议").unwrap();
    settle(&mut app, "id:rule-ports");
    app.press("label:协议条件：TLS").unwrap();
    settle(&mut app, "id:rule-sniffing-guide");
    app.press("id:rule-sniffing-enable").unwrap();
    settle(&mut app, "id:rule-sniffing-consent");
    app.press("label:协议条件：不限").unwrap();
    app.wait_for_gone("id:rule-sniffing-consent", Duration::from_secs(10))
        .unwrap();
    app.press("id:settings-form-actions >> text:加入草稿")
        .unwrap();
    app.wait_for_within("text:domain:consent.example", Duration::from_secs(10))
        .unwrap();
    common::wait_enabled(&mut app, "保存", true, "规则改动后应可保存");
    app.press("保存").unwrap();
    let saved = wait_settings(
        &dir.0,
        "未保留协议条件时不应合入嗅探",
        |settings| {
            settings
                .routing
                .rules
                .iter()
                .any(|rule| rule.pattern == "domain:consent.example")
        },
    );
    assert!(
        !saved.routing.sniffing,
        "提交时已不使用协议条件，不应合入暂存的嗅探开启"
    );
    let rule = saved
        .routing
        .rules
        .iter()
        .find(|rule| rule.pattern == "domain:consent.example")
        .expect("规则应存在");
    assert_eq!(rule.conditions.protocol, None);
}

#[test]
fn sniffing_can_be_preconfigured_in_global_mode_with_rules_only_note() {
    let _guard = EnvGuard::acquire();
    let mut initial = Settings::default();
    initial.routing.mode = RoutingMode::Global;
    let dir = preset("routing-controls-sniff-global", initial);
    let mut app = start_app();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1000.0),
        nsh_core::Points(1200.0),
    ))
    .unwrap();
    settle(&mut app, "高级策略");
    app.press("高级策略").unwrap();
    settle(&mut app, "id:routing-sniffing");
    let timing = "text:全局代理 · 切回规则档生效";
    let inactive = "id:routing-sniffing >> text:当前档位不启用嗅探";
    settle(&mut app, timing);
    settle(&mut app, inactive);
    app.press("role:button[查看适用范围]").unwrap();
    settle(&mut app, "id:routing-sniffing >> text:/routeOnly: true/");
    settle(&mut app, timing);
    settle(&mut app, inactive);
    app.press("role:button[收起适用范围]").unwrap();
    app.press("label:协议嗅探").unwrap();
    settle(&mut app, timing);
    settle(&mut app, inactive);
    common::wait_enabled(&mut app, "保存", true, "非规则档也应允许预配嗅探");
    app.press("保存").unwrap();
    let saved = wait_settings(
        &dir.0,
        "预配嗅探应落盘且保持全局档",
        |settings| settings.routing.sniffing,
    );
    assert_eq!(saved.routing.mode, RoutingMode::Global);
}

#[test]
fn fixed_outlet_picker_resets_query_after_close_and_reopen() {
    let _guard = EnvGuard::acquire();
    let _dir = preset_with_nodes(
        "routing-controls-fixed-reset",
        Settings::default(),
        &["东京", "东京", "香港"],
    );
    let mut app = start_app();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1000.0),
        nsh_core::Points(1300.0),
    ))
    .unwrap();
    settle(&mut app, "id:routing-rule-row");
    app.press("添加规则").unwrap();
    settle(&mut app, "id:rule-pattern");
    let search = "label:搜索已保存节点";
    for (query, key) in [
        ("不存在的节点", "escape"),
        ("东京", "enter"),
        ("香港", "escape"),
    ] {
        app.press("id:rule-fixed-node").unwrap();
        settle(&mut app, "id:rule-fixed-node-search >> text:香港");
        assert_eq!(app.screen().input_text(search).unwrap(), Some(""));
        app.type_text(search, query).unwrap();
        assert_eq!(app.screen().input_text(search).unwrap(), Some(query));
        app.press_key(key).unwrap();
        app.wait_for_gone("id:rule-fixed-node-search", Duration::from_secs(10))
            .unwrap();
        assert_eq!(
            app.screen()
                .accessibility_state("id:rule-fixed-node")
                .unwrap()
                .expanded,
            Some(false),
            "{key} 应关闭固定节点浮层"
        );
    }
    settle(&mut app, "id:rule-fixed-node >> text:东京 · 节点 01");
}

#[test]
fn fixed_outlet_survives_temporary_non_proxy_action_before_submit() {
    let _guard = EnvGuard::acquire();
    let dir = preset_with_nodes(
        "routing-controls-fixed-toggle",
        Settings::default(),
        &["东京", "香港"],
    );
    let mut app = start_app();
    app.set_viewport(nsh_core::Size::new(
        nsh_core::Points(1000.0),
        nsh_core::Points(1300.0),
    ))
    .unwrap();
    settle(&mut app, "id:routing-rule-row");
    app.press("添加规则").unwrap();
    settle(&mut app, "id:rule-pattern");
    app.type_text("id:rule-pattern", "full:keep.example")
        .unwrap();
    app.press("id:rule-fixed-node").unwrap();
    settle(&mut app, "id:rule-fixed-node-search");
    app.press("text:东京").unwrap();
    settle(&mut app, "id:rule-fixed-node >> text:东京");

    app.press("label:规则动作：直连").unwrap();
    app.wait_for_gone("id:rule-fixed-node-row", Duration::from_secs(10))
        .unwrap();
    app.press("label:规则动作：拦截").unwrap();
    pump(&mut app);
    app.press("label:规则动作：代理").unwrap();
    settle(&mut app, "id:rule-fixed-node-row");
    settle(&mut app, "id:rule-fixed-node >> text:东京");
    app.press("id:settings-form-actions >> text:加入草稿")
        .unwrap();
    app.wait_for_within("text:固定出口：东京", Duration::from_secs(10))
        .unwrap();

    common::wait_enabled(&mut app, "保存", true, "固定出口改动后应可保存");
    app.press("保存").unwrap();
    let saved = wait_settings(
        &dir.0,
        "临时切直连/拦截不应丢失固定节点",
        |settings| {
            settings.routing.rules.iter().any(|rule| {
                rule.pattern == "full:keep.example"
                    && rule.action == RuleAction::Proxy
                    && rule.fixed_node_id.as_deref() == Some("node-n0")
            })
        },
    );
    assert_eq!(
        saved
            .routing
            .rules
            .iter()
            .find(|rule| rule.pattern == "full:keep.example")
            .and_then(|rule| rule.fixed_node_id.as_deref()),
        Some("node-n0")
    );

    app.press("id:routing-rule-row >> nth=1 >> label:更多操作")
        .unwrap();
    app.press("编辑规则…").unwrap();
    settle(&mut app, "id:rule-pattern");
    app.press("id:rule-fixed-node-follow").unwrap();
    settle(&mut app, "id:rule-fixed-node >> text:跟随当前节点");
    app.press("id:settings-form-actions >> text:更新草稿")
        .unwrap();
    app.wait_for_gone("text:固定出口：东京", Duration::from_secs(10))
        .unwrap();
    common::wait_enabled(&mut app, "保存", true, "显式跟随改动后应可保存");
    app.press("保存").unwrap();
    let cleared = wait_settings(
        &dir.0,
        "显式选择跟随应清空固定节点",
        |settings| {
            settings
                .routing
                .rules
                .iter()
                .any(|rule| rule.pattern == "full:keep.example" && rule.fixed_node_id.is_none())
        },
    );
    assert_eq!(
        cleared
            .routing
            .rules
            .iter()
            .find(|rule| rule.pattern == "full:keep.example")
            .and_then(|rule| rule.fixed_node_id.as_deref()),
        None
    );
}
