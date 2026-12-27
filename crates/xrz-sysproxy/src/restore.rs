use super::{
    ProxySnapshot,
    macos_logic::{StateRow, deserialize_state, rows_conflicts, serialize_state},
};

#[derive(Debug, PartialEq, Eq)]
pub enum RestorePlan {
    Unchanged,
    Superseded,
    Unverified,
    Write(ProxySnapshot),
}

impl ProxySnapshot {
    pub fn matches_restore_target(&self, before: &Self, target: &Self) -> bool {
        let (
            Self::MacOs {
                state_raw: actual, ..
            },
            Self::MacOs {
                state_raw: prior, ..
            },
            Self::MacOs {
                state_raw: patch, ..
            },
        ) = (self, before, target)
        else {
            return self == target;
        };
        let Some(rows) = mac_rows(actual) else {
            return false;
        };
        let Some(previous) = mac_rows(prior) else {
            return false;
        };
        let Some(changes) = mac_rows(patch) else {
            return false;
        };
        rows.len() == previous.len()
            && previous.iter().all(|old| {
                let expected = changes
                    .iter()
                    .find(|row| row.key() == old.key())
                    .unwrap_or(old);
                let Some(found) = rows.iter().find(|row| row.key() == old.key()) else {
                    return false;
                };
                match (expected, found) {
                    (
                        StateRow::Proxy {
                            enabled: false,
                            server,
                            ..
                        },
                        StateRow::Proxy { enabled: false, .. },
                    ) if server.is_empty() => true,
                    _ => found.same_value(expected),
                }
            })
    }
}

pub fn restore_plan(
    current: &ProxySnapshot,
    original: &ProxySnapshot,
    applied: Option<&ProxySnapshot>,
) -> RestorePlan {
    use RestorePlan::*;
    if current == original {
        return Unchanged;
    }
    #[cfg(target_os = "linux")]
    if let ProxySnapshot::Gnome(now) = current {
        return super::gnome::plan(now, original, applied);
    }
    let Some(applied) = applied else {
        return Unverified;
    };

    match (current, original, applied) {
        (
            ProxySnapshot::MacOs { state_raw: now, .. },
            ProxySnapshot::MacOs {
                state_raw: before, ..
            },
            ProxySnapshot::MacOs {
                state_raw: ours, ..
            },
        ) => mac_plan(now, before, ours),
        (
            ProxySnapshot::Windows {
                server_raw: now,
                bypass_raw: exceptions,
                enabled,
            },
            ProxySnapshot::Windows {
                server_raw: before,
                bypass_raw: old,
                enabled: was_on,
            },
            ProxySnapshot::Windows {
                server_raw: ours,
                bypass_raw: set,
                ..
            },
        ) => {
            if current == applied {
                return Write(original.clone());
            }
            if now == ours || same_windows_mapping(now.as_deref(), ours.as_deref()) {
                return Write(ProxySnapshot::Windows {
                    enabled: *enabled && *was_on,
                    server_raw: before.clone(),
                    bypass_raw: if exceptions == set {
                        old.clone()
                    } else {
                        exceptions.clone()
                    },
                });
            }
            if now == before || same_windows_mapping(now.as_deref(), before.as_deref()) {
                if enabled == was_on && exceptions == old {
                    return Unchanged;
                }
                if (*enabled && !was_on) || (exceptions == set && set != old) {
                    return Unverified;
                }
            }
            if !enabled {
                return Superseded;
            }
            windows_partial(
                now.as_deref(),
                ours.as_deref(),
                before.as_deref().filter(|_| *was_on),
                exceptions,
            )
        }
        _ => Unverified,
    }
}

fn windows_entries(raw: &str) -> Option<Vec<(&str, &str)>> {
    let mut entries = Vec::new();
    let raw = raw.trim_end();
    for part in raw.strip_suffix(';').unwrap_or(raw).split(';') {
        let (protocol, addr) = part.trim().split_once('=')?;
        if !matches!(protocol, "http" | "https" | "socks" | "ftp")
            || addr.trim().is_empty()
            || entries.iter().any(|(key, _)| *key == protocol)
        {
            return None;
        }
        entries.push((protocol, addr.trim()));
    }
    Some(entries)
}

fn same_windows_mapping(now: Option<&str>, ours: Option<&str>) -> bool {
    let (Some(current), Some(set)) = (
        now.and_then(windows_entries),
        ours.and_then(windows_entries),
    ) else {
        return false;
    };
    current.len() == set.len() && current.iter().all(|entry| set.contains(entry))
}

fn windows_partial(
    now: Option<&str>,
    ours: Option<&str>,
    before: Option<&str>,
    exceptions: &Option<String>,
) -> RestorePlan {
    use RestorePlan::*;
    let (Some(now), Some(ours)) = (now, ours) else {
        return Unverified;
    };
    let Some(set) = windows_entries(ours) else {
        return Unverified;
    };
    if !now.contains('=') && !now.contains(';') && !now.trim().is_empty() {
        return if set.iter().any(|(_, addr)| *addr == now.trim()) {
            Unverified
        } else {
            Superseded
        };
    }
    let Some(current) = windows_entries(now) else {
        return Unverified;
    };
    if !current
        .iter()
        .any(|(_, addr)| set.iter().any(|(_, s)| s == addr))
    {
        return Superseded;
    }
    let old = match before {
        Some(raw) => match windows_entries(raw) {
            Some(entries) => entries,
            None => return Unverified,
        },
        None => vec![],
    };
    let mut merged = Vec::new();
    for (key, addr) in current {
        if set.contains(&(key, addr)) {
            if let Some((_, value)) = old.iter().find(|(proto, _)| *proto == key) {
                merged.push(format!("{key}={value}"));
            }
        } else if set.iter().any(|(_, s)| *s == addr) {
            return Unverified;
        } else {
            merged.push(format!("{key}={addr}"));
        }
    }
    Write(ProxySnapshot::Windows {
        enabled: !merged.is_empty(),
        server_raw: (!merged.is_empty()).then(|| merged.join(";")),
        bypass_raw: exceptions.clone(),
    })
}
impl StateRow {
    fn same_value(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Bypass { domains: a, .. }, Self::Bypass { domains: b, .. }) => {
                self.key() == other.key()
                    && super::macos_logic::sorted_domains(a)
                        == super::macos_logic::sorted_domains(b)
            }
            _ => self == other,
        }
    }

    fn endpoint(&self) -> Option<(&str, u16)> {
        match self {
            Self::Proxy {
                enabled: true,
                server,
                port,
                ..
            } => Some((server, *port)),
            _ => None,
        }
    }

    fn key(&self) -> (&str, &str) {
        match self {
            Self::Proxy { service, proto, .. } => (service, proto.name()),
            Self::Bypass { service, .. } => (service, "BYPASS"),
            Self::AutoProxy { service, .. } => (service, "AUTOPROXY"),
            Self::AutoDiscovery { service, .. } => (service, "AUTODISCOVERY"),
        }
    }
}

fn mac_rows(raw: &str) -> Option<Vec<StateRow>> {
    let rows = deserialize_state(raw);
    {
        let mut keys = std::collections::HashSet::new();
        if serialize_state(&rows) != raw || rows.iter().any(|r| !keys.insert(r.key())) {
            return None;
        }
    }
    Some(rows)
}

fn mac_plan(now: &str, before: &str, ours: &str) -> RestorePlan {
    use RestorePlan::*;
    let (Some(current), Some(original), Some(applied)) =
        (mac_rows(now), mac_rows(before), mac_rows(ours))
    else {
        return Unverified;
    };
    let current_conflicts = rows_conflicts(&current);
    if !current_conflicts.is_empty() {
        let still_owned = applied.iter().any(|set| {
            original.iter().find(|old| old.key() == set.key()) != Some(set)
                && current.iter().any(|actual| actual == set)
        });
        return if still_owned { Unverified } else { Superseded };
    }
    if !rows_conflicts(&applied).is_empty() {
        return Unverified;
    }
    let mut restore = Vec::new();
    let mut superseded = false;
    for old in &original {
        let Some(set) = applied.iter().find(|r| r.key() == old.key()) else {
            return Unverified;
        };
        let Some(actual) = current.iter().find(|r| r.key() == old.key()) else {
            return Unverified;
        };
        if actual.same_value(old) {
            continue;
        }
        if !actual.same_value(set) {
            superseded = true;
            continue;
        }
        if matches!(
            old,
            StateRow::AutoProxy { .. } | StateRow::AutoDiscovery { .. }
        ) {
            return Unverified;
        }
        if let StateRow::Bypass { service, .. } = old
            && current.iter().any(|r| {
                matches!(r, StateRow::Proxy { service: name, enabled: true, .. } if name == service)
                    && !applied.contains(r)
                    && !original.contains(r)
            })
        {
            superseded = true;
            continue;
        }
        restore.push(old.clone());
    }
    let owned_endpoints: std::collections::HashSet<_> =
        applied.iter().filter_map(StateRow::endpoint).collect();
    if current.iter().any(|row| {
        row.endpoint()
            .is_some_and(|addr| owned_endpoints.contains(&addr))
            && !original.contains(row)
            && !restore.iter().any(|old| old.key() == row.key())
    }) {
        return Unverified;
    }
    if restore.is_empty() {
        return if superseded { Superseded } else { Unchanged };
    }
    Write(ProxySnapshot::MacOs {
        enabled: restore
            .iter()
            .any(|r| matches!(r, StateRow::Proxy { enabled: true, .. })),
        state_raw: serialize_state(&restore),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mac(rows: &str) -> ProxySnapshot {
        ProxySnapshot::MacOs {
            enabled: rows.contains("\t1\t"),
            state_raw: rows.to_string(),
        }
    }
    #[test]
    fn restore_readback_checks_changed_rows_and_preserves_unrelated_services() {
        let before = mac("Wi-Fi\thttp\t1\t127.0.0.1\t8080\nLAN\thttp\t1\tcorp\t8081\n");
        let patch = mac("Wi-Fi\thttp\t0\t\t0\n");
        let restored = mac("LAN\thttp\t1\tcorp\t8081\nWi-Fi\thttp\t0\t127.0.0.1\t8080\n");
        assert!(restored.matches_restore_target(&before, &patch));
        assert!(!before.matches_restore_target(&before, &patch));
        assert!(!patch.matches_restore_target(&before, &patch));
    }
    #[test]
    fn missing_fingerprint_never_rewrites_disabled_or_changed_current_state() {
        let original = mac("Wi-Fi\thttp\t1\t10.0.0.1\t8080\n");
        let disabled = mac("Wi-Fi\thttp\t0\t\t0\n");
        assert_eq!(
            restore_plan(&disabled, &original, None),
            RestorePlan::Unverified,
            "第三方刚关闭代理时不得重新开启原代理"
        );
        let current_off = ProxySnapshot::Windows {
            enabled: false,
            server_raw: Some("http=new:8080".to_string()),
            bypass_raw: Some("other".to_string()),
        };
        let original_on = ProxySnapshot::Windows {
            enabled: true,
            server_raw: Some("http=old:8080".to_string()),
            bypass_raw: Some("old".to_string()),
        };
        assert_eq!(
            restore_plan(&current_off, &original_on, None),
            RestorePlan::Unverified
        );
        assert_eq!(
            restore_plan(&original, &original, None),
            RestorePlan::Unchanged
        );
    }

    #[test]
    fn extra_service_and_changed_https_do_not_hide_our_http() {
        let old = mac("Wi-Fi\thttp\t0\t\t0\nWi-Fi\thttps\t0\t\t0\n");
        let set = mac("Wi-Fi\thttp\t1\t127.0.0.1\t10809\nWi-Fi\thttps\t1\t127.0.0.1\t10809\n");
        let now = mac(
            "USB\thttp\t0\t\t0\nWi-Fi\thttps\t1\tproxy.office\t443\nWi-Fi\thttp\t1\t127.0.0.1\t10809\n",
        );
        assert_eq!(
            restore_plan(&now, &old, Some(&set)),
            RestorePlan::Write(mac("Wi-Fi\thttp\t0\t\t0\n"))
        );
        assert_eq!(
            restore_plan(&mac("USB\thttp\t0\t\t0\n"), &old, Some(&set)),
            RestorePlan::Unverified
        );
    }

    #[test]
    fn mac_auto_proxy_conflict_keeps_pending_restore_while_any_service_is_ours() {
        let original = mac("Wi-Fi\thttp\t0\t\t0\nWi-Fi\tAUTOPROXY\t0\nEthernet\thttp\t0\t\t0\n");
        let applied = mac(
            "Wi-Fi\thttp\t1\t127.0.0.1\t10809\nWi-Fi\tAUTOPROXY\t0\nEthernet\thttp\t1\t127.0.0.1\t10809\n",
        );
        let now =
            mac("Wi-Fi\thttp\t0\t\t0\nWi-Fi\tAUTOPROXY\t1\nEthernet\thttp\t1\t127.0.0.1\t10809\n");
        let with_ours = mac(
            "Wi-Fi\thttp\t1\t127.0.0.1\t10809\nWi-Fi\tAUTOPROXY\t1\nEthernet\thttp\t1\t127.0.0.1\t10809\n",
        );
        assert_eq!(
            restore_plan(&now, &original, Some(&applied)),
            RestorePlan::Unverified
        );
        assert_eq!(
            restore_plan(&with_ours, &original, Some(&applied)),
            RestorePlan::Unverified
        );
        let external = mac(
            "Wi-Fi\thttp\t1\t10.0.0.9\t8080\nWi-Fi\tAUTOPROXY\t1\nEthernet\thttp\t1\t10.0.0.9\t8080\n",
        );
        assert_eq!(
            restore_plan(&external, &original, Some(&applied)),
            RestorePlan::Superseded
        );
    }

    fn win(enabled: bool, server: &str, bypass: &str) -> ProxySnapshot {
        ProxySnapshot::Windows {
            enabled,
            server_raw: Some(server.into()),
            bypass_raw: Some(bypass.into()),
        }
    }

    #[test]
    fn a_partial_restore_is_not_an_external_takeover() {
        let old = win(false, "http=corp:8080;https=corp:443;", "old");
        let applied = win(true, "http=local:8081", "ours");
        for server in [
            "http=corp:8080;https=corp:443;",
            "http=corp:8080;https=corp:443",
            "https=corp:443;http=corp:8080",
        ] {
            for bypass in ["ours", "old", "external"] {
                let partial = win(true, server, bypass);
                assert_eq!(
                    restore_plan(&partial, &old, Some(&applied)),
                    RestorePlan::Unverified
                );
            }
            assert_eq!(
                restore_plan(&win(false, server, "ours"), &old, Some(&applied)),
                RestorePlan::Unverified
            );
            assert_eq!(
                restore_plan(&win(false, server, "old"), &old, Some(&applied)),
                RestorePlan::Unchanged
            );
        }
        let old = mac("Wi-Fi\thttp\t1\tcorp\t8080\nWi-Fi\tBYPASS\told\n");
        let applied = mac("Wi-Fi\thttp\t1\tlocal\t8081\nWi-Fi\tBYPASS\ta,b\n");
        let partial = mac("Wi-Fi\thttp\t1\tcorp\t8080\nWi-Fi\tBYPASS\tb,a\n");
        let external = mac("Wi-Fi\thttp\t1\tother\t8082\nWi-Fi\tBYPASS\ta,b\n");
        assert_eq!(
            restore_plan(&partial, &old, Some(&applied)),
            RestorePlan::Write(mac("Wi-Fi\tBYPASS\told\n"))
        );
        assert_eq!(
            restore_plan(&external, &old, Some(&applied)),
            RestorePlan::Superseded
        );
    }

    #[test]
    fn windows_protocol_order_does_not_change_bypass_ownership() {
        let original = "http=corp:8080;https=corp:8080";
        let applied = "http=127.0.0.1:10809;https=127.0.0.1:10809";
        let reversed = "https=127.0.0.1:10809;http=127.0.0.1:10809";
        let old = win(true, original, "*.corp");
        let set = win(true, applied, "localhost");
        for server in [applied, reversed] {
            for (current, expected) in [("localhost", "*.corp"), ("external", "external")] {
                assert_eq!(
                    restore_plan(&win(true, server, current), &old, Some(&set)),
                    RestorePlan::Write(win(true, original, expected)),
                    "{server} / {current}"
                );
            }
        }
        assert_eq!(
            restore_plan(&win(false, reversed, "localhost"), &old, Some(&set)),
            RestorePlan::Write(win(false, original, "*.corp"))
        );
    }

    #[test]
    fn windows_partial_or_ambiguous_maps_do_not_claim_bypass() {
        let old = win(true, "http=corp:80;https=corp:443", "*.corp");
        let set = win(true, "http=local:81;https=local:82", "localhost");
        for (now, expected) in [
            ("http=local:81", "http=corp:80"),
            (
                "https=other:83;http=local:81",
                "https=other:83;http=corp:80",
            ),
        ] {
            assert_eq!(
                restore_plan(&win(true, now, "localhost"), &old, Some(&set)),
                RestorePlan::Write(win(true, expected, "localhost"))
            );
        }
        for now in [
            "http=local:81;;https=local:82",
            "http=local:81;https=local:82;;",
            "https=local:81;http=local:82",
            "http=local:81;http=local:81",
            "unknown=local:82;http=local:81",
        ] {
            assert_eq!(
                restore_plan(&win(true, now, "localhost"), &old, Some(&set)),
                RestorePlan::Unverified,
                "{now}"
            );
        }
    }

    #[test]
    fn windows_keeps_external_bypass_edit_and_does_not_drop_mixed_ownership() {
        let old = win(false, "old", "old");
        let set = win(true, "http=127.0.0.1:81", "ours");
        assert_eq!(
            restore_plan(
                &win(true, "http=127.0.0.1:81", "external"),
                &old,
                Some(&set)
            ),
            RestorePlan::Write(win(false, "old", "external"))
        );
        assert_eq!(
            restore_plan(
                &win(true, "http=127.0.0.1:81;https=other:82", "external"),
                &old,
                Some(&set)
            ),
            RestorePlan::Write(win(true, "https=other:82", "external"))
        );
        assert_eq!(
            restore_plan(
                &win(true, "https=127.0.0.1:81", "changed"),
                &old,
                Some(&set)
            ),
            RestorePlan::Unverified
        );
    }
}
