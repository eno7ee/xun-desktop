use crate::{ProxyConfig, ProxySnapshot, SysProxy, SysProxyError};

pub(crate) struct UnsupportedSysProxy;

impl SysProxy for UnsupportedSysProxy {
    fn snapshot(&self) -> Result<ProxySnapshot, SysProxyError> {
        Err(SysProxyError::Unsupported)
    }

    fn apply(&self, _config: &ProxyConfig) -> Result<(), SysProxyError> {
        Err(SysProxyError::Unsupported)
    }

    fn clear(&self) -> Result<(), SysProxyError> {
        Err(SysProxyError::Unsupported)
    }

    fn restore(&self, _snapshot: &ProxySnapshot) -> Result<(), SysProxyError> {
        Err(SysProxyError::Unsupported)
    }
}
