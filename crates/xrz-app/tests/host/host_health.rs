use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use crate::common::fake_kernel::{Host, spec, wait_stop_result};
use xrz_app::session::{FailureOrigin, HostPolicy, KernelCommand, KernelEvent, Phase, StopOutcome};

fn fast_policy() -> HostPolicy {
    HostPolicy {
        health_check_ticks: Some(1),
        health_max_misses: 2,
    }
}

fn readyz_ok_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind readyz");
    let addr = listener.local_addr().expect("local_addr").to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = match stream {
                Ok(stream) => stream,
                Err(_) => break,
            };
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let body = "ok";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    addr
}

fn stalled_health_check() -> (Host, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = Host::start_with_policy(HostPolicy {
        health_max_misses: 1,
        ..fast_policy()
    });
    let mut config = spec();
    config.api_addr = listener.local_addr().unwrap().to_string();
    host.send(KernelCommand::Start(config));
    host.wait_running();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(listener.accept().unwrap().0).ok());
    let stream = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut request = [0; 12];
    (&stream).read_exact(&mut request).unwrap();
    assert_eq!(&request, b"GET /readyz ");
    (host, stream)
}

#[test]
fn tracked_stop_does_not_wait_for_a_stalled_control_request() {
    let (host, _pending) = stalled_health_check();
    let start = Instant::now();
    host.send(KernelCommand::StopTracked(37));
    assert_eq!(wait_stop_result(&host, 37), Some(StopOutcome::Confirmed));
    assert!(start.elapsed() < Duration::from_secs(1));
    assert_eq!(host.stop_calls(), 1);
    assert!(!host.alive());
}

#[test]
fn stop_and_restart_keep_the_last_counter_while_uptime_is_pending() {
    for restart in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut config = spec();
        config.api_addr = listener.local_addr().unwrap().to_string();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut count = 0;
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut lines = BufReader::new(&stream).lines();
                let request = lines.next().unwrap().unwrap();
                for line in lines {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                if request.starts_with("GET /sysstats ") {
                    tx.send((stream, count)).ok();
                    return;
                }
                assert!(request.starts_with("GET /stats/query?"));
                count += 1;
                let tag = xrz_model::SOCKS_INBOUND_TAG;
                let body = format!(
                    r#"{{"stats":[{{"name":"inbound>>>{tag}>>>traffic>>>uplink","value":{count}}}]}}"#
                );
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let host = Host::start_with_policy(HostPolicy {
            health_check_ticks: None,
            ..HostPolicy::production()
        });
        host.send(KernelCommand::Start(config));
        host.wait_running();
        let (_pending, count) = rx.recv_timeout(Duration::from_secs(8)).unwrap();
        assert!(count > 1);
        let events = if restart {
            host.send(KernelCommand::Restart(spec()));
            host.wait_running()
        } else {
            host.send(KernelCommand::Stop);
            host.wait_stopped()
        };
        let counters: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                KernelEvent::Traffic(Some(totals), _) => Some(totals.up_bytes),
                _ => None,
            })
            .collect();
        assert_eq!(counters, (1..=count).collect::<Vec<_>>());
        if restart {
            host.send(KernelCommand::Stop);
            host.wait_stopped();
        }
    }
}

#[test]
fn restart_discards_the_previous_monitors_late_failure() {
    let (host, pending) = stalled_health_check();
    let mut next = spec();
    next.api_addr = readyz_ok_server();
    let start = Instant::now();
    host.send(KernelCommand::Restart(next));
    host.wait_running();
    assert!(start.elapsed() < Duration::from_secs(1));
    drop(pending);
    for _ in 0..3 {
        let events = host.wait_until("新内核采样", |event| {
            matches!(event, KernelEvent::Traffic(..))
        });
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, KernelEvent::StateChanged(_)))
        );
    }
    assert_eq!(host.spawns(), 2);
    assert_eq!(host.stop_calls(), 1);
    assert!(host.alive());
    host.send(KernelCommand::Stop);
    host.wait_stopped();
}

#[test]
fn unresponsive_kernel_is_stopped_and_marked_failed() {
    let host = Host::start_with_policy(fast_policy());
    host.send(KernelCommand::Start(spec()));
    host.wait_running();
    assert!(host.alive());

    let events = host.wait_until("失败态（内核无响应）", |event| {
        matches!(
            event,
            KernelEvent::StateChanged(Phase::Failed(FailureOrigin::Runtime, Some(_)))
        )
    });

    assert!(
        events
            .iter()
            .any(|event| matches!(event, KernelEvent::StateChanged(Phase::Stopping))),
        "处置前应先进入 Stopping：{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, KernelEvent::Exited(_))),
        "看门狗停止不得转发 Exited：{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, KernelEvent::StateChanged(Phase::Stopped))),
        "假死处置不是干净停止，不得报 Stopped：{events:?}"
    );
    assert!(!host.alive(), "宿主应已停止假死内核");
    assert_eq!(host.stop_calls(), 1, "应由看门狗恰好停止一次");
}

#[test]
fn healthy_kernel_is_never_reclaimed() {
    let host = Host::start_with_policy(fast_policy());
    let mut spec = spec();
    spec.api_addr = readyz_ok_server();
    host.send(KernelCommand::Start(spec));
    host.wait_running();

    std::thread::sleep(Duration::from_millis(600));
    let drain: Vec<KernelEvent> = host.events_drain();
    assert!(
        !drain
            .iter()
            .any(|event| matches!(event, KernelEvent::StateChanged(Phase::Failed(..)))),
        "健康内核不得被判死：{drain:?}"
    );
    assert_eq!(host.stop_calls(), 0, "健康内核不得被停止");
    assert!(host.alive());

    host.send(KernelCommand::Stop);
    host.wait_stopped();
}

#[test]
fn failed_reclaim_keeps_handle_and_retry_confirms() {
    let host = Host::start_with_policy(fast_policy());
    host.send(KernelCommand::Start(spec()));
    host.wait_running();

    host.fail_all_stops();
    let events = host.wait_stop_unconfirmed();
    let reason = events.iter().find_map(|event| match event {
        KernelEvent::StateChanged(Phase::StopUnconfirmed(reason)) => Some(reason.clone()),
        _ => None,
    });
    assert!(
        reason
            .as_deref()
            .is_some_and(|reason| reason.contains("注入的停止失败")
                && reason.contains("无响应")
                && !reason.contains("已停止")
                && !reason.contains("重试连接")),
        "应如实报告停止失败原因：{events:?}"
    );
    assert!(host.alive(), "停止失败后宿主必须继续持有句柄");

    host.fail_next_stops(0);
    host.send(KernelCommand::Stop);
    host.wait_stopped();
    assert!(!host.alive());
    assert_eq!(host.spawns(), 1, "全程不得拉起替代进程");
}
