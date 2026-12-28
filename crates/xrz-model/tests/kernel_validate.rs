use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;
use xrz_model::{
    DefaultOutbound, DomainStrategy, Node, RoutingMode, RoutingPrefs, RuleAction, RuleConditions,
    RuleNetwork, RuleProtocol, Settings, assemble, assemble_with_nodes,
};
use xrz_share::parse;

fn kernel_bin() -> Option<PathBuf> {
    if let Ok(raw) = std::env::var("XC_KERNEL_BIN") {
        let path = PathBuf::from(raw);
        if path.is_file() {
            return Some(path);
        }
    }
    let name = if cfg!(windows) { "xun.exe" } else { "xun" };
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../bin")
        .join(name);
    path.is_file().then_some(path)
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xrz-model-validate-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn reality_link_node() -> Node {
    Node::from(
        parse(
            "vless://a2c0b0e6-8f9c-4d1e-9a3b-2f6f8e7d5c4b@example.com:443\
         ?type=tcp&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg\
         &sid=6ba85179&sni=www.microsoft.com&fp=chrome&flow=xtls-rprx-vision",
        )
        .expect("parse"),
    )
}

#[test]
fn starter_geosite_presets_validate_and_match_without_ip_or_dns() {
    let Some(kernel) = kernel_bin() else {
        eprintln!("SKIP: 缺少内核");
        return;
    };
    let dir = temp_dir("starter");
    std::fs::write(
        dir.join("geosite.dat"),
        include_bytes!("../../../resources/geo/geosite.dat"),
    )
    .unwrap();
    let mut settings = Settings {
        geo_asset_dir: Some(dir.clone()),
        ..Settings::default()
    };
    for preset in xrz_model::RULE_PRESETS {
        if preset.id == "cn-direct" {
            settings.routing.add_preset(&xrz_model::routing::CN_DOMAINS);
        } else {
            settings.routing.add_preset(preset);
        }
    }
    let cfg = assemble(Some(&reality_link_node()), &settings).unwrap();
    let file = dir.join("config.json");
    std::fs::write(&file, cfg.json.to_string()).unwrap();
    let output = Command::new(&kernel)
        .arg("-c")
        .arg(&file)
        .args(["validate", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for (host, expected) in [
        ("api.github.com", Some("geosite:github")),
        ("www.midjourney.com", Some("geosite:midjourney")),
        ("example.cn", Some("geosite:cn")),
        ("github.com.example.test", None),
    ] {
        let output = Command::new(&kernel)
            .arg("-c")
            .arg(&file)
            .args(["explain", "--json", "--to", &format!("{host}:443")])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["premises"]["dns"]["mode"], "no-resolve");
        let matched = report["rules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|rule| rule["matched"] == true)
            .map(|rule| {
                settings.routing.rules[rule["index"].as_u64().unwrap() as usize]
                    .pattern
                    .as_str()
            });
        assert_eq!(matched, expected, "{host}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn domain_modes_and_combined_conditions_replay_offline() {
    use xrz_model::routing::DomainMatch;
    let Some(kernel) = kernel_bin() else {
        eprintln!("SKIP: 缺少内核");
        return;
    };
    let dir = temp_dir("routing-intent");
    let file = dir.join("config.json");
    let node = reality_link_node();
    let mut settings = Settings::default();
    settings.routing.default_outbound = DefaultOutbound::Direct;
    settings
        .dns
        .add_host("example.test", vec!["192.0.2.9".into()])
        .unwrap();
    let run = |settings: &Settings, host: &str, resolve: bool| {
        let cfg = assemble(Some(&node), settings).unwrap();
        std::fs::write(&file, cfg.json.to_string()).unwrap();
        let mut command = Command::new(&kernel);
        command
            .arg("-c")
            .arg(&file)
            .args(["explain", "--json", "--to", &format!("{host}:443")]);
        if resolve {
            command.arg("--resolve");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        report["decision"]["outbound"] == "block"
    };
    for (mode, expected) in [
        (DomainMatch::Suffix, [true, true, false, false]),
        (DomainMatch::Exact, [true, false, false, false]),
        (DomainMatch::Keyword, [true, true, true, true]),
        (DomainMatch::Raw, [true, true, true, true]),
    ] {
        settings.routing.rules.clear();
        settings
            .routing
            .add_rule_with_conditions(
                RuleConditions {
                    domains: vec![mode.expression("example.test")],
                    ..Default::default()
                },
                RuleAction::Block,
            )
            .unwrap();
        let actual = [
            "example.test",
            "api.example.test",
            "notexample.test",
            "example.test.invalid",
        ]
        .map(|h| run(&settings, h, false));
        assert_eq!(actual, expected, "{mode:?}");
    }
    settings.routing.rules[0].conditions.ips = vec!["192.0.2.9".into()];
    for (strategy, hit, warn) in [
        (DomainStrategy::AsIs, false, true),
        (DomainStrategy::IpIfNonMatch, true, true),
        (DomainStrategy::IpOnDemand, true, false),
    ] {
        settings.routing.domain_strategy = strategy;
        assert_eq!(run(&settings, "example.test", true), hit);
        assert_eq!(!settings.routing.quality_issues().is_empty(), warn);
        let mut with_catch = settings.clone();
        with_catch
            .routing
            .add_rule(xrz_model::RuleKind::Port, "443", RuleAction::Direct)
            .unwrap();
        assert_eq!(
            run(&with_catch, "example.test", true),
            strategy == DomainStrategy::IpOnDemand
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn launch_comparison_checks_content_even_with_same_rule_count_and_default() {
    let node = reality_link_node();
    let mut saved = Settings::default();
    let launch = assemble(Some(&node), &saved).unwrap();
    let matches = |settings: &Settings| {
        xrz_model::assemble::traffic_matches_launch(Some(&node), settings, &[], &launch.json)
            .unwrap()
    };
    assert!(matches(&saved));
    saved.routing.rules[0].pattern = "192.0.2.1".into();
    assert!(!matches(&saved));
    saved.routing = RoutingPrefs::default();
    saved
        .dns
        .add_host("example.test", vec!["192.0.2.9".into()])
        .unwrap();
    assert!(!matches(&saved));
}

#[test]
fn assembled_reality_config_passes_kernel_validate() {
    let Some(kernel) = kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };

    let settings = Settings {
        socks_port: 10888,
        api_port: 19528,
        ..Settings::default()
    };
    let cfg = assemble(Some(&reality_link_node()), &settings).expect("assemble");

    let dir = temp_dir("reality");
    let config_path = dir.join("config.json");
    std::fs::write(
        &config_path,
        serde_json::to_string_pretty(&cfg.json).expect("serialize"),
    )
    .expect("write config");

    let output = Command::new(&kernel)
        .arg("-c")
        .arg(&config_path)
        .arg("validate")
        .output()
        .expect("run kernel validate");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "内核 validate 应通过（退出码 {:?}）\nstdout: {stdout}\nstderr: {stderr}",
        output.status.code()
    );
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn assembled_tls_ws_config_passes_kernel_validate() {
    let Some(kernel) = kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };

    let node = Node::from(
        parse(
            "vless://u@cdn.example.com:443?type=ws&security=tls&sni=cdn.example.com\
         &alpn=h2,http/1.1&path=%2Fws&host=cdn.example.com",
        )
        .expect("parse"),
    );
    let settings = Settings {
        socks_port: 10889,
        api_port: 19529,
        geo_asset_dir: Some(std::path::PathBuf::from("/tmp/geo")),
        ..Settings::default()
    };
    let cfg = assemble(Some(&node), &settings).expect("assemble");

    let dir = temp_dir("tls-ws");
    let config_path = dir.join("config.json");
    std::fs::write(
        &config_path,
        serde_json::to_string_pretty(&cfg.json).expect("serialize"),
    )
    .expect("write config");

    let output = Command::new(&kernel)
        .arg("-c")
        .arg(&config_path)
        .arg("validate")
        .output()
        .expect("run kernel validate");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "内核 validate 应通过（退出码 {:?}）\nstdout: {stdout}\nstderr: {stderr}",
        output.status.code()
    );
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn assembled_routing_and_dns_pass_kernel_validate() {
    let Some(kernel) = kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };

    let mut settings = Settings {
        socks_port: 10890,
        api_port: 19530,
        ..Settings::default()
    };
    settings
        .routing
        .add_rule(
            xrz_model::RuleKind::Domain,
            "full:example.com",
            xrz_model::RuleAction::Direct,
        )
        .expect("domain rule");
    settings
        .routing
        .add_rule(
            xrz_model::RuleKind::Port,
            "443,8000-8080",
            xrz_model::RuleAction::Block,
        )
        .expect("port rule");
    settings
        .dns
        .add_server("UDP://1.1.1.1:53", Vec::new(), false)
        .expect("dns server");
    settings
        .dns
        .add_server(
            "HTTPS://dns.example/dns-Query",
            vec!["example.com".into()],
            true,
        )
        .expect("doh server");
    let cfg = assemble(Some(&reality_link_node()), &settings).expect("assemble");

    assert_eq!(cfg.json["dns"]["servers"][0]["address"], "udp://1.1.1.1:53");
    assert_eq!(
        cfg.json["dns"]["servers"][1]["address"],
        "https://dns.example/dns-Query"
    );
    let dir = temp_dir("routing-dns");
    let config_path = dir.join("config.json");
    std::fs::write(
        &config_path,
        serde_json::to_string_pretty(&cfg.json).expect("serialize"),
    )
    .expect("write config");

    let output = Command::new(&kernel)
        .arg("-c")
        .arg(&config_path)
        .arg("validate")
        .output()
        .expect("run kernel validate");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "含 routing/dns 的装配产物应通过内核 validate（退出码 {:?}）\nstdout: {stdout}\nstderr: {stderr}",
        output.status.code()
    );
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn hosts_only_dual_stack_ip_on_demand_and_composite_rules_validate_and_explain_offline() {
    let Some(kernel) = kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };

    let mut settings = Settings {
        socks_port: 10891,
        http_port: 10892,
        api_port: 19531,
        ..Settings::default()
    };
    settings.routing = RoutingPrefs {
        mode: RoutingMode::Rules,
        rules: Vec::new(),
        domain_strategy: DomainStrategy::IpOnDemand,
        default_outbound: DefaultOutbound::Direct,
        ..RoutingPrefs::default()
    };
    settings
        .routing
        .add_rule_with_conditions(
            RuleConditions {
                domains: vec!["full:example.test".into()],
                ips: vec!["192.0.2.9/32".into()],
                ports: vec!["53".into()],
                source_ports: vec!["1000".into()],
                network: RuleNetwork::Udp,
                inbound_tags: vec![xrz_model::SOCKS_INBOUND_TAG.into()],
                protocol: None,
            },
            RuleAction::Block,
        )
        .expect("composite rule");
    settings
        .dns
        .add_host(
            "example.test",
            vec!["192.0.2.9".into(), "2001:db8::9".into()],
        )
        .expect("hosts");

    let cfg = assemble(Some(&reality_link_node()), &settings).expect("assemble");
    assert_eq!(cfg.json["dns"]["servers"].as_array().map(Vec::len), Some(0));
    assert_eq!(
        cfg.json["dns"]["hosts"]["example.test"],
        json!(["192.0.2.9", "2001:db8::9"])
    );
    assert_eq!(cfg.json["routing"]["domainStrategy"], "IPOnDemand");
    assert_eq!(cfg.json["outbounds"][0]["tag"], "direct");
    let rule = &cfg.json["routing"]["rules"][0];
    assert_eq!(rule["domain"], json!(["full:example.test"]));
    assert_eq!(rule["ip"], json!(["192.0.2.9/32"]));
    assert_eq!(rule["port"], "53");
    assert_eq!(rule["sourcePort"], "1000");
    assert_eq!(rule["network"], "udp");
    assert_eq!(rule["inboundTag"], json!(["socks-in"]));

    let dir = temp_dir("hosts-composite");
    let config_path = dir.join("config.json");
    std::fs::write(
        &config_path,
        serde_json::to_string_pretty(&cfg.json).expect("serialize"),
    )
    .expect("write config");

    let validate = Command::new(&kernel)
        .arg("-c")
        .arg(&config_path)
        .arg("validate")
        .output()
        .expect("run kernel validate");
    let stdout = String::from_utf8_lossy(&validate.stdout);
    let stderr = String::from_utf8_lossy(&validate.stderr);
    assert!(
        validate.status.success(),
        "Hosts-only 双栈与组合规则应通过内核 validate（退出码 {:?}）\nstdout: {stdout}\nstderr: {stderr}",
        validate.status.code()
    );

    let hit = Command::new(&kernel)
        .arg("-c")
        .arg(&config_path)
        .args([
            "explain",
            "--to",
            "example.test:53",
            "--network",
            "udp",
            "--source",
            "127.0.0.1:1000",
            "--resolve",
            "--json",
        ])
        .output()
        .expect("run kernel explain hit");
    let hit_stdout = String::from_utf8_lossy(&hit.stdout);
    let hit_stderr = String::from_utf8_lossy(&hit.stderr);
    assert!(
        hit.status.success(),
        "离线 explain 命中应成功（退出码 {:?}）\nstdout: {hit_stdout}\nstderr: {hit_stderr}",
        hit.status.code()
    );
    let hit_report: serde_json::Value =
        serde_json::from_str(&hit_stdout).expect("hit explain json");
    assert_eq!(hit_report["premises"]["domain_strategy"], "IPOnDemand");
    assert_eq!(hit_report["premises"]["dns"]["mode"], "resolve");
    assert_eq!(
        hit_report["premises"]["dns"]["resolved"],
        json!(["192.0.2.9", "2001:db8::9"])
    );
    assert!(hit_report["premises"]["dns"]["error"].is_null());
    assert_eq!(hit_report["rules"][0]["matched"], true);
    assert_eq!(hit_report["decision"]["outbound"], "block");

    let miss = Command::new(&kernel)
        .arg("-c")
        .arg(&config_path)
        .args([
            "explain",
            "--to",
            "example.test:53",
            "--network",
            "tcp",
            "--source",
            "127.0.0.1:1000",
            "--resolve",
            "--json",
        ])
        .output()
        .expect("run kernel explain miss");
    let miss_stdout = String::from_utf8_lossy(&miss.stdout);
    let miss_stderr = String::from_utf8_lossy(&miss.stderr);
    assert!(
        miss.status.success(),
        "离线 explain 未命中应成功（退出码 {:?}）\nstdout: {miss_stdout}\nstderr: {miss_stderr}",
        miss.status.code()
    );
    let miss_report: serde_json::Value =
        serde_json::from_str(&miss_stdout).expect("miss explain json");
    assert_eq!(miss_report["rules"][0]["matched"], false);
    assert_eq!(miss_report["decision"]["outbound"], "direct");
    assert_eq!(miss_report["decision"]["outbound_type"], "freedom");
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn missing_public_key_is_blocked_by_assembler() {
    let mut node = reality_link_node();
    node.reality.as_mut().expect("reality").public_key = None;
    let err = assemble(Some(&node), &Settings::default()).expect_err("装配器应拦截");
    assert!(matches!(err, xrz_model::AssembleError::MissingPublicKey));
}

#[test]
fn fixed_outbound_and_protocol_rules_validate_and_explain_offline() {
    let Some(kernel) = kernel_bin() else {
        eprintln!("SKIP: 未找到内核二进制（bin/xun 或 XC_KERNEL_BIN）");
        return;
    };

    let current = reality_link_node();
    let mut node_a = Node::from(
        parse("vless://33333333-3333-4333-8333-333333333333@198.51.100.10:8443")
            .expect("parse node a"),
    );
    node_a.id = "node-fixed-a".to_owned();
    let mut node_b = Node::from(
        parse("vless://44444444-4444-4444-8444-444444444444@198.51.100.11:8443")
            .expect("parse node b"),
    );
    node_b.id = "node-fixed-b".to_owned();
    let nodes = vec![current.clone(), node_a.clone(), node_b.clone()];

    let mut settings = Settings {
        socks_port: 10893,
        http_port: 10894,
        api_port: 19532,
        ..Settings::default()
    };
    settings.routing = RoutingPrefs {
        mode: RoutingMode::Rules,
        rules: Vec::new(),
        sniffing: true,
        ..RoutingPrefs::default()
    };
    let http_rule = settings
        .routing
        .add_rule_with_conditions(
            RuleConditions {
                protocol: Some(RuleProtocol::Http),
                ..RuleConditions::default()
            },
            RuleAction::Proxy,
        )
        .expect("http protocol rule");
    let _tls_block = settings
        .routing
        .add_rule_with_conditions(
            RuleConditions {
                domains: vec!["full:tls.example.test".into()],
                protocol: Some(RuleProtocol::Tls),
                ..RuleConditions::default()
            },
            RuleAction::Block,
        )
        .expect("tls block rule");
    let b_rule = settings
        .routing
        .add_rule_with_conditions(
            RuleConditions {
                domains: vec!["full:b.example.test".into()],
                ..RuleConditions::default()
            },
            RuleAction::Proxy,
        )
        .expect("b rule");
    let a_reuse = settings
        .routing
        .add_rule_with_conditions(
            RuleConditions {
                domains: vec!["full:a2.example.test".into()],
                protocol: Some(RuleProtocol::Tls),
                ..RuleConditions::default()
            },
            RuleAction::Proxy,
        )
        .expect("a reuse rule");
    for (id, fixed) in [
        (&http_rule, "node-fixed-a"),
        (&b_rule, "node-fixed-b"),
        (&a_reuse, "node-fixed-a"),
    ] {
        settings
            .routing
            .rules
            .iter_mut()
            .find(|rule| &rule.id == id)
            .expect("rule")
            .fixed_node_id = Some(fixed.to_owned());
    }

    let cfg = assemble_with_nodes(Some(&current), &settings, &nodes).expect("assemble fixed");
    assert_eq!(
        cfg.json["inbounds"][0]["sniffing"]["destOverride"],
        json!(["http", "tls"])
    );
    assert_eq!(cfg.json["inbounds"][1]["sniffing"]["routeOnly"], true);
    let outbounds = cfg.json["outbounds"].as_array().expect("outbounds");
    assert_eq!(outbounds.len(), 5);
    assert_eq!(outbounds[0]["tag"], "proxy");
    assert_eq!(outbounds[3]["tag"], "fixed-1");
    assert_eq!(
        outbounds[3]["settings"]["vnext"][0]["address"],
        "198.51.100.10"
    );
    assert_eq!(outbounds[4]["tag"], "fixed-2");
    assert_eq!(
        outbounds[4]["settings"]["vnext"][0]["address"],
        "198.51.100.11"
    );
    let rules = cfg.json["routing"]["rules"].as_array().expect("rules");
    assert_eq!(rules.len(), 4);
    assert_eq!(rules[0]["protocol"], json!(["http"]));
    assert_eq!(rules[0]["outboundTag"], "fixed-1");
    assert_eq!(rules[1]["protocol"], json!(["tls"]));
    assert_eq!(rules[2]["outboundTag"], "fixed-2");
    assert_eq!(rules[3]["outboundTag"], "fixed-1");

    let dir = temp_dir("fixed-protocol");
    let config_path = dir.join("config.json");
    std::fs::write(
        &config_path,
        serde_json::to_string_pretty(&cfg.json).expect("serialize"),
    )
    .expect("write config");

    let validate = Command::new(&kernel)
        .arg("-c")
        .arg(&config_path)
        .arg("validate")
        .output()
        .expect("run kernel validate");
    let stdout = String::from_utf8_lossy(&validate.stdout);
    let stderr = String::from_utf8_lossy(&validate.stderr);
    assert!(
        validate.status.success(),
        "嗅探、协议与固定出口配置应通过 validate（退出码 {:?}）\nstdout: {stdout}\nstderr: {stderr}",
        validate.status.code()
    );

    let http = Command::new(&kernel)
        .arg("-c")
        .arg(&config_path)
        .args([
            "explain",
            "--to",
            "example.test:80",
            "--protocol",
            "http",
            "--json",
        ])
        .output()
        .expect("run explain http");
    let stdout = String::from_utf8_lossy(&http.stdout);
    let stderr = String::from_utf8_lossy(&http.stderr);
    assert!(
        http.status.success(),
        "离线 explain --protocol http 应成功\nstdout: {stdout}\nstderr: {stderr}"
    );
    let report: serde_json::Value = serde_json::from_str(&stdout).expect("http report");
    assert_eq!(report["premises"]["sniffing"]["enabled"], true);
    assert_eq!(report["premises"]["sniffing"]["route_only"], true);
    assert_eq!(report["premises"]["sniffing"]["assumed_protocol"], "http");
    assert_eq!(report["rules"][0]["matched"], true);
    assert_eq!(report["decision"]["outbound"], "fixed-1");
    assert_eq!(report["decision"]["outbound_type"], "vless");
    assert_eq!(report["certainty"], "assumption");

    let tls = Command::new(&kernel)
        .arg("-c")
        .arg(&config_path)
        .args([
            "explain",
            "--to",
            "tls.example.test:443",
            "--protocol",
            "tls",
            "--json",
        ])
        .output()
        .expect("run explain tls");
    let stdout = String::from_utf8_lossy(&tls.stdout);
    let stderr = String::from_utf8_lossy(&tls.stderr);
    assert!(
        tls.status.success(),
        "离线 explain --protocol tls 应成功\nstdout: {stdout}\nstderr: {stderr}"
    );
    let report: serde_json::Value = serde_json::from_str(&stdout).expect("tls report");
    assert_eq!(report["rules"][0]["matched"], false);
    assert_eq!(report["rules"][0]["first_miss_dimension"], "protocol");
    assert_eq!(report["rules"][1]["matched"], true);
    assert_eq!(report["decision"]["outbound"], "block");

    let reuse = Command::new(&kernel)
        .arg("-c")
        .arg(&config_path)
        .args([
            "explain",
            "--to",
            "a2.example.test:443",
            "--protocol",
            "tls",
            "--json",
        ])
        .output()
        .expect("run explain fixed reuse");
    let stdout = String::from_utf8_lossy(&reuse.stdout);
    let stderr = String::from_utf8_lossy(&reuse.stderr);
    assert!(
        reuse.status.success(),
        "离线 explain 固定出口复用应成功\nstdout: {stdout}\nstderr: {stderr}"
    );
    let report: serde_json::Value = serde_json::from_str(&stdout).expect("reuse report");
    assert_eq!(report["rules"][1]["matched"], false);
    assert_eq!(report["rules"][2]["matched"], false);
    assert_eq!(report["rules"][3]["matched"], true);
    assert_eq!(report["decision"]["outbound"], "fixed-1");

    let second = Command::new(&kernel)
        .arg("-c")
        .arg(&config_path)
        .args(["explain", "--to", "b.example.test:443", "--json"])
        .output()
        .expect("run explain fixed second");
    let stdout = String::from_utf8_lossy(&second.stdout);
    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(
        second.status.success(),
        "离线 explain 第二个固定出口应成功\nstdout: {stdout}\nstderr: {stderr}"
    );
    let report: serde_json::Value = serde_json::from_str(&stdout).expect("second report");
    assert_eq!(report["decision"]["outbound"], "fixed-2");
    assert_eq!(report["decision"]["outbound_type"], "vless");
    std::fs::remove_dir_all(&dir).expect("cleanup");
}
