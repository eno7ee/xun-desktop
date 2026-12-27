use gio::{Settings, SettingsBackend, SettingsSchema, SettingsSchemaSource, prelude::*};

use super::{Endpoint, State};
use crate::SysProxyError;

const PROXY: &str = "org.gnome.system.proxy";

pub(super) struct Store {
    root: Settings,
    http: Settings,
    https: Settings,
    socks: Settings,
    ftp: Settings,
    sync_default: bool,
}

fn require_keys(schema: &SettingsSchema, keys: &[(&str, &str)]) -> Result<(), SysProxyError> {
    for &(key, kind) in keys {
        if !schema.has_key(key) || schema.key(key).value_type().as_str() != kind {
            return Err(SysProxyError::Unsupported);
        }
    }
    Ok(())
}

impl Store {
    pub(super) fn open() -> Result<Self, SysProxyError> {
        let backend = SettingsBackend::default();
        if matches!(
            backend.type_().name(),
            "GMemorySettingsBackend" | "GNullSettingsBackend"
        ) {
            return Err(SysProxyError::Unsupported);
        }
        Self::with_backend(&backend, true)
    }

    #[cfg(test)]
    pub(super) fn memory() -> Self {
        Self::with_backend(&gio::memory_settings_backend_new(), false)
            .expect("需要安装 gsettings-desktop-schemas")
    }

    fn with_backend(backend: &SettingsBackend, sync_default: bool) -> Result<Self, SysProxyError> {
        let source = SettingsSchemaSource::default().ok_or(SysProxyError::Unsupported)?;
        let schema = source
            .lookup(PROXY, true)
            .ok_or(SysProxyError::Unsupported)?;
        if schema.path().as_deref() != Some("/system/proxy/") {
            return Err(SysProxyError::Unsupported);
        }
        require_keys(
            &schema,
            &[
                ("mode", "s"),
                ("ignore-hosts", "as"),
                ("use-same-proxy", "b"),
            ],
        )?;
        let children = schema.list_children();
        let root = Settings::new_full(&schema, Some(backend), None);
        root.delay();
        let child = |name: &str| {
            let id = format!("{PROXY}.{name}");
            if !children.iter().any(|entry| entry.as_str() == name)
                || source.lookup(&id, true).is_none()
            {
                return Err(SysProxyError::Unsupported);
            }
            let settings = root.child(name);
            let schema = settings
                .settings_schema()
                .ok_or(SysProxyError::Unsupported)?;
            if schema.id().as_str() != id {
                return Err(SysProxyError::Unsupported);
            }
            require_keys(&schema, &[("host", "s"), ("port", "i")])?;
            if name == "http" {
                require_keys(&schema, &[("use-authentication", "b")])?;
            }
            Ok(settings)
        };
        Ok(Self {
            http: child("http")?,
            https: child("https")?,
            socks: child("socks")?,
            ftp: child("ftp")?,
            root,
            sync_default,
        })
    }

    pub(super) fn read(&self) -> State {
        let endpoint = |settings: &Settings| Endpoint {
            host: settings.get("host"),
            port: settings.int("port"),
        };
        State {
            mode: self.root.get("mode"),
            bypass: self.root.get("ignore-hosts"),
            same: self.root.boolean("use-same-proxy"),
            auth: self.http.boolean("use-authentication"),
            http: endpoint(&self.http),
            https: endpoint(&self.https),
            socks: endpoint(&self.socks),
            ftp: endpoint(&self.ftp),
        }
    }

    pub(super) fn can_write(&self) -> bool {
        self.root.is_writable("mode")
            && self.root.is_writable("ignore-hosts")
            && self.root.is_writable("use-same-proxy")
            && self.http.is_writable("use-authentication")
            && [&self.http, &self.https, &self.socks, &self.ftp]
                .into_iter()
                .all(|settings| settings.is_writable("host") && settings.is_writable("port"))
    }

    pub(super) fn write(&self, state: &State) -> Result<(), SysProxyError> {
        let endpoints = [
            (&self.http, &state.http),
            (&self.https, &state.https),
            (&self.socks, &state.socks),
            (&self.ftp, &state.ftp),
        ];
        if state.mode.contains('\0')
            || state.bypass.iter().any(|host| host.contains('\0'))
            || endpoints
                .iter()
                .any(|(_, endpoint)| endpoint.host.contains('\0'))
        {
            return Err(SysProxyError::Backend("代理设置包含无效字符".into()));
        }

        let mut changes = vec![
            (&self.root, "mode", state.mode.to_variant()),
            (&self.root, "ignore-hosts", state.bypass.to_variant()),
            (&self.root, "use-same-proxy", state.same.to_variant()),
            (&self.http, "use-authentication", state.auth.to_variant()),
        ];
        for (settings, endpoint) in endpoints {
            changes.push((settings, "host", endpoint.host.to_variant()));
            changes.push((settings, "port", endpoint.port.to_variant()));
        }
        changes.retain(|(settings, key, value)| settings.value(key) != *value);
        for (settings, key, value) in &changes {
            let schema = settings
                .settings_schema()
                .ok_or(SysProxyError::Unsupported)?;
            if !schema.key(key).range_check(value) {
                return Err(SysProxyError::Backend(format!(
                    "代理设置 {key} 超出允许范围"
                )));
            }
            if !settings.is_writable(key) {
                return Err(SysProxyError::Backend(format!("代理设置 {key} 不可写")));
            }
        }
        for (settings, key, value) in changes {
            if settings.set_value(key, &value).is_err() {
                self.root.revert();
                return Err(SysProxyError::Backend(format!("无法写入代理设置 {key}")));
            }
        }
        self.root.apply();
        if self.sync_default {
            Settings::sync();
        }
        if self.read() != *state {
            return Err(SysProxyError::Backend(
                "GNOME 代理设置写入后回读不一致".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_changes_round_trip_through_shared_memory_backend() {
        let backend = gio::memory_settings_backend_new();
        let writer = Store::with_backend(&backend, false).unwrap();
        let reader = Store::with_backend(&backend, false).unwrap();
        let original = reader.read();
        let mut state = original.clone();
        state.mode = "manual".into();
        state.same = !original.same;
        state.auth = !original.auth;
        state.bypass = vec!["localhost".into(), "::1".into()];
        for (port, endpoint) in (8000..).zip([
            &mut state.http,
            &mut state.https,
            &mut state.socks,
            &mut state.ftp,
        ]) {
            endpoint.host = format!("proxy-{port}.example");
            endpoint.port = port;
        }
        writer.write(&state).unwrap();
        assert_eq!(reader.read(), state);
        writer.write(&original).unwrap();
        assert_eq!(reader.read(), original);
    }

    #[test]
    fn reopened_store_detects_external_takeover_and_retains_new_settings() {
        use crate::{ProxyConfig, RestorePlan, gnome::plan};

        let backend = gio::memory_settings_backend_new();
        let open = || Store::with_backend(&backend, false).unwrap();
        let writer = open();
        assert!(writer.can_write());
        let before = writer.read().snapshot();
        let local =
            State::manual(&ProxyConfig::mixed("127.0.0.1:10809", "127.0.0.1:10808")).unwrap();
        writer.write(&local).unwrap();
        drop(writer);
        let reopened = open();
        let applied = reopened.read().snapshot();
        assert_eq!(applied, local.snapshot());
        let mut external = reopened.read();
        external.mode = "auto".into();
        open().write(&external).unwrap();
        assert!(matches!(
            plan(&reopened.read(), &before, Some(&applied)),
            RestorePlan::Unverified
        ));
        assert_eq!(open().read(), external);

        external.mode = "manual".into();
        external.http.host = "other.example".into();
        external.https.host = "other.example".into();
        external.socks.host = "other.example".into();
        open().write(&external).unwrap();
        assert!(matches!(
            plan(&reopened.read(), &before, Some(&applied)),
            RestorePlan::Superseded
        ));
        assert_eq!(open().read(), external);
    }

    #[test]
    fn invalid_last_port_leaves_no_pending_or_committed_changes() {
        let store = Store::memory();
        let original = store.read();
        let mut state = original.clone();
        state.same = !original.same;
        state.http.host = "proxy.example".into();
        state.ftp.port = 65536;
        assert!(store.write(&state).is_err());
        assert!(!store.root.has_unapplied());
        assert_eq!(store.read(), original);
    }
}
