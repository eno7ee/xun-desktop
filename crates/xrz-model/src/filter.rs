use crate::node::Node;

pub fn filter_nodes(nodes: &[Node], query: &str) -> Vec<Node> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return nodes.to_vec();
    }
    let endpoint_query = needle.contains([':', '[', ']']);
    let numeric_query = needle.len() <= 5 && needle.bytes().all(|byte| byte.is_ascii_digit());
    nodes
        .iter()
        .filter(|node| {
            if node.name.to_lowercase().contains(&needle) {
                return true;
            }
            if endpoint_query {
                return node.endpoint().to_lowercase().contains(&needle);
            }
            node.address.to_lowercase().contains(&needle)
                || (numeric_query && node.port.to_string().contains(&needle))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use xrz_share::parse;

    fn node(name: &str, address: &str) -> Node {
        let mut n = Node::from(
            parse(&format!(
                "vless://b831381d-6324-4d53-ad4f-8cda48b30811@{address}:443#{name}"
            ))
            .expect("parse"),
        );
        n.name = name.to_owned();
        n.address = address.to_owned();
        n
    }

    fn sample() -> Vec<Node> {
        vec![
            node("香港 01", "hk.example.com"),
            node("日本 02", "jp1.provider.net"),
            node("US-West", "198.51.100.7"),
        ]
    }

    #[test]
    fn empty_query_returns_all_in_order() {
        let nodes = sample();
        let out = filter_nodes(&nodes, "");
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].name, "香港 01");
        assert_eq!(filter_nodes(&nodes, "   ").len(), 3);
    }

    #[test]
    fn name_substring_matches_case_insensitively() {
        let nodes = sample();
        let out = filter_nodes(&nodes, "香港");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].address, "hk.example.com");
        assert_eq!(filter_nodes(&nodes, "us-west").len(), 1);
    }

    #[test]
    fn address_substring_matches() {
        let nodes = sample();
        assert_eq!(filter_nodes(&nodes, "provider").len(), 1);
        assert_eq!(filter_nodes(&nodes, "198.51").len(), 1);
        assert_eq!(filter_nodes(&nodes, "HK.EXAMPLE").len(), 1);
    }

    #[test]
    fn no_match_returns_empty() {
        let nodes = sample();
        assert!(filter_nodes(&nodes, "不存在").is_empty());
        assert!(filter_nodes(&nodes, "zzz").is_empty());
    }

    #[test]
    fn port_substrings_match_without_reordering() {
        let mut nodes = sample();
        nodes[1].port = 8443;
        assert_eq!(filter_nodes(&nodes, " 84 "), [nodes[1].clone()]);
        assert_eq!(filter_nodes(&nodes, "443"), nodes);
    }

    #[test]
    fn pasted_endpoints_match_the_displayed_host_and_port_together() {
        let mut nodes = sample();
        nodes[1].address = "2001:db8::7".to_owned();
        nodes[1].port = 8443;
        assert_eq!(filter_nodes(&nodes, " HK.EXAMPLE.COM:443 "), &nodes[..1]);
        assert_eq!(filter_nodes(&nodes, "[2001:DB8::7]:8443"), &nodes[1..2]);
        assert_eq!(filter_nodes(&nodes, "db8::7"), &nodes[1..2]);
        assert!(filter_nodes(&nodes, "hk.example.com:8443").is_empty());
    }

    #[test]
    fn empty_input_is_safe() {
        assert!(filter_nodes(&[], "香港").is_empty());
    }
}
