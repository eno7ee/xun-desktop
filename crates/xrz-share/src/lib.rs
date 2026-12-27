mod combinations;
mod error;
mod generate;
mod model;
mod parse;

pub use combinations::{CombinationIssue, check_combinations};
pub use error::ParseError;
pub use generate::{format_endpoint, generate};
pub use model::{
    Flow, Network, RealitySettings, Security, TlsSettings, TransportSettings, VlessUrl,
};
pub use parse::parse;

pub fn default_bypass() -> Vec<String> {
    let hosts: &[&str] = if cfg!(target_os = "linux") {
        &["localhost", "127.0.0.0/8", "::1"]
    } else if cfg!(windows) {
        &["localhost", "127.*", "<local>", "[::1]"]
    } else {
        &["localhost", "127.*", "<local>", "::1"]
    };
    hosts.iter().map(|host| (*host).to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_bypass_always_includes_ipv6_loopback() {
        let bypass = default_bypass();
        assert!(
            bypass
                .iter()
                .any(|entry| entry == "::1" || entry == "[::1]"),
            "{bypass:?}"
        );
        if cfg!(target_os = "linux") {
            assert_eq!(
                bypass,
                vec![
                    "localhost".to_owned(),
                    "127.0.0.0/8".to_owned(),
                    "::1".to_owned()
                ]
            );
        } else if cfg!(windows) {
            assert_eq!(
                bypass,
                vec![
                    "localhost".to_owned(),
                    "127.*".to_owned(),
                    "<local>".to_owned(),
                    "[::1]".to_owned()
                ]
            );
        } else {
            assert_eq!(
                bypass,
                vec![
                    "localhost".to_owned(),
                    "127.*".to_owned(),
                    "<local>".to_owned(),
                    "::1".to_owned()
                ]
            );
        }
    }
}
