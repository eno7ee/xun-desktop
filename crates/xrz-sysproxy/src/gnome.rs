mod store;

use crate::{
    ProxyConfig, ProxyConflict, ProxySnapshot, RestorePlan, SysProxy, SysProxyError,
    conflict_reason,
};
use std::net::SocketAddr;
use store::Store;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Endpoint {
    host: String,
    port: i32,
}

impl Endpoint {
    fn local(value: Option<&str>) -> Result<Self, SysProxyError> {
        let Some(value) = value else {
            return Ok(Self::default());
        };
        let addr = value
            .parse::<SocketAddr>()
            .ok()
            .filter(|addr| addr.ip().is_loopback() && addr.port() != 0)
            .ok_or_else(|| SysProxyError::Backend("系统代理需要有效的本机回环地址和端口".into()))?;
        Ok(Self {
            host: addr.ip().to_string(),
            port: addr.port().into(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    mode: String,
    bypass: Vec<String>,
    same: bool,
    auth: bool,
    http: Endpoint,
    https: Endpoint,
    socks: Endpoint,
    ftp: Endpoint,
}

impl State {
    pub(super) fn hash_fields(&self, hash: &mut sha2::Sha256) {
        use sha2::Digest;
        crate::hash_text(hash, &self.mode);
        hash.update([u8::from(self.same), u8::from(self.auth)]);
        for endpoint in [&self.http, &self.https, &self.socks, &self.ftp] {
            crate::hash_text(hash, &endpoint.host);
            hash.update(endpoint.port.to_be_bytes());
        }
        for entry in &self.bypass {
            crate::hash_text(hash, entry);
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.mode != "none"
    }

    pub(super) fn conflicts(&self) -> Vec<ProxyConflict> {
        if self.mode == "auto" {
            vec![ProxyConflict::PacScript]
        } else {
            Vec::new()
        }
    }

    fn manual(config: &ProxyConfig) -> Result<Self, SysProxyError> {
        if config.http.is_none() && config.https.is_none() && config.socks.is_none() {
            return Err(SysProxyError::Backend("至少选择一项代理协议".into()));
        }
        if config
            .bypass
            .iter()
            .any(|item| item.contains('\0') || item.eq_ignore_ascii_case("<local>"))
        {
            return Err(SysProxyError::Backend(
                "GNOME 绕过列表请使用主机名、域名或 IP 网段".into(),
            ));
        }
        Ok(Self {
            mode: "manual".into(),
            bypass: config.bypass.clone(),
            same: false,
            auth: false,
            http: Endpoint::local(config.http.as_deref())?,
            https: Endpoint::local(config.https.as_deref())?,
            socks: Endpoint::local(config.socks.as_deref())?,
            ftp: Endpoint::default(),
        })
    }

    fn endpoints(&self) -> [&Endpoint; 4] {
        [&self.http, &self.https, &self.socks, &self.ftp]
    }

    fn snapshot(self) -> ProxySnapshot {
        ProxySnapshot::Gnome(Box::new(self))
    }
}

pub(super) fn plan(
    now: &State,
    original: &ProxySnapshot,
    applied: Option<&ProxySnapshot>,
) -> RestorePlan {
    use RestorePlan::*;
    let ProxySnapshot::Gnome(before) = original else {
        return Unverified;
    };
    let Some(ProxySnapshot::Gnome(ours)) = applied else {
        return Unverified;
    };
    if now.mode != "manual" {
        if now.mode == "auto" {
            return Unverified;
        }
        return Superseded;
    }
    if ours.mode != "manual" {
        return Unverified;
    }
    if now.endpoints() != ours.endpoints() || now.auth != ours.auth || now.same != ours.same {
        let still_local = now
            .endpoints()
            .iter()
            .any(|entry| !entry.host.is_empty() && ours.endpoints().contains(entry));
        return if still_local { Unverified } else { Superseded };
    }
    let mut target = before.clone();
    if now.bypass != ours.bypass {
        target.bypass.clone_from(&now.bypass);
    }
    Write(ProxySnapshot::Gnome(target))
}

pub(super) struct GnomeSysProxy;

fn is_gnome(desktop: &str) -> bool {
    desktop
        .split(':')
        .any(|name| name.eq_ignore_ascii_case("GNOME"))
}

pub(super) fn capability() -> crate::ProxyCapability {
    use crate::ProxyCapability;
    if !std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|value| is_gnome(&value)) {
        return ProxyCapability::Unsupported;
    }
    match session() {
        Ok(store) if store.can_write() => ProxyCapability::Available,
        _ => ProxyCapability::Unavailable,
    }
}

fn session() -> Result<Store, SysProxyError> {
    if !std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|value| is_gnome(&value))
        || std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none_or(|value| value.is_empty())
    {
        return Err(SysProxyError::Backend(
            "未找到 GNOME 用户会话，请在应用中使用本地端口".into(),
        ));
    }
    Store::open()
}

fn reject_conflict(state: &State) -> Result<(), SysProxyError> {
    if let Some(reason) = conflict_reason(&state.conflicts()) {
        return Err(SysProxyError::Backend(reason));
    }
    Ok(())
}

fn apply_to(store: &Store, config: &ProxyConfig) -> Result<(), SysProxyError> {
    let next = State::manual(config)?;
    reject_conflict(&store.read())?;
    store.write(&next)
}

fn clear_store(store: &Store) -> Result<(), SysProxyError> {
    let mut current = store.read();
    reject_conflict(&current)?;
    current.mode = "none".into();
    store.write(&current)
}

fn restore_to(store: &Store, state: &State) -> Result<(), SysProxyError> {
    let current = store.read();
    reject_conflict(&current)?;
    store.write(state)
}

fn applied_from(store: &Store, config: &ProxyConfig) -> Result<ProxySnapshot, SysProxyError> {
    let expected = State::manual(config)?;
    let actual = store.read();
    if actual != expected {
        return Err(SysProxyError::Backend(
            "GNOME 代理写入后回读与配置不一致，未确认生效".into(),
        ));
    }
    Ok(actual.snapshot())
}

impl SysProxy for GnomeSysProxy {
    fn snapshot(&self) -> Result<ProxySnapshot, SysProxyError> {
        Ok(session()?.read().snapshot())
    }

    fn apply(&self, config: &ProxyConfig) -> Result<(), SysProxyError> {
        apply_to(&session()?, config)
    }

    fn clear(&self) -> Result<(), SysProxyError> {
        clear_store(&session()?)
    }

    fn restore(&self, snapshot: &ProxySnapshot) -> Result<(), SysProxyError> {
        let ProxySnapshot::Gnome(state) = snapshot else {
            return Err(SysProxyError::Backend("不是 GNOME 系统代理快照".into()));
        };
        restore_to(&session()?, state)
    }

    fn conflicts(&self) -> Result<Vec<ProxyConflict>, SysProxyError> {
        Ok(session()?.read().conflicts())
    }

    fn applied_snapshot(&self, config: &ProxyConfig) -> Result<ProxySnapshot, SysProxyError> {
        applied_from(&session()?, config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::restore_plan;

    fn applied() -> State {
        State::manual(&ProxyConfig::mixed("127.0.0.1:10809", "127.0.0.1:10808")).unwrap()
    }

    #[test]
    fn desktop_names_match_components_only() {
        assert!(is_gnome("ubuntu:GNOME"));
        assert!(is_gnome("GNOME-Classic:GNOME"));
        assert!(!is_gnome("GNOME-Classic:KDE"));
        assert!(!is_gnome(""));
    }

    #[test]
    fn manual_uses_loopback_and_disables_unused_entries() {
        let state = applied();
        assert_eq!(state.bypass, ["localhost", "127.0.0.0/8", "::1"]);
        assert_eq!(state.http.port, 10809);
        assert_eq!(state.socks.port, 10808);
        assert_eq!(state.https, Endpoint::default());
        assert!(!state.same && !state.auth);
        for invalid in ["127.0.0.1:0", "192.0.2.1:80", "invalid"] {
            assert!(State::manual(&ProxyConfig::single(invalid)).is_err());
        }
        assert!(State::manual(&ProxyConfig::default()).is_err());
    }

    #[test]
    fn restore_preserves_external_bypass_and_original_automatic_mode() {
        let store = Store::memory();
        let mut original = store.read();
        original.mode = "auto".into();
        original.auth = true;
        original.ftp = Endpoint {
            host: "old.example".into(),
            port: 21,
        };
        store.write(&original).unwrap();
        let before = store.read().snapshot();
        assert!(before.enabled());
        store.write(&applied()).unwrap();
        let ours = store.read().snapshot();
        let mut changed = store.read();
        changed.bypass.push("private.example".into());
        store.write(&changed).unwrap();
        let RestorePlan::Write(ProxySnapshot::Gnome(target)) =
            restore_plan(&store.read().snapshot(), &before, Some(&ours))
        else {
            panic!()
        };
        store.write(&target).unwrap();
        original.bypass = changed.bypass;
        assert_eq!(store.read(), original);
    }

    #[test]
    fn external_takeover_and_unknown_ownership_never_write() {
        let before = Store::memory().read().snapshot();
        let ours = applied().snapshot();
        assert_eq!(restore_plan(&ours, &before, None), RestorePlan::Unverified);
        assert_eq!(
            restore_plan(&ours, &before, Some(&ours)),
            RestorePlan::Write(before.clone())
        );
        let mut now = applied();
        now.http.port = 9876;
        assert_eq!(plan(&now, &before, Some(&ours)), RestorePlan::Unverified);
        now.socks = Endpoint::default();
        assert_eq!(plan(&now, &before, Some(&ours)), RestorePlan::Superseded);
        for mode in ["none", "auto"] {
            let mut now = applied();
            now.mode = mode.into();
            assert_eq!(
                plan(&now, &before, None),
                RestorePlan::Unverified,
                "缺少写入指纹时不得把 {mode} 当作已让位并改写或清除恢复状态"
            );
        }
    }

    #[test]
    fn fingerprint_tracks_inactive_protocols_and_bypass_boundaries() {
        let mut state = applied();
        state.bypass = vec!["ab".into(), "c".into()];
        let first = state.clone().snapshot().fingerprint();
        state.bypass = vec!["a".into(), "bc".into()];
        let second = state.clone().snapshot().fingerprint();
        assert_ne!(first, second);
        state.ftp.port += 1;
        assert_ne!(second, state.snapshot().fingerprint());
    }

    #[test]
    fn applied_snapshot_requires_exact_manual_configuration() {
        let store = Store::memory();
        let config = ProxyConfig::mixed("127.0.0.1:10809", "127.0.0.1:10808");
        apply_to(&store, &config).unwrap();
        let applied = applied_from(&store, &config).unwrap();
        assert_eq!(applied.conflicts(), Vec::new());
        let changed = ProxyConfig::single("127.0.0.1:10809");
        assert!(applied_from(&store, &changed).is_err());
    }

    #[test]
    fn automatic_proxy_conflict_is_detected_and_never_overwritten() {
        let store = Store::memory();
        let mut auto = store.read();
        auto.mode = "auto".into();
        store.write(&auto).unwrap();
        assert_eq!(auto.conflicts(), vec![ProxyConflict::PacScript]);
        assert_eq!(
            store.read().snapshot().conflicts(),
            vec![ProxyConflict::PacScript]
        );
        let before = store.read();
        assert!(
            apply_to(&store, &ProxyConfig::single("127.0.0.1:10809"))
                .unwrap_err()
                .to_string()
                .contains("PAC")
        );
        assert!(clear_store(&store).is_err());
        let manual = applied();
        assert!(restore_to(&store, &manual).is_err());
        assert_eq!(store.read(), before);
        let mut original = before.clone();
        original.mode = "none".into();
        let before_snapshot = original.snapshot();
        assert_eq!(
            restore_plan(
                &store.read().snapshot(),
                &before_snapshot,
                Some(&manual.snapshot())
            ),
            RestorePlan::Unverified
        );
    }
}
