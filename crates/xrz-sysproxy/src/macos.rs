use std::process::Command;

use crate::macos_logic;
use crate::{ProxyConfig, ProxySnapshot, SysProxy, SysProxyError, io_reason};

pub(super) const NETWORK_SETUP: &str = "/usr/sbin/networksetup";

pub(super) fn available() -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(NETWORK_SETUP)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

pub struct MacSysProxy;

impl SysProxy for MacSysProxy {
    fn snapshot(&self) -> Result<ProxySnapshot, SysProxyError> {
        macos_logic::snapshot(&|args| self.run(args))
    }

    fn apply(&self, config: &ProxyConfig) -> Result<(), SysProxyError> {
        macos_logic::apply(&|args| self.run(args), config)
    }

    fn clear(&self) -> Result<(), SysProxyError> {
        macos_logic::clear(&|args| self.run(args))
    }

    fn restore(&self, snapshot: &ProxySnapshot) -> Result<(), SysProxyError> {
        macos_logic::restore(&|args| self.run(args), snapshot)
    }

    fn applied_snapshot(&self, config: &ProxyConfig) -> Result<ProxySnapshot, SysProxyError> {
        macos_logic::applied_snapshot(&|args| self.run(args), config)
    }
}

impl MacSysProxy {
    fn run(&self, args: &[&str]) -> Result<String, SysProxyError> {
        let output = Command::new(NETWORK_SETUP)
            .args(args)
            .output()
            .map_err(|error| {
                SysProxyError::Backend(format!("无法调用系统网络设置：{}", io_reason(&error)))
            })?;
        if !output.status.success() {
            let code = output
                .status
                .code()
                .map_or_else(|| "信号终止".to_owned(), |code| code.to_string());
            eprintln!(
                "networksetup {} 失败（退出码 {code}）：{}",
                args.first().copied().unwrap_or(""),
                String::from_utf8_lossy(&output.stderr).trim()
            );
            return Err(SysProxyError::Backend(format!(
                "系统网络设置命令执行失败（退出码 {code}），请确认网络服务可用后重试"
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }
}
