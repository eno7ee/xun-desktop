use std::collections::{HashMap, HashSet, hash_map::Entry};

use xrz_model::Node;
use xrz_model::node::FieldDiff;
#[cfg(test)]
use xrz_share::parse;

use crate::data::DataStore;
use crate::ui::Toasts;

pub const MAX_IMPORT_LINES: usize = 2000;

pub const MAX_IMPORT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineResult {
    Imported {
        name: String,
    },
    Updated {
        name: String,
        changes: Vec<FieldDiff>,
    },
    Duplicate {
        name: String,
    },
    Rejected {
        reason: String,
    },
}

pub const DUPLICATE_LINE: &str = "已有相同连接目标的节点，已跳过";

pub const UPDATE_PRESERVES_LOCAL: &str = "更新仅替换连接参数，保留本地名称和备注";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub lines: Vec<LineResult>,
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
    pub updated_ids: Vec<String>,
    pub select_error: Option<String>,
    pub dropped: usize,
}

pub(crate) struct ImportPlan {
    added: Vec<Node>,
    updated: Vec<Node>,
    report: ImportReport,
}

impl ImportPlan {
    #[cfg(test)]
    pub(crate) fn report(&self) -> &ImportReport {
        &self.report
    }

    pub(crate) async fn save(
        self,
        data: &DataStore,
        valid: impl Fn() -> bool,
    ) -> Result<ImportReport, String> {
        let mut report = self.report;
        report.select_error = data
            .save_node_changes(self.added, self.updated, valid)
            .await?;
        Ok(report)
    }
}

pub fn import_links(data: &DataStore, links: &[String]) -> Result<ImportReport, String> {
    let existing = data.nodes();
    let plan = plan_import(&existing, links);
    let mut report = plan.report;
    report.select_error = data.apply_node_changes(plan.added, plan.updated)?;
    Ok(report)
}

pub(crate) fn plan_import(existing: &[Node], links: &[String]) -> ImportPlan {
    let (links, dropped) = cap_lines(links);
    let parsed: Vec<_> = links
        .iter()
        .map(|raw| crate::preview::validate_link(raw))
        .collect();
    plan_parsed(existing, parsed, dropped)
}

pub(crate) fn plan_parsed(
    existing: &[Node],
    parsed: Vec<Result<Node, String>>,
    dropped: usize,
) -> ImportPlan {
    let mut added = Vec::new();
    let mut updates = Vec::new();
    let mut skipped = 0;
    let flags = new_target_flags(existing, parsed.iter().map(|line| line.as_ref().ok()));
    let candidates: Vec<Option<&Node>> = parsed.iter().map(|line| line.as_ref().ok()).collect();
    let targets = unique_update_targets(existing, &candidates);
    let lines = parsed
        .into_iter()
        .zip(flags)
        .zip(targets)
        .map(|((line, is_new), target)| match line {
            Ok(node) if is_new => {
                if let Some(index) = target {
                    let previous = &existing[index];
                    let changes = previous.connection_diff(&node);
                    if changes.is_empty() {
                        skipped += 1;
                        return LineResult::Duplicate {
                            name: previous.name.clone(),
                        };
                    }
                    let merged = previous.updated_from(&node);
                    let name = merged.name.clone();
                    updates.push((index, merged));
                    LineResult::Updated { name, changes }
                } else {
                    let name = node.name.clone();
                    added.push(node);
                    LineResult::Imported { name }
                }
            }
            Ok(node) => {
                skipped += 1;
                LineResult::Duplicate { name: node.name }
            }
            Err(reason) => LineResult::Rejected { reason },
        })
        .collect();
    updates.sort_unstable_by_key(|(index, _)| *index);
    let updated: Vec<Node> = updates.into_iter().map(|(_, node)| node).collect();
    let report = ImportReport {
        lines,
        added: added.len(),
        updated: updated.len(),
        skipped,
        updated_ids: updated.iter().map(|node| node.id.clone()).collect(),
        select_error: None,
        dropped,
    };
    ImportPlan {
        added,
        updated,
        report,
    }
}

#[cfg(test)]
fn plan_lines(existing: &[Node], links: &[String]) -> (Vec<Node>, ImportReport) {
    let plan = plan_import(existing, links);
    (plan.added, plan.report)
}

fn identity_key(node: &Node) -> String {
    format!("{}|{}|{}", node.target_address(), node.port, node.uuid)
}

pub(crate) fn unique_update_targets(
    existing: &[Node],
    candidates: &[Option<&Node>],
) -> Vec<Option<usize>> {
    let mut local: HashMap<String, Option<usize>> = HashMap::with_capacity(existing.len());
    for (index, node) in existing.iter().enumerate() {
        local
            .entry(identity_key(node))
            .and_modify(|slot| *slot = None)
            .or_insert(Some(index));
    }
    let mut batch: HashMap<String, Option<&Node>> = HashMap::new();
    for node in candidates.iter().filter_map(|candidate| *candidate) {
        batch
            .entry(identity_key(node))
            .and_modify(|known| {
                if known.is_some_and(|first| !first.same_target(node)) {
                    *known = None;
                }
            })
            .or_insert(Some(node));
    }
    candidates
        .iter()
        .map(|candidate| {
            let node = (*candidate)?;
            let key = identity_key(node);
            let unique_in_batch = batch.get(&key).is_some_and(Option::is_some);
            if unique_in_batch {
                local.get(&key).copied().flatten()
            } else {
                None
            }
        })
        .collect()
}

pub fn mark_new(existing: &[Node], incoming: &[Node]) -> Vec<bool> {
    new_target_flags(existing, incoming.iter().map(Some))
}

pub(crate) fn new_target_flags<'a>(
    existing: &'a [Node],
    mut incoming: impl ExactSizeIterator<Item = Option<&'a Node>>,
) -> Vec<bool> {
    if incoming.len() == 1 {
        return vec![
            incoming
                .next()
                .flatten()
                .is_some_and(|node| !existing.iter().any(|known| known.same_target(node))),
        ];
    }
    let mut flags = vec![false; incoming.len()];
    let mut first = HashMap::with_capacity(incoming.len());
    let mut addresses = HashSet::with_capacity(incoming.len());
    let mut last: Option<&Node> = None;
    for (index, candidate) in incoming.enumerate() {
        let Some(node) = candidate else { continue };
        if last.is_some_and(|previous| previous.same_target(node)) {
            continue;
        }
        last = Some(node);
        if let Entry::Vacant(entry) = first.entry(node.target_key()) {
            addresses.insert(node.target_address());
            entry.insert(index);
            flags[index] = true;
        }
    }
    for node in existing {
        if first.is_empty() {
            break;
        }
        if addresses.contains(&node.target_address())
            && let Some(index) = first.remove(&node.target_key())
        {
            flags[index] = false;
        }
    }
    flags
}

pub(crate) fn capped_input(paste: &str) -> (&str, &str) {
    let limit = paste.floor_char_boundary(MAX_IMPORT_BYTES.min(paste.len()));
    let prefix = &paste[..limit];
    let end = match prefix.match_indices('\n').nth(MAX_IMPORT_LINES - 1) {
        Some((last, _)) => last + 1,
        None if limit == paste.len() => limit,
        None => prefix.rfind('\n').map_or(0, |last| last + 1),
    };
    paste.split_at(end)
}

#[derive(Default)]
pub(crate) struct ImportBudget {
    lines: usize,
    bytes: usize,
}

impl ImportBudget {
    pub(crate) fn accept(&mut self, line: &str) -> bool {
        let bytes = self.bytes + usize::from(self.lines != 0) + line.len();
        if self.lines == MAX_IMPORT_LINES || bytes > MAX_IMPORT_BYTES {
            return false;
        }
        self.lines += 1;
        self.bytes = bytes;
        true
    }
}

fn cap_lines(links: &[String]) -> (&[String], usize) {
    let mut budget = ImportBudget::default();
    let keep = links.iter().take_while(|link| budget.accept(link)).count();
    (&links[..keep], links.len() - keep)
}

const SHARE_PREFIX: &str = "vless://";

pub(crate) fn import_limit_hint() -> String {
    format!(
        "单批上限 {MAX_IMPORT_LINES} 行 / {} MiB，超出部分请分批导入",
        MAX_IMPORT_BYTES / (1024 * 1024)
    )
}

#[derive(Default)]
pub(crate) struct Links {
    pub(crate) text: String,
    budget: ImportBudget,
    pub(crate) truncated: bool,
}

impl Links {
    pub(crate) fn extract(&mut self, text: &str) {
        for word in text.split_whitespace() {
            let Some(at) = find_share_prefix(word) else {
                continue;
            };
            let link = &word[at..];
            if !self.budget.accept(link) {
                self.truncated = true;
                break;
            }
            if !self.text.is_empty() {
                self.text.push('\n');
            }
            self.text.push_str(link);
        }
    }

    pub(crate) fn deep_link(&mut self, url: &str) {
        let Some(body) = deep_link_body(url) else {
            return;
        };
        if find_share_prefix(body).is_some() {
            self.extract(body);
        } else {
            self.extract(&String::from_utf8_lossy(&percent_decode(body)));
        }
    }

    pub(crate) fn arguments(args: &[String]) -> Self {
        let mut links = Self::default();
        for arg in args {
            let arg = arg.trim();
            if find_share_prefix(arg) == Some(0) {
                links.extract(arg);
            } else {
                links.deep_link(arg);
            }
            if links.truncated {
                break;
            }
        }
        links
    }

    pub(crate) fn finish(self, toasts: &Toasts, empty_message: Option<&str>) -> Option<String> {
        if self.truncated {
            toasts.info(import_limit_hint());
        } else if self.text.is_empty()
            && let Some(message) = empty_message
        {
            toasts.info(message);
        }
        (!self.text.is_empty()).then_some(self.text)
    }
}

fn deep_link_body(url: &str) -> Option<&str> {
    let (scheme, body) = url.split_once(':')?;
    scheme
        .eq_ignore_ascii_case("xun-desktop")
        .then(|| body.trim())
}

fn find_share_prefix(text: &str) -> Option<usize> {
    let needle = SHARE_PREFIX.as_bytes();
    text.as_bytes()
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}

fn percent_decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let (Some(high), Some(low)) = (
                bytes.get(index + 1).and_then(|b| hex_digit(*b)),
                bytes.get(index + 2).and_then(|b| hex_digit(*b)),
            )
        {
            out.push((high << 4) | low);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    out
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::validate_link;

    const TOKYO: &str = "vless://b831381d-6324-4d53-ad4f-8cda48b30811@tokyo.example.com:443\
         ?type=tcp&security=reality&pbk=ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg\
         &sid=6ba85179&sni=www.microsoft.com&fp=chrome&flow=xtls-rprx-vision#Tokyo%2001";

    #[test]
    fn valid_link_is_accepted() {
        let node = validate_link(TOKYO).unwrap();
        assert_eq!(node.name, "Tokyo 01");
        assert_eq!(node.address, "tokyo.example.com");
    }

    #[test]
    fn parse_failure_is_rejected() {
        assert!(validate_link("not-a-url").is_err());
    }

    #[test]
    fn blocking_combination_is_rejected() {
        let link = TOKYO.replace("type=tcp", "type=ws");
        let reason = validate_link(&link).unwrap_err();
        assert!(
            reason.contains("REALITY"),
            "应说明 REALITY 组合问题：{reason}"
        );
    }

    #[test]
    fn non_blocking_warning_is_accepted() {
        let link = TOKYO.replace("&sid=6ba85179", "&sid=6ba85179&spx=%2F");
        assert!(validate_link(&link).is_ok());
    }

    #[test]
    fn order_and_length_are_preserved() {
        let (nodes, report) = plan_lines(&[], &[TOKYO.into(), "not-a-url".into(), TOKYO.into()]);
        assert_eq!((nodes.len(), report.added, report.skipped), (1, 1, 1));
        assert!(matches!(
            report.lines.as_slice(),
            [
                LineResult::Imported { .. },
                LineResult::Rejected { .. },
                LineResult::Duplicate { .. }
            ]
        ));
    }

    #[test]
    fn repeated_links_in_one_batch_keep_only_the_first() {
        let (_, report) = plan_lines(&[], &[TOKYO.to_owned(), TOKYO.to_owned()]);
        assert!(matches!(report.lines[0], LineResult::Imported { .. }));
        assert!(
            matches!(report.lines[1], LineResult::Duplicate { .. }),
            "同批重复应跳过第二次：{report:?}"
        );
    }

    #[test]
    fn a_link_already_stored_is_reported_as_duplicate() {
        let stored = Node::from(parse(TOKYO).expect("parse"));
        let (_, report) = plan_lines(&[stored], &[TOKYO.to_owned()]);
        match &report.lines[0] {
            LineResult::Duplicate { name } => assert_eq!(name, "Tokyo 01"),
            other => panic!("已存在的连接目标应判重：{other:?}"),
        }
    }

    #[test]
    fn renaming_does_not_turn_a_stored_node_into_a_new_one() {
        let mut stored = Node::from(parse(TOKYO).expect("parse"));
        stored.name = "改名后".to_owned();
        let renamed_link = TOKYO.replace("Tokyo%2001", "Renamed");
        let (_, report) = plan_lines(&[stored], &[renamed_link]);
        assert!(
            matches!(report.lines[0], LineResult::Duplicate { .. }),
            "改名不构成新连接目标：{report:?}"
        );
    }

    #[test]
    fn update_diff_preserves_local_name_note_and_id() {
        let mut stored = Node::from(parse(TOKYO).expect("parse"));
        stored.id = "local-id".to_owned();
        stored.name = "本地名称".to_owned();
        stored.note = Some("本地备注".to_owned());
        let updated = TOKYO.replace("&flow=xtls-rprx-vision", "");
        let plan = plan_import(std::slice::from_ref(&stored), &[updated]);
        assert_eq!((plan.added.len(), plan.updated.len()), (0, 1));
        assert_eq!(plan.report.updated, 1);
        assert_eq!(plan.report.updated_ids, vec!["local-id".to_owned()]);
        match &plan.report.lines[0] {
            LineResult::Updated { name, changes } => {
                assert_eq!(name, "本地名称");
                assert!(
                    changes.iter().any(|diff| diff.label == "flow"),
                    "{changes:?}"
                );
            }
            other => panic!("同身份变更应预览为更新：{other:?}"),
        }
        let merged = &plan.updated[0];
        assert_eq!(merged.id, "local-id");
        assert_eq!(merged.name, "本地名称");
        assert_eq!(merged.note.as_deref(), Some("本地备注"));
        assert_eq!(merged.flow, xrz_model::Flow::None);
    }

    #[test]
    fn ambiguous_local_identity_adds_new_node_and_keeps_existing_intact() {
        let stored = Node::from(parse(TOKYO).expect("parse"));
        let other =
            Node::from(parse(&TOKYO.replace("&sid=6ba85179", "&sid=ffffffff")).expect("parse"));
        let local = vec![stored, other];
        let changed = TOKYO.replace("&flow=xtls-rprx-vision", "");
        let plan = plan_import(&local, std::slice::from_ref(&changed));
        assert_eq!((plan.added.len(), plan.updated.len()), (1, 0));
        assert_eq!(plan.report.updated, 0);
        assert!(plan.report.updated_ids.is_empty());
        assert!(matches!(
            plan.report.lines.as_slice(),
            [LineResult::Imported { .. }]
        ));
        let duplicate = plan_import(&local, &[TOKYO.replace("Tokyo%2001", "Renamed")]);
        assert_eq!((duplicate.added.len(), duplicate.updated.len()), (0, 0));
        assert!(matches!(
            duplicate.report.lines.as_slice(),
            [LineResult::Duplicate { .. }]
        ));
    }

    #[test]
    fn ambiguous_batch_identity_adds_new_nodes_without_reusing_an_id() {
        let stored = Node::from(parse(TOKYO).expect("parse"));
        let local = vec![stored];
        let flow_changed = TOKYO.replace("&flow=xtls-rprx-vision", "");
        let sid_changed = TOKYO.replace("&sid=6ba85179", "&sid=ffffffff");
        let plan = plan_import(&local, &[flow_changed.clone(), sid_changed]);
        assert_eq!((plan.added.len(), plan.updated.len()), (2, 0));
        assert!(plan.report.updated_ids.is_empty());
        assert!(
            plan.report
                .lines
                .iter()
                .all(|line| matches!(line, LineResult::Imported { .. }))
        );
        let mixed = plan_import(
            &local,
            &[
                TOKYO.replace("Tokyo%2001", "Duplicate"),
                flow_changed.clone(),
            ],
        );
        assert_eq!((mixed.added.len(), mixed.updated.len()), (1, 0));
        assert_eq!(mixed.report.skipped, 1);
        assert!(matches!(
            mixed.report.lines.as_slice(),
            [LineResult::Duplicate { .. }, LineResult::Imported { .. }]
        ));
        let repeated = plan_import(&local, &[flow_changed.clone(), flow_changed]);
        assert_eq!((repeated.added.len(), repeated.updated.len()), (0, 1));
        assert_eq!(repeated.report.updated_ids.len(), 1);
        assert_eq!(repeated.report.skipped, 1);
        assert!(matches!(
            repeated.report.lines.as_slice(),
            [LineResult::Updated { .. }, LineResult::Duplicate { .. }]
        ));
    }

    #[test]
    fn a_different_port_is_a_new_node() {
        let stored = Node::from(parse(TOKYO).expect("parse"));
        let other = TOKYO.replace(":443?", ":8443?");
        let (_, report) = plan_lines(&[stored], &[other]);
        assert!(
            matches!(report.lines[0], LineResult::Imported { .. }),
            "端口不同应视为新节点：{report:?}"
        );
    }

    #[test]
    fn batch_flags_match_first_occurrences_across_batch_sizes() {
        let base = Node::from(parse(TOKYO).unwrap());
        let mut stored = base.clone();
        stored.address.make_ascii_uppercase();
        let incoming: Vec<_> = (0..100)
            .map(|i| {
                let mut node = base.clone();
                node.port += i % 23;
                node.name = i.to_string();
                node.note = Some(i.to_string());
                node
            })
            .collect();
        for size in 0..=incoming.len() {
            let expected: Vec<_> = (0..size).map(|row| (1..23).contains(&row)).collect();
            assert_eq!(
                mark_new(std::slice::from_ref(&stored), &incoming[..size]),
                expected
            );
        }
    }

    #[test]
    fn duplicate_reason_names_the_next_step() {
        assert!(DUPLICATE_LINE.contains("跳过"));
        assert!(!DUPLICATE_LINE.contains("http"));
    }

    #[test]
    fn cap_lines_keeps_everything_at_the_limit() {
        let links = vec![TOKYO.to_owned(); MAX_IMPORT_LINES];
        let (kept, dropped) = cap_lines(&links);
        assert_eq!(kept.len(), MAX_IMPORT_LINES);
        assert_eq!(dropped, 0);
    }

    #[test]
    fn cap_lines_truncates_and_counts_the_surplus() {
        let links = vec![TOKYO.to_owned(); MAX_IMPORT_LINES + 7];
        let (kept, dropped) = cap_lines(&links);
        assert_eq!(kept.len(), MAX_IMPORT_LINES);
        assert_eq!(dropped, 7);
        assert_eq!(&links[..MAX_IMPORT_LINES], kept);
    }

    #[test]
    fn shared_limit_hint_reports_line_and_byte_budgets() {
        let hint = import_limit_hint();
        let lines = MAX_IMPORT_LINES.to_string();
        assert!(hint.contains(lines.as_str()), "{hint}");
        let mib = format!("{} MiB", MAX_IMPORT_BYTES / (1024 * 1024));
        assert!(hint.contains(mib.as_str()), "{hint}");
        assert!(hint.contains("分批"), "{hint}");
    }
}
