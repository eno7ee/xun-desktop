use std::io;

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};

use crate::{
    ProxyConfig, ProxyConflict, ProxySnapshot, SysProxy, SysProxyError, conflict_reason,
    encode_bypass, encode_proxy_server, io_reason,
};

const INTERNET_SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";

pub struct WindowsSysProxy;

fn read_snapshot(key: &RegKey) -> Result<ProxySnapshot, SysProxyError> {
    Ok(ProxySnapshot::Windows {
        enabled: read_dword(key, "ProxyEnable")? != 0,
        server_raw: read_sz(key, "ProxyServer")?,
        bypass_raw: read_sz(key, "ProxyOverride")?,
    })
}

fn read_conflicts(key: &RegKey) -> Result<Vec<ProxyConflict>, SysProxyError> {
    let mut conflicts = Vec::new();
    if read_sz(key, "AutoConfigURL")?.is_some_and(|value| !value.trim().is_empty()) {
        conflicts.push(ProxyConflict::PacScript);
    }
    if read_dword(key, "AutoDetect")? != 0 {
        conflicts.push(ProxyConflict::AutoDiscovery);
    }
    Ok(conflicts)
}

fn reject_conflicts(key: &RegKey) -> Result<(), SysProxyError> {
    if let Some(reason) = conflict_reason(&read_conflicts(key)?) {
        return Err(SysProxyError::Backend(reason));
    }
    Ok(())
}

fn verify_snapshot(key: &RegKey, expected: &ProxySnapshot) -> Result<(), SysProxyError> {
    let actual = read_snapshot(key)?;
    if &actual != expected {
        return Err(SysProxyError::Backend(
            "Windows 系统代理写入后回读不一致，未确认生效".to_string(),
        ));
    }
    Ok(())
}

impl SysProxy for WindowsSysProxy {
    fn snapshot(&self) -> Result<ProxySnapshot, SysProxyError> {
        read_snapshot(&open_read()?)
    }

    fn apply(&self, config: &ProxyConfig) -> Result<(), SysProxyError> {
        let server = encode_proxy_server(config)?;
        let bypass = encode_bypass(&config.bypass);
        let key = open_write()?;
        reject_conflicts(&key)?;
        set_value(&key, "ProxyServer", &server)?;
        set_value(&key, "ProxyOverride", &bypass)?;
        set_value(&key, "ProxyEnable", &1u32)?;
        verify_snapshot(
            &key,
            &ProxySnapshot::Windows {
                enabled: true,
                server_raw: Some(server),
                bypass_raw: Some(bypass),
            },
        )?;
        broadcast()
    }

    fn clear(&self) -> Result<(), SysProxyError> {
        let key = open_write()?;
        reject_conflicts(&key)?;
        set_value(&key, "ProxyEnable", &0u32)?;
        let actual = read_snapshot(&key)?;
        if actual.enabled() {
            return Err(SysProxyError::Backend(
                "Windows 系统代理关闭后回读仍为开启，未确认生效".to_string(),
            ));
        }
        broadcast()
    }

    fn restore(&self, snapshot: &ProxySnapshot) -> Result<(), SysProxyError> {
        let ProxySnapshot::Windows {
            enabled,
            server_raw,
            bypass_raw,
        } = snapshot
        else {
            return Err(SysProxyError::Backend(
                "快照格式与当前平台不符：这里需要 Windows 注册表快照".to_string(),
            ));
        };
        let key = open_write()?;
        reject_conflicts(&key)?;
        match server_raw {
            Some(v) => set_value(&key, "ProxyServer", v)?,
            None => delete_value_ignoring_missing(&key, "ProxyServer")?,
        }
        match bypass_raw {
            Some(v) => set_value(&key, "ProxyOverride", v)?,
            None => delete_value_ignoring_missing(&key, "ProxyOverride")?,
        }
        set_value(&key, "ProxyEnable", &(u32::from(*enabled)))?;
        verify_snapshot(&key, snapshot)?;
        broadcast()
    }

    fn conflicts(&self) -> Result<Vec<ProxyConflict>, SysProxyError> {
        read_conflicts(&open_read()?)
    }

    fn applied_snapshot(&self, config: &ProxyConfig) -> Result<ProxySnapshot, SysProxyError> {
        let server = encode_proxy_server(config)?;
        let bypass = encode_bypass(&config.bypass);
        let key = open_read()?;
        reject_conflicts(&key)?;
        let actual = read_snapshot(&key)?;
        let expected = ProxySnapshot::Windows {
            enabled: true,
            server_raw: Some(server),
            bypass_raw: Some(bypass),
        };
        if actual != expected {
            return Err(SysProxyError::Backend(
                "Windows 系统代理写入后回读与配置不一致，未确认生效".to_string(),
            ));
        }
        Ok(actual)
    }
}

pub(super) fn can_access() -> bool {
    open_read().is_ok() && open_write().is_ok()
}

fn open_read() -> Result<RegKey, SysProxyError> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(INTERNET_SETTINGS, KEY_READ)
        .map_err(|error| {
            SysProxyError::Backend(format!("无法读取系统代理设置：{}", io_reason(&error)))
        })
}

fn open_write() -> Result<RegKey, SysProxyError> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(INTERNET_SETTINGS, KEY_READ | KEY_WRITE)
        .map_err(|error| {
            SysProxyError::Backend(format!("无法修改系统代理设置：{}", io_reason(&error)))
        })
}

fn read_sz(key: &RegKey, name: &str) -> Result<Option<String>, SysProxyError> {
    match key.get_value::<String, _>(name) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(SysProxyError::Backend(format!(
            "无法读取系统代理设置：{}",
            io_reason(&error)
        ))),
    }
}

fn read_dword(key: &RegKey, name: &str) -> Result<u32, SysProxyError> {
    match key.get_value::<u32, _>(name) {
        Ok(v) => Ok(v),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(SysProxyError::Backend(format!(
            "无法读取系统代理设置：{}",
            io_reason(&error)
        ))),
    }
}

fn set_value<T: winreg::types::ToRegValue>(
    key: &RegKey,
    name: &str,
    value: &T,
) -> Result<(), SysProxyError> {
    key.set_value(name, value).map_err(|error| {
        SysProxyError::Backend(format!("无法写入系统代理设置：{}", io_reason(&error)))
    })
}

fn delete_value_ignoring_missing(key: &RegKey, name: &str) -> Result<(), SysProxyError> {
    match key.delete_value(name) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(SysProxyError::Backend(format!(
            "无法清理系统代理设置：{}",
            io_reason(&error)
        ))),
    }
}

fn broadcast() -> Result<(), SysProxyError> {
    use windows_sys::Win32::Networking::WinInet::{
        INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED, InternetSetOptionW,
    };
    let changed = unsafe {
        InternetSetOptionW(
            core::ptr::null(),
            INTERNET_OPTION_SETTINGS_CHANGED,
            core::ptr::null(),
            0,
        )
    };
    if changed == 0 {
        return Err(SysProxyError::Backend(
            "系统代理已写入，但通知其它应用刷新失败（部分应用可能不跟随）".to_string(),
        ));
    }
    unsafe {
        InternetSetOptionW(
            core::ptr::null(),
            INTERNET_OPTION_REFRESH,
            core::ptr::null(),
            0,
        )
    };
    Ok(())
}
