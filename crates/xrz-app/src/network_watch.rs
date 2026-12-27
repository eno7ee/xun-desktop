use std::cell::Cell;
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use nsh_core::prelude::*;

use crate::{AppServices, events::EventKind, session::Phase};

type Addresses = BTreeSet<(String, IpAddr)>;

fn addresses() -> Option<Addresses> {
    Some(
        if_addrs::get_if_addrs()
            .ok()?
            .into_iter()
            .filter(|i| {
                i.is_oper_up() && !i.is_loopback() && !i.is_link_local() && !i.ip().is_unspecified()
            })
            .map(|i| (i.name.clone(), i.ip()))
            .collect(),
    )
}

fn change(previous: &mut Option<Addresses>, current: Option<Addresses>) -> Option<&'static str> {
    let current = current?;
    let old = previous.as_ref();
    if old == Some(&current) {
        return None;
    }
    let event = old.map(|old| {
        if current.is_empty() {
            "本机网络接口已断开"
        } else if old.is_empty() {
            "本机网络接口已恢复"
        } else {
            "本机网络接口已变化"
        }
    });
    *previous = Some(current);
    event
}

fn ports_ready(ports: [u16; 2]) -> bool {
    ports.into_iter().all(|port| {
        TcpStream::connect_timeout(
            &(Ipv4Addr::LOCALHOST, port).into(),
            Duration::from_millis(300),
        )
        .is_ok()
    })
}

pub(crate) fn observe(services: &AppServices) {
    let (requests, worker) = mpsc::channel::<(u64, [u16; 2])>();
    let (events, updates) = mpsc::channel();
    let started = std::thread::Builder::new()
        .name("xun-network".into())
        .spawn(move || {
            let mut previous = addresses();
            loop {
                match worker.recv_timeout(Duration::from_secs(5)) {
                    Ok((generation, ports)) => {
                        if events.send(Ok((generation, ports_ready(ports)))).is_err() {
                            break;
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {
                        if let Some(message) = change(&mut previous, addresses())
                            && events.send(Err(message)).is_err()
                        {
                            break;
                        }
                    }
                }
            }
        });
    if started.is_err() {
        services
            .events
            .record(EventKind::Info, "本机网络变化监测不可用");
        return;
    }
    let services = services.clone();
    let environment = Cell::new((network().kind, wake_count()));
    let epoch = Cell::new(None);
    let sequence = Cell::new(0_u64);
    set_interval(Duration::from_secs(1), move || {
        let current = (network().kind, wake_count());
        let mut changed =
            (current != environment.replace(current)).then_some("设备唤醒或网络路径变化");
        let session = &services.session;
        let mut result = None;
        for event in updates.try_iter() {
            match event {
                Err(message) => changed = Some(message),
                Ok((generation, ready))
                    if Some((generation, session.start_generation())) == epoch.get() =>
                {
                    result = Some(ready)
                }
                _ => {}
            }
        }
        if let Some(message) = changed {
            services.probe.network_changed();
            services.proxy.note_network_change();
            services.proxy.refresh_capability();
            if !session.is_exiting()
                && services.proxy.active()
                && services.proxy.can_readonly_check()
            {
                services.proxy.readonly_check(&services.toasts);
            }
            services.events.record(EventKind::Info, message);
            epoch.set(None);
            if session.phase() == Phase::Running
                && !session.is_exiting()
                && let (Some(socks), Some(http)) = (session.socks_port(), session.http_port())
            {
                let generation = sequence.get().wrapping_add(1);
                sequence.set(generation);
                if requests.send((generation, [socks, http])).is_ok() {
                    epoch.set(Some((generation, session.start_generation())));
                }
            }
        } else if let Some(ready) = result
            && session.phase() == Phase::Running
            && !session.is_exiting()
        {
            epoch.set(None);
            if ready {
                services
                    .events
                    .record(EventKind::Info, "网络变化后本地代理端口可连接，远端未验证");
            } else {
                services.events.record(
                    EventKind::Failure,
                    "网络变化后本地代理端口未响应，请核对内核状态",
                );
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_recheck_requires_both_loopback_listeners() {
        use std::net::TcpListener;
        let socks = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let http = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let ports = [
            socks.local_addr().unwrap().port(),
            http.local_addr().unwrap().port(),
        ];
        assert!(ports_ready(ports));
        drop(http);
        assert!(!ports_ready(ports));
    }

    #[test]
    fn interface_changes_ignore_missing_samples_and_reordering() {
        let a = ("wifi".into(), IpAddr::from([192, 0, 2, 1]));
        let b = ("lan".into(), IpAddr::from([192, 0, 2, 2]));
        let mut last = None;
        assert_eq!(change(&mut last, Some([a.clone(), b.clone()].into())), None);
        assert_eq!(change(&mut last, None), None);
        assert_eq!(change(&mut last, Some([b, a.clone()].into())), None);
        assert_eq!(
            change(&mut last, Some([a.clone()].into())),
            Some("本机网络接口已变化")
        );
        assert_eq!(
            change(&mut last, Some(Addresses::new())),
            Some("本机网络接口已断开")
        );
        assert_eq!(
            change(&mut last, Some([a].into())),
            Some("本机网络接口已恢复")
        );
    }
}
