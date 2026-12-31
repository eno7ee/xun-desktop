use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use nsh_core::prelude::*;
#[cfg(not(target_arch = "wasm32"))]
use xrz_model::store::{ConfigFile, PreparedWrite};
use xrz_model::{
    AssembledConfig, ConsoleView, CorruptFallback, KernelConfigValues, KernelToken, Node, Settings,
    Store, SysProxyPrefs, assemble_with_nodes, geo::GeoSource, routing::RoutingMode,
    settings::ProbeMode,
};
#[cfg(target_arch = "wasm32")]
use xrz_model::{Flow, Network, RealitySettings, Security};

#[cfg(not(target_arch = "wasm32"))]
mod bundled_geo;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use bundled_geo::{STARTER, is_starter, stage_bundled_site};
#[cfg(not(target_arch = "wasm32"))]
mod preferences;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) const CONSOLE_VIEW_SAVE_FAILED_TITLE: &str = "保存视图偏好失败";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Preference {
    View(ConsoleView),
    AutoConnect(bool),
    BackgroundAlerts(bool),
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    StartMinimized(bool),
    CloseToTray(bool),
    Appearance(xrz_model::settings::AppearanceMode),
    Accent(String),
    Probe(ProbeMode),
    Fonts(xrz_model::settings::FontPrefs),
    #[cfg(not(target_arch = "wasm32"))]
    UpdateChannel(xrz_model::settings::UpdateChannel),
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct DisplayPreferences {
    pub console_view: ConsoleView,
    pub auto_connect: bool,
    pub background_alerts: bool,
    pub start_minimized: bool,
    pub close_to_tray: bool,
    pub appearance: xrz_model::settings::AppearanceMode,
    pub accent: String,
    pub probe: xrz_model::settings::ProbePrefs,
    pub fonts: xrz_model::settings::FontPrefs,
    pub update_channel: xrz_model::settings::UpdateChannel,
}

impl DisplayPreferences {
    fn from_settings(s: &Settings) -> Self {
        Self {
            console_view: s.console_view,
            auto_connect: s.auto_connect,
            background_alerts: s.background_alerts,
            start_minimized: s.start_minimized,
            close_to_tray: s.close_to_tray,
            appearance: s.appearance,
            accent: s.accent.clone(),
            probe: s.probe,
            fonts: s.fonts.clone(),
            update_channel: s.update_channel,
        }
    }

    fn update(s: &mut Settings, changes: &[Preference]) {
        let mut prefs = Self::from_settings(s);
        for change in changes {
            change.apply(&mut prefs);
        }
        s.console_view = prefs.console_view;
        s.auto_connect = prefs.auto_connect;
        s.background_alerts = prefs.background_alerts;
        s.start_minimized = prefs.start_minimized;
        s.close_to_tray = prefs.close_to_tray;
        s.appearance = prefs.appearance;
        s.accent = prefs.accent;
        s.probe = prefs.probe;
        s.fonts = prefs.fonts;
        s.update_channel = prefs.update_channel;
    }
}

impl Preference {
    fn apply(&self, s: &mut DisplayPreferences) {
        match self {
            Self::View(view) => s.console_view = *view,
            Self::AutoConnect(value) => s.auto_connect = *value,
            Self::BackgroundAlerts(value) => s.background_alerts = *value,
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            Self::StartMinimized(value) => s.start_minimized = *value,
            Self::CloseToTray(value) => s.close_to_tray = *value,
            Self::Appearance(value) => s.appearance = *value,
            Self::Accent(value) => s.accent.clone_from(value),
            Self::Probe(mode) => s.probe.mode = *mode,
            Self::Fonts(value) => s.fonts.clone_from(value),
            #[cfg(not(target_arch = "wasm32"))]
            Self::UpdateChannel(value) => s.update_channel = *value,
        }
    }
}

pub const DELETE_CURRENT_NODE_WHILE_RUNNING: &str =
    "当前节点正在使用中：先停止内核或切换到其他节点，再删除";

pub const DELETE_SWITCHING_NODE: &str = "内核仍可能使用该节点，请确认切换或停止完成后再删除";

pub fn deletion_blocked(is_current: bool, kernel_running: bool) -> Option<&'static str> {
    (is_current && kernel_running).then_some(DELETE_CURRENT_NODE_WHILE_RUNNING)
}

pub use xrz_model::store::NodePrefs;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletionSkip {
    pub id: String,
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchDeleteReport {
    pub deleted: Vec<String>,
    pub skipped: Vec<DeletionSkip>,
    pub pref_error: Option<String>,
}

#[derive(Clone)]
pub struct DataStore {
    dir: PathBuf,
    store: Store,
    nodes: Signal<Rc<Vec<Node>>>,
    settings: Signal<Settings>,
    unsaved_choice: Signal<Option<String>>,
    node_prefs: Signal<Rc<NodePrefs>>,
    pending_node_saves: Rc<Cell<usize>>,
    #[cfg(not(target_arch = "wasm32"))]
    preferences: preferences::PreferenceSave,
    corrupt: Rc<[CorruptFallback]>,
    #[cfg(not(target_arch = "wasm32"))]
    bundled_geo_failure: Option<String>,
}

impl DataStore {
    pub fn open() -> Self {
        Self::open_in(&data_dir())
    }

    pub(crate) fn open_in(dir: &Path) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let outcome = bundled_geo::import_if_fresh_from(dir, None);
            Self::open_with_bundled_outcome(dir, outcome)
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self::load(dir)
        }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    fn open_in_with_bundle(dir: &Path, source: Option<&Path>) -> Self {
        let outcome = bundled_geo::import_if_fresh_from(dir, source);
        Self::open_with_bundled_outcome(dir, outcome)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn open_with_bundled_outcome(dir: &Path, outcome: bundled_geo::Outcome) -> Self {
        let mut data = Self::load(dir);
        data.bundled_geo_failure = match outcome {
            bundled_geo::Outcome::Failed(message) => Some(message),
            _ => None,
        };
        data
    }

    fn load(dir: &Path) -> Self {
        let store = Store::new(dir);
        #[cfg(target_arch = "wasm32")]
        let (nodes, settings, node_prefs) =
            (preview_nodes(), preview_settings(), NodePrefs::default());
        #[cfg(not(target_arch = "wasm32"))]
        let (nodes, settings, node_prefs) = (
            store.load_nodes(),
            store.load_settings(),
            store.load_node_prefs(),
        );
        let corrupt = store.take_corrupt_fallbacks();
        let settings = signal(settings);
        let unsaved_choice = signal(None);
        #[cfg(not(target_arch = "wasm32"))]
        let preferences = preferences::PreferenceSave::new(
            store.clone(),
            settings,
            unsaved_choice,
            Owner::current(),
        );
        Self {
            nodes: signal(Rc::new(nodes)),
            settings,
            unsaved_choice,
            node_prefs: signal(Rc::new(node_prefs)),
            store,
            dir: dir.to_path_buf(),
            pending_node_saves: Rc::new(Cell::new(0)),
            #[cfg(not(target_arch = "wasm32"))]
            preferences,
            corrupt: corrupt.into(),
            #[cfg(not(target_arch = "wasm32"))]
            bundled_geo_failure: None,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn bundled_geo_failure(&self) -> Option<&str> {
        self.bundled_geo_failure.as_deref()
    }

    pub fn corrupt_fallbacks(&self) -> &[CorruptFallback] {
        &self.corrupt
    }

    pub fn nodes(&self) -> Rc<Vec<Node>> {
        self.nodes.get()
    }

    pub fn settings(&self) -> Settings {
        self.settings.get()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn track_configuration(&self) {
        self.settings.with(|_| ());
        self.nodes.with(|_| ());
    }

    pub(crate) fn display_preferences(&self) -> DisplayPreferences {
        let preferences = self.settings.with(DisplayPreferences::from_settings);
        #[cfg(not(target_arch = "wasm32"))]
        let preferences = self.preferences.overlay(preferences);
        preferences
    }

    pub(crate) fn console_view(&self) -> ConsoleView {
        self.display_preferences().console_view
    }

    pub(crate) fn request_preference(&self, change: Preference, toasts: &crate::ui::Toasts) {
        #[cfg(not(target_arch = "wasm32"))]
        self.preferences.request(change, toasts);
        #[cfg(target_arch = "wasm32")]
        if let Err(message) = self.mutate_settings(|s| DisplayPreferences::update(s, &[change])) {
            toasts.failure("设置保存失败", message);
        }
    }

    pub(crate) fn request_console_view(&self, view: ConsoleView, toasts: &crate::ui::Toasts) {
        self.request_preference(Preference::View(view), toasts);
    }

    pub(crate) fn preference_save_pending(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.preferences.pending()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    pub fn node_prefs(&self) -> Rc<NodePrefs> {
        self.node_prefs.get()
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.node_prefs.get().favorites.contains(id)
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.node_prefs.get().pinned.contains(id)
    }

    pub fn set_favorite(&self, id: &str, favorite: bool) -> Result<(), String> {
        let mut next = (*self.node_prefs.get()).clone();
        if favorite {
            next.favorites.insert(id.to_owned());
        } else {
            next.favorites.remove(id);
        }
        self.persist_node_prefs(&next)?;
        self.node_prefs.set(Rc::new(next));
        Ok(())
    }

    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<(), String> {
        let mut next = (*self.node_prefs.get()).clone();
        if pinned {
            next.pinned.insert(id.to_owned());
        } else {
            next.pinned.remove(id);
        }
        self.persist_node_prefs(&next)?;
        self.node_prefs.set(Rc::new(next));
        Ok(())
    }

    fn persist_node_prefs(&self, prefs: &NodePrefs) -> Result<(), String> {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (prefs, &self.dir);
            Ok(())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let path = self.store.writable_path(ConfigFile::NodePrefs).map_err(|_| "保存节点偏好失败：为保护原文件，已暂停保存收藏与置顶。请修复 node-prefs.json 后重启。".to_owned())?;
            let mut favorites: Vec<&String> = prefs.favorites.iter().collect();
            favorites.sort();
            let mut pinned: Vec<&String> = prefs.pinned.iter().collect();
            pinned.sort();
            let value = serde_json::json!({
                "favorites": favorites,
                "pinned": pinned,
            });
            let text = serde_json::to_string_pretty(&value)
                .map_err(|_| "保存节点偏好失败：序列化失败".to_owned())?;
            xrz_model::write_private(&path, text.as_bytes())
                .map_err(|e| format!("保存节点偏好失败：{}", crate::io_copy::reason(&e)))
        }
    }

    pub fn dir(&self) -> PathBuf {
        self.dir.clone()
    }

    pub fn current_node(&self) -> Option<Node> {
        self.settings.with(|settings| {
            let current = settings.current_node.as_deref()?;
            self.nodes
                .with(|nodes| nodes.iter().find(|node| node.id == current).cloned())
        })
    }

    pub fn add_nodes(&self, nodes: Vec<Node>) -> Result<(), String> {
        if nodes.is_empty() {
            return Ok(());
        }
        let mut next = (*self.nodes.get()).clone();
        next.extend(nodes);
        self.store
            .save_nodes(&next)
            .map_err(|e| format!("保存节点失败：{}", crate::io_copy::reason(&e)))?;
        self.nodes.set(Rc::new(next));
        Ok(())
    }

    pub fn add_node_selecting_first(&self, node: Node) -> Result<(), String> {
        self.add_nodes_selecting_first(vec![node])?
            .map_or(Ok(()), Err)
    }

    fn merge_node_changes(
        current: &[Node],
        added: Vec<Node>,
        updated: Vec<Node>,
    ) -> Result<(Vec<Node>, Option<String>), String> {
        let first = added
            .first()
            .filter(|_| current.is_empty())
            .map(|node| node.id.clone());
        let mut next = current.to_vec();
        for update in updated {
            let Some(slot) = next.iter_mut().find(|node| node.id == update.id) else {
                return Err("节点已被删除，保存未生效".to_owned());
            };
            *slot = update;
        }
        next.extend(added);
        Ok((next, first))
    }

    pub(crate) fn node_save_pending(&self) -> bool {
        self.pending_node_saves.get() > 0
    }

    pub(crate) fn apply_node_changes(
        &self,
        added: Vec<Node>,
        updated: Vec<Node>,
    ) -> Result<Option<String>, String> {
        let current = self.nodes();
        let (next, first) = Self::merge_node_changes(&current, added, updated)?;
        if next != *current {
            self.store
                .save_nodes(&next)
                .map_err(|e| format!("保存节点失败：{}", crate::io_copy::reason(&e)))?;
            self.nodes.set(Rc::new(next));
        }
        Ok(first.and_then(|id| self.set_current_node(Some(id)).err()))
    }

    pub(crate) async fn save_node_changes(
        &self,
        added: Vec<Node>,
        updated: Vec<Node>,
        valid: impl Fn() -> bool,
    ) -> Result<Option<String>, String> {
        #[cfg(target_arch = "wasm32")]
        {
            if !valid() {
                return Ok(None);
            }
            self.apply_node_changes(added, updated)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.save_node_changes_native(added, updated, valid).await
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn save_node_changes_native(
        &self,
        added: Vec<Node>,
        updated: Vec<Node>,
        valid: impl Fn() -> bool,
    ) -> Result<Option<String>, String> {
        let current = self.nodes();
        let (next, first) = Self::merge_node_changes(&current, added, updated)?;
        if next == *current {
            return Ok(None);
        }
        let _pending = PendingNodeSave::begin(&self.pending_node_saves);
        let nodes_path = self
            .store
            .writable_path(ConfigFile::Nodes)
            .map_err(|e| e.to_string())?;
        let (next, nodes_write) = blocking(move || prepare_nodes_write(&nodes_path, next))
            .await
            .unwrap_or_else(|_| Err("保存节点失败：后台任务未完成".to_owned()))?;
        if !self.save_ready(&current, &valid)? {
            return Ok(None);
        }
        let Some(first) = first else {
            return self.commit_node_save(next, nodes_write, None);
        };
        let settings_path = match self.store.writable_path(ConfigFile::Settings) {
            Ok(path) => path,
            Err(error) => {
                self.commit_node_save(next, nodes_write, None)?;
                return Ok(Some(error.to_string()));
            }
        };
        for _ in 0..SETTINGS_PREPARE_RETRIES {
            let observed = self.settings();
            let path = settings_path.clone();
            let first_for_write = first.clone();
            let prepared = blocking(move || {
                prepare_settings_write(&path, observed, |settings| {
                    settings.current_node = Some(first_for_write);
                })
            })
            .await
            .unwrap_or_else(|_| Err("保存设置失败：后台任务未完成".to_owned()));
            if !self.save_ready(&current, &valid)? {
                return Ok(None);
            }
            match prepared {
                Ok((observed, next_settings, write)) if self.settings() == observed => {
                    return self.commit_node_save(next, nodes_write, Some((next_settings, write)));
                }
                Ok(_) => {}
                Err(error) => {
                    self.commit_node_save(next, nodes_write, None)?;
                    return Ok(Some(error));
                }
            }
        }
        self.commit_node_save(next, nodes_write, None)?;
        Ok(Some(SETTINGS_CHANGED_DURING_SAVE.to_owned()))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_ready(
        &self,
        current: &Rc<Vec<Node>>,
        valid: &impl Fn() -> bool,
    ) -> Result<bool, String> {
        if !valid() {
            return Ok(false);
        }
        if !Rc::ptr_eq(&self.nodes(), current) {
            return Err(NODE_LIBRARY_CHANGED.to_owned());
        }
        Ok(true)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn commit_node_save(
        &self,
        next: Vec<Node>,
        nodes: PreparedWrite,
        selection: Option<(Settings, PreparedWrite)>,
    ) -> Result<Option<String>, String> {
        nodes
            .commit()
            .map_err(|e| format!("保存节点失败：{}", crate::io_copy::reason(&e)))?;
        let settings = selection.map(|(settings, write)| write.commit().map(|()| settings));
        batch(|| {
            self.nodes.set(Rc::new(next));
            match settings {
                Some(Ok(settings)) => self.publish_saved_settings(settings),
                Some(Err(error)) => {
                    return Ok(Some(format!(
                        "保存设置失败：{}",
                        crate::io_copy::reason(&error)
                    )));
                }
                None => {}
            }
            Ok(None)
        })
    }

    pub(crate) fn add_nodes_selecting_first(
        &self,
        nodes: Vec<Node>,
    ) -> Result<Option<String>, String> {
        let first = nodes
            .first()
            .filter(|_| self.nodes().is_empty())
            .map(|node| node.id.clone());
        self.add_nodes(nodes)?;
        Ok(first.and_then(|id| self.set_current_node(Some(id)).err()))
    }

    pub fn update_node(&self, id: &str, mut node: Node) -> Result<(), String> {
        let mut nodes = (*self.nodes.get()).clone();
        let Some(slot) = nodes.iter_mut().find(|n| n.id == id) else {
            return Err("节点已被删除，保存未生效".to_owned());
        };
        node.id = id.to_owned();
        *slot = node;
        self.store
            .save_nodes(&nodes)
            .map_err(|e| format!("保存节点失败：{}", crate::io_copy::reason(&e)))?;
        self.nodes.set(Rc::new(nodes));
        Ok(())
    }

    pub fn remove_node(&self, id: &str) -> Result<(), String> {
        if let Some(reason) = self.rule_reference_reason(id) {
            return Err(reason);
        }
        let mut nodes = (*self.nodes.get()).clone();
        nodes.retain(|n| n.id != id);
        self.store
            .save_nodes(&nodes)
            .map_err(|e| format!("保存节点失败：{}", crate::io_copy::reason(&e)))?;
        self.nodes.set(Rc::new(nodes));
        self.finish_deletion(std::iter::once(id))
    }

    fn finish_deletion<'a>(
        &self,
        deleted: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), String> {
        let deleted: Vec<&str> = deleted.into_iter().collect();
        let mut errors = Vec::new();
        if self
            .settings
            .get()
            .current_node
            .as_deref()
            .is_some_and(|id| deleted.contains(&id))
            && let Err(error) = self.set_current_node(None)
        {
            let mut settings = self.settings.get();
            settings.current_node = None;
            self.unsaved_choice.set(None);
            self.settings.set(settings);
            errors.push(error);
        }
        if let Err(error) = self.clean_deleted_prefs(deleted) {
            errors.push(error);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("；"))
        }
    }

    fn clean_deleted_prefs<'a>(
        &self,
        deleted: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), String> {
        let current = self.node_prefs.get();
        let mut next = (*current).clone();
        let mut changed = false;
        for id in deleted {
            changed |= next.favorites.remove(id);
            changed |= next.pinned.remove(id);
        }
        if !changed {
            return Ok(());
        }
        let result = self.persist_node_prefs(&next);
        self.node_prefs.set(Rc::new(next));
        result
    }

    fn publish_saved_settings(&self, settings: Settings) {
        self.unsaved_choice.set(None);
        self.settings.set(settings);
    }

    fn mutate_settings(&self, mutate: impl FnOnce(&mut Settings)) -> Result<(), String> {
        #[cfg(not(target_arch = "wasm32"))]
        self.writable_settings_path()?;
        let mut settings = self.settings.get();
        mutate(&mut settings);
        self.store
            .save_settings(&settings)
            .map_err(|e| format!("保存设置失败：{}", crate::io_copy::reason(&e)))?;
        self.publish_saved_settings(settings);
        Ok(())
    }

    pub fn rule_reference_reason(&self, id: &str) -> Option<String> {
        let positions: Vec<String> = self.settings.with(|settings| {
            settings
                .routing
                .rules
                .iter()
                .enumerate()
                .filter(|(_, rule)| rule.fixed_node_id.as_deref() == Some(id))
                .map(|(index, rule)| {
                    format!(
                        "第 {} 条规则（{} {}）",
                        index + 1,
                        rule.kind.label(),
                        rule.pattern
                    )
                })
                .collect()
        });
        if positions.is_empty() {
            return None;
        }
        Some(format!(
            "节点被{}指定为固定出口，请先修改规则并保存后再删除",
            positions.join("、")
        ))
    }

    pub fn delete_node(&self, id: &str, kernel_running: bool) -> Result<(), String> {
        if let Some(reason) = self.deletion_blocked_reason(id, kernel_running) {
            return Err(reason.to_owned());
        }
        if let Some(reason) = self.rule_reference_reason(id) {
            return Err(reason);
        }
        self.remove_node(id)
    }

    pub fn deletion_blocked_reason(&self, id: &str, kernel_running: bool) -> Option<&'static str> {
        let is_current = self
            .settings
            .with(|s| s.current_node.as_deref() == Some(id));
        deletion_blocked(is_current, kernel_running)
    }

    pub fn batch_deletion_blocked(
        &self,
        id: &str,
        kernel_running: bool,
        switching: bool,
    ) -> Option<&'static str> {
        let is_current = self.settings.get().current_node.as_deref() == Some(id);
        deletion_blocked(is_current, kernel_running)
            .or_else(|| switching.then_some(DELETE_SWITCHING_NODE))
    }

    pub(crate) fn batch_delete_reason(
        &self,
        id: &str,
        kernel_running: bool,
        protected: bool,
    ) -> Option<String> {
        self.deletion_blocked_reason(id, kernel_running)
            .map(str::to_owned)
            .or_else(|| self.rule_reference_reason(id))
            .or_else(|| protected.then(|| DELETE_SWITCHING_NODE.to_owned()))
    }

    pub fn delete_nodes(
        &self,
        ids: &[String],
        kernel_running: bool,
        protected: &[String],
    ) -> Result<BatchDeleteReport, String> {
        let selected: HashSet<&str> = ids.iter().map(String::as_str).collect();
        if selected.is_empty() {
            return Ok(BatchDeleteReport::default());
        }
        let mut next = (*self.nodes.get()).clone();
        let mut report = BatchDeleteReport::default();
        next.retain(|node| {
            if !selected.contains(node.id.as_str()) {
                return true;
            }
            let reason =
                self.batch_delete_reason(&node.id, kernel_running, protected.contains(&node.id));
            if let Some(reason) = reason {
                report.skipped.push(DeletionSkip {
                    id: node.id.clone(),
                    name: node.name.clone(),
                    reason,
                });
                true
            } else {
                report.deleted.push(node.id.clone());
                false
            }
        });
        if report.deleted.is_empty() {
            return Ok(report);
        }
        self.store
            .save_nodes(&next)
            .map_err(|e| format!("保存节点失败：{}", crate::io_copy::reason(&e)))?;
        self.nodes.set(Rc::new(next));
        if let Err(error) = self.finish_deletion(report.deleted.iter().map(String::as_str)) {
            report.pref_error = Some(error);
        }
        Ok(report)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn writable_settings_path(&self) -> Result<PathBuf, String> {
        self.store
            .writable_path(ConfigFile::Settings)
            .map_err(|e| e.to_string())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn confirm_switch(
        &self,
        id: String,
        original: Settings,
        staged: xrz_model::store::PreparedWrite,
    ) -> Result<(), String> {
        let mut latest = self.settings();
        let unchanged = latest == original;
        latest.current_node = Some(id.clone());
        let result = if unchanged {
            self.store
                .writable_path(ConfigFile::Settings)
                .and_then(|_| staged.commit())
        } else {
            self.store.save_settings(&latest)
        };
        if result.is_ok() {
            self.publish_saved_settings(latest);
        } else {
            self.unsaved_choice.set(Some(id));
            self.settings.set(latest);
        }
        result.map_err(|e| format!("本次选择未能保存：{}", crate::io_copy::reason(&e)))
    }

    pub(crate) fn unsaved_choice(&self) -> Option<String> {
        self.unsaved_choice
            .get()
            .filter(|id| self.current_node().is_some_and(|node| node.id == *id))
    }

    pub fn set_current_node(&self, id: Option<String>) -> Result<(), String> {
        self.mutate_settings(|settings| settings.current_node = id)
    }

    pub fn kernel_config(&self) -> KernelConfigValues {
        self.settings.with(KernelConfigValues::from_settings)
    }

    pub fn set_kernel_config(&self, values: &KernelConfigValues) -> Result<(), String> {
        self.mutate_settings(|settings| values.apply_to(settings))
    }

    pub(crate) fn restore_kernel_config(
        &self,
        before: &KernelConfigValues,
        applied: &KernelConfigValues,
    ) -> Result<(), String> {
        fn restore<T: Eq + Clone>(current: &mut T, before: &T, applied: &T) {
            if before != applied && current == applied {
                current.clone_from(before);
            }
        }
        self.mutate_settings(|s| {
            restore(&mut s.socks_port, &before.socks_port, &applied.socks_port);
            restore(&mut s.http_port, &before.http_port, &applied.http_port);
            restore(&mut s.log_level, &before.log_level, &applied.log_level);
            restore(
                &mut s.geo_asset_dir,
                &before.geo_asset_dir,
                &applied.geo_asset_dir,
            );
            restore(&mut s.routing, &before.routing, &applied.routing);
            restore(&mut s.dns, &before.dns, &applied.dns);
        })
    }

    pub fn set_sysproxy_enabled(&self, enabled: bool) -> Result<(), String> {
        self.save_proxy_marker(enabled, None)
    }

    pub(crate) fn save_proxy_marker(
        &self,
        enabled: bool,
        fingerprint: Option<String>,
    ) -> Result<(), String> {
        self.mutate_settings(|settings| {
            settings.sysproxy.enabled = enabled;
            settings.sysproxy.pending = false;
            settings.sysproxy.applied_fingerprint = fingerprint;
        })
    }

    pub fn set_sysproxy_pending(&self, pending: bool) -> Result<(), String> {
        self.mutate_settings(|settings| {
            settings.sysproxy.pending = pending;
            if pending {
                settings.sysproxy.applied_fingerprint = None;
            }
        })
    }

    pub fn set_auto_connect(&self, enabled: bool) -> Result<(), String> {
        self.mutate_settings(|settings| settings.auto_connect = enabled)
    }

    pub fn set_sysproxy_prefs(&self, prefs: &SysProxyPrefs) -> Result<(), String> {
        self.mutate_settings(|settings| settings.sysproxy = prefs.clone())
    }

    pub fn set_start_minimized(&self, enabled: bool) -> Result<(), String> {
        self.mutate_settings(|settings| settings.start_minimized = enabled)
    }

    pub fn set_close_to_tray(&self, enabled: bool) -> Result<(), String> {
        self.mutate_settings(|settings| settings.close_to_tray = enabled)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn saved_update_channel(&self) -> xrz_model::settings::UpdateChannel {
        self.settings.with(|settings| settings.update_channel)
    }

    pub fn set_probe_mode(&self, mode: ProbeMode) -> Result<(), String> {
        self.mutate_settings(|settings| settings.probe.mode = mode)
    }

    pub fn set_console_view(&self, view: ConsoleView) -> Result<(), String> {
        self.mutate_settings(|settings| settings.console_view = view)
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn set_console_view_prepare_hook(&self, hook: Option<preferences::PrepareHook>) {
        self.preferences.set_prepare_hook(hook);
    }

    pub fn set_routing_mode(&self, mode: RoutingMode) -> Result<(), String> {
        self.mutate_settings(|settings| settings.routing.mode = mode)
    }

    pub fn set_accent(&self, id: &str) -> Result<(), String> {
        self.mutate_settings(|settings| settings.accent = id.to_owned())
    }

    pub fn set_kernel_token(&self, token: Option<KernelToken>) -> Result<(), String> {
        self.mutate_settings(|settings| settings.kernel_token = token)
    }

    pub fn set_geo_asset_dir(&self, dir: Option<PathBuf>) -> Result<(), String> {
        self.mutate_settings(|settings| settings.geo_asset_dir = dir)
    }

    pub(crate) fn geo_asset_dir(&self) -> Option<PathBuf> {
        self.settings
            .with(|settings| settings.geo_asset_dir.clone())
    }

    pub fn set_geo_source(&self, source: GeoSource) -> Result<(), String> {
        self.mutate_settings(|settings| settings.geo_source = source)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn uses_geo_source(&self, source: &GeoSource) -> bool {
        self.settings
            .with(|settings| &settings.geo_source == source)
    }

    pub(crate) fn assemble_current(&self) -> Result<AssembledConfig, String> {
        let nodes = self.nodes();
        let node = self.current_node();
        let settings = self.settings.get();
        assemble_with_nodes(node.as_ref(), &settings, nodes.as_slice()).map_err(|e| e.to_string())
    }

    pub fn assemble_for_launch(&self) -> Result<(AssembledConfig, PathBuf), String> {
        let cfg = self.assemble_current()?;
        let path = self.dir.join("config.json");
        let text = serde_json::to_string_pretty(&cfg.json)
            .map_err(|_| "配置生成失败，请重试".to_owned())?;
        xrz_model::write_private(&path, text.as_bytes())
            .map_err(|e| format!("写入配置失败：{}", crate::io_copy::reason(&e)))?;
        Ok((cfg, path))
    }
}

#[cfg(not(target_arch = "wasm32"))]
const NODE_LIBRARY_CHANGED: &str = "节点库已变化，请重试保存";

#[cfg(not(target_arch = "wasm32"))]
const SETTINGS_CHANGED_DURING_SAVE: &str = "保存设置失败：设置已变化，未设为当前，请重试";

#[cfg(not(target_arch = "wasm32"))]
const SETTINGS_PREPARE_RETRIES: usize = 3;

#[cfg(not(target_arch = "wasm32"))]
struct PendingNodeSave {
    counter: Rc<Cell<usize>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl PendingNodeSave {
    fn begin(counter: &Rc<Cell<usize>>) -> Self {
        counter.set(counter.get() + 1);
        Self {
            counter: counter.clone(),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for PendingNodeSave {
    fn drop(&mut self) {
        self.counter.set(self.counter.get().saturating_sub(1));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn prepare_nodes_write(
    path: &Path,
    nodes: Vec<Node>,
) -> Result<(Vec<Node>, PreparedWrite), String> {
    let bytes =
        serde_json::to_vec_pretty(&nodes).map_err(|_| "保存节点失败：序列化失败".to_owned())?;
    let write = PreparedWrite::new(path, &bytes)
        .map_err(|e| format!("保存节点失败：{}", crate::io_copy::reason(&e)))?;
    Ok((nodes, write))
}

#[cfg(not(target_arch = "wasm32"))]
fn prepare_settings_write(
    path: &Path,
    observed: Settings,
    mutate: impl FnOnce(&mut Settings),
) -> Result<(Settings, Settings, PreparedWrite), String> {
    let mut next = observed.clone();
    mutate(&mut next);
    let bytes =
        serde_json::to_vec_pretty(&next).map_err(|_| "保存设置失败：序列化失败".to_owned())?;
    let write = PreparedWrite::new(path, &bytes)
        .map_err(|e| format!("保存设置失败：{}", crate::io_copy::reason(&e)))?;
    Ok((observed, next, write))
}

pub fn data_dir() -> PathBuf {
    try_data_dir().unwrap_or_else(|reason| {
        eprintln!("{reason}");
        std::process::exit(1);
    })
}

pub fn try_data_dir() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("XUN_DESKTOP_DATA_DIR") {
        return Ok(PathBuf::from(dir));
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .map(|base| base.join("xun-desktop"))
            .ok_or_else(|| "无法定位数据目录（APPDATA 不可用）".to_owned())
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(|home| {
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("xun-desktop")
            })
            .ok_or_else(|| "无法定位数据目录（HOME 不可用）".to_owned())
    }
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
            .map(|base| base.join("xun-desktop"))
            .ok_or_else(|| "无法定位数据目录（XDG_DATA_HOME/HOME 不可用）".to_owned())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        Ok(PathBuf::from("data"))
    }
}

#[cfg(target_arch = "wasm32")]
const PREVIEW_REALITY_KEY: &str = "ADGUQsFFkQEMLnEeykWWFJ_Iwyk4zb3LSwCVrBIt1Hg";

#[cfg(target_arch = "wasm32")]
fn preview_nodes() -> Vec<Node> {
    let reality = |id: &str, name: &str, port: u16| Node {
        id: id.to_owned(),
        name: name.to_owned(),
        address: "127.0.0.1".to_owned(),
        port,
        uuid: "b831381d-6324-4d53-ad4f-8cda48b30811".to_owned(),
        flow: Flow::Vision,
        network: Network::Tcp,
        security: Security::Reality,
        reality: Some(RealitySettings {
            public_key: Some(PREVIEW_REALITY_KEY.to_owned()),
            short_id: Some("6ba85179".to_owned()),
            server_name: Some("www.microsoft.com".to_owned()),
            fingerprint: "chrome".to_owned(),
            spider_x: None,
            post_quantum: None,
            mldsa65_seed: None,
            mldsa65_verify: None,
        }),
        tls: None,
        transport: None,
        note: None,
    };
    vec![
        reality("preview-01", "本地快-01", 4431),
        reality("preview-02", "本地快-02", 4432),
        reality("preview-03", "本地慢-03", 4433),
        reality("preview-04", "死端口-04", 9),
    ]
}

#[cfg(target_arch = "wasm32")]
fn preview_settings() -> Settings {
    Settings {
        current_node: Some("preview-01".to_owned()),
        ..Settings::default()
    }
}

#[cfg(test)]
mod update_tests {
    use super::*;
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct EnvGuard {
        previous: Option<std::ffi::OsString>,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl EnvGuard {
        fn set(dir: &std::path::Path) -> Self {
            let _lock = ENV_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let previous = std::env::var_os("XUN_DESKTOP_DATA_DIR");
            unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", dir) };
            Self { previous, _lock }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => {
                    unsafe { std::env::set_var("XUN_DESKTOP_DATA_DIR", value) };
                }
                None => {
                    unsafe { std::env::remove_var("XUN_DESKTOP_DATA_DIR") };
                }
            }
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "xrz-data-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn switch_confirmation_preserves_preferences_changed_while_starting() {
        let dir = temp_dir("confirm-switch");
        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let data = DataStore::open_in(&dir);
            let original = data.settings();
            let staged =
                xrz_model::store::PreparedWrite::new(&data.store.settings_path(), b"{}").unwrap();
            let temporary = staged.path().to_owned();
            data.set_auto_connect(!original.auto_connect).unwrap();
            data.confirm_switch("target".into(), original, staged)
                .unwrap();
            let saved = data.store.load_settings();
            assert_eq!(saved.current_node.as_deref(), Some("target"));
            assert_eq!(saved, data.settings());
            assert!(!temporary.exists());
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn update_keeps_id_and_refuses_a_deleted_node() -> Result<(), String> {
        let dir = temp_dir("update");
        let node = Node {
            id: "node-1".to_owned(),
            name: "原名称".to_owned(),
            address: "127.0.0.1".to_owned(),
            port: 443,
            uuid: "b831381d-6324-4d53-ad4f-8cda48b30811".to_owned(),
            flow: xrz_share::Flow::None,
            network: xrz_share::Network::Tcp,
            security: xrz_share::Security::None,
            reality: None,
            tls: None,
            transport: None,
            note: None,
        };
        Store::new(&dir)
            .save_nodes(&[node])
            .map_err(|error| error.to_string())?;
        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let data = DataStore::open_in(&dir);
            let mut renamed = data.nodes()[0].clone();
            renamed.id = "foreign-id".into();
            renamed.name = "改名".into();
            data.update_node("node-1", renamed.clone()).unwrap();
            assert_eq!(data.nodes()[0].id, "node-1");
            assert_eq!(data.nodes()[0].name, "改名");
            data.set_current_node(Some("node-1".into())).unwrap();
            data.assemble_for_launch().unwrap();
            renamed.name = "复活".into();
            assert_eq!(
                data.update_node("missing-id", renamed).unwrap_err(),
                "节点已被删除，保存未生效"
            );
        });
        let stored = Store::new(&dir).load_nodes();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].name, "改名");
        let config = dir.join("config.json");
        assert!(config.is_file(), "应写入 config.json");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&config)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode & 0o600, 0o600, "config.json 应属主可读写");
            assert_eq!(mode & 0o077, 0, "config.json 不得向组/其他用户开放");
        }

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn try_data_dir_honors_the_override() {
        let dir = temp_dir("locate");
        let _guard = EnvGuard::set(&dir);
        assert_eq!(try_data_dir(), Ok(dir.clone()));
        assert_eq!(data_dir(), dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_the_current_node_waits_for_the_kernel_to_stop() {
        use crate::data::{DELETE_CURRENT_NODE_WHILE_RUNNING, deletion_blocked};

        assert_eq!(
            deletion_blocked(true, true),
            Some(DELETE_CURRENT_NODE_WHILE_RUNNING)
        );
        assert_eq!(
            deletion_blocked(true, false),
            None,
            "停止后可以删除当前节点"
        );
        assert_eq!(deletion_blocked(false, true), None, "其他节点不受影响");
        assert_eq!(deletion_blocked(false, false), None);
        assert!(
            DELETE_CURRENT_NODE_WHILE_RUNNING.contains("先停止内核")
                && DELETE_CURRENT_NODE_WHILE_RUNNING.contains("切换"),
            "原因必须给出可执行的下一步：{DELETE_CURRENT_NODE_WHILE_RUNNING}"
        );
    }

    #[test]
    fn deleting_a_non_current_node_succeeds_and_clears_nothing() {
        let dir = temp_dir("delete-other");
        let nodes = ["node-1", "node-2"].map(|id| Node {
            id: id.to_owned(),
            name: id.to_owned(),
            address: "127.0.0.1".to_owned(),
            port: 443,
            uuid: "b831381d-6324-4d53-ad4f-8cda48b30811".to_owned(),
            flow: xrz_share::Flow::None,
            network: xrz_share::Network::Tcp,
            security: xrz_share::Security::None,
            reality: None,
            tls: None,
            transport: None,
            note: None,
        });
        let store = Store::new(&dir);
        store.save_nodes(&nodes).expect("save nodes");
        let mut settings = store.load_settings();
        settings.current_node = Some("node-1".to_owned());
        store.save_settings(&settings).expect("save settings");
        let _guard = EnvGuard::set(&dir);

        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let data = DataStore::open();
            assert!(
                data.delete_node("node-1", true).is_err(),
                "运行中删当前节点必须失败"
            );
            assert_eq!(data.current_node().map(|n| n.id), Some("node-1".to_owned()));
            data.delete_node("node-2", true)
                .expect("其他节点运行中可删");
            assert_eq!(data.nodes().len(), 1);
            data.delete_node("node-1", false)
                .expect("停止后可删当前节点");
            assert_eq!(data.current_node(), None);
            assert!(data.nodes().is_empty());
        });

        let stored = Store::new(&dir).load_nodes();
        assert!(stored.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deletion_keeps_report_and_cleans_memory_after_persistence_failures() {
        for batch in [false, true] {
            for fail_prefs in [false, true] {
                let dir = temp_dir("delete-partial");
                let node = Node {
                    id: "node-1".to_owned(),
                    name: "node-1".to_owned(),
                    address: "127.0.0.1".to_owned(),
                    port: 443,
                    uuid: "b831381d-6324-4d53-ad4f-8cda48b30811".to_owned(),
                    flow: xrz_share::Flow::None,
                    network: xrz_share::Network::Tcp,
                    security: xrz_share::Security::None,
                    reality: None,
                    tls: None,
                    transport: None,
                    note: None,
                };
                let store = Store::new(&dir);
                store.save_nodes(&[node]).expect("save nodes");
                let mut settings = store.load_settings();
                settings.current_node = Some("node-1".to_owned());
                store.save_settings(&settings).expect("save settings");
                let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
                let _entered = runtime.enter();
                Owner::detached().run(|| {
                    let data = DataStore::open_in(&dir);
                    data.set_favorite("node-1", true).expect("favorite");
                    data.set_pinned("node-1", true).expect("pin");
                    std::fs::remove_file(dir.join("settings.json")).unwrap();
                    std::fs::create_dir(dir.join("settings.json")).unwrap();
                    if fail_prefs {
                        std::fs::remove_file(dir.join("node-prefs.json")).unwrap();
                        std::fs::create_dir(dir.join("node-prefs.json")).unwrap();
                    }
                    let error = if batch {
                        let report = data
                            .delete_nodes(&["node-1".to_owned()], false, &[])
                            .unwrap();
                        assert_eq!(report.deleted, vec!["node-1".to_owned()]);
                        report.pref_error.expect("partial failure")
                    } else {
                        data.delete_node("node-1", false)
                            .expect_err("partial failure")
                    };
                    assert!(error.contains("保存设置失败"));
                    assert_eq!(error.contains("保存节点偏好失败"), fail_prefs);
                    assert!(data.nodes().is_empty());
                    assert_eq!(data.settings().current_node, None);
                    assert!(!data.is_favorite("node-1"));
                    assert!(!data.is_pinned("node-1"));
                    assert!(store.load_nodes().is_empty());
                    if !fail_prefs {
                        assert_eq!(store.load_node_prefs(), NodePrefs::default());
                    }
                });
                std::fs::remove_dir_all(dir).unwrap();
            }
        }
    }

    #[test]
    fn batch_delete_keeps_protected_nodes_and_cleans_preferences() {
        let dir = temp_dir("batch-delete-prefs");
        let nodes = ["node-1", "node-2", "node-3"].map(|id| Node {
            id: id.to_owned(),
            name: id.to_owned(),
            address: "127.0.0.1".to_owned(),
            port: 443,
            uuid: "b831381d-6324-4d53-ad4f-8cda48b30811".to_owned(),
            flow: xrz_share::Flow::None,
            network: xrz_share::Network::Tcp,
            security: xrz_share::Security::None,
            reality: None,
            tls: None,
            transport: None,
            note: None,
        });
        let store = Store::new(&dir);
        store.save_nodes(&nodes).expect("save nodes");
        let mut settings = store.load_settings();
        settings.current_node = Some("node-2".to_owned());
        store.save_settings(&settings).expect("save settings");
        let _guard = EnvGuard::set(&dir);

        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let data = DataStore::open();
            data.set_favorite("node-1", true).expect("favorite 1");
            data.set_favorite("node-3", true).expect("favorite 3");
            data.set_pinned("node-2", true).expect("pin 2");
            data.set_pinned("node-3", true).expect("pin 3");
            assert_eq!(Store::new(&dir).load_nodes(), nodes);

            let ids = ["node-1", "node-2", "node-3"].map(str::to_owned);
            let report = data
                .delete_nodes(&ids, true, &["node-3".to_owned()])
                .expect("batch delete");
            assert_eq!(report.deleted, vec!["node-1".to_owned()]);
            assert_eq!(report.skipped.len(), 2);
            assert!(report.pref_error.is_none());
            assert!(!data.is_favorite("node-1"));
            assert!(data.is_pinned("node-2"));
            assert!(data.is_favorite("node-3"));
            assert!(data.is_pinned("node-3"));

            let report = data
                .delete_nodes(&["node-2".to_owned()], false, &[])
                .expect("delete stopped current");
            assert_eq!(report.deleted, vec!["node-2".to_owned()]);
            assert!(!data.is_pinned("node-2"));
            assert_eq!(data.current_node(), None);
            assert_eq!(data.nodes().len(), 1);
            assert!(data.is_favorite("node-3"));
        });

        let reloaded = Store::new(&dir);
        let expected = NodePrefs {
            favorites: ["node-3".to_owned()].into_iter().collect(),
            pinned: ["node-3".to_owned()].into_iter().collect(),
        };
        let loaded = reloaded.load_node_prefs();
        assert_eq!(loaded, expected);
        assert_eq!(reloaded.load_nodes().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(unix)]
    fn store_creates_a_private_tree_on_save() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_dir("private");
        let dir = root.join("nested").join("xun-desktop");
        let store = Store::new(&dir);
        store
            .save_settings(&Settings::default())
            .expect("保存应创建目录");
        for layer in [root.join("nested"), dir.clone()] {
            let mode = std::fs::metadata(&layer)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode & 0o700, 0o700, "{layer:?} 应属主可读写执行");
            assert_eq!(mode & 0o077, 0, "{layer:?} 不得向组/其他用户开放");
        }
        let file = std::fs::metadata(store.settings_path())
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(file & 0o600, 0o600, "settings.json 应属主可读写");
        assert_eq!(file & 0o077, 0, "settings.json 不得向组/其他用户开放");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn deleting_rule_referenced_nodes_is_blocked_with_rule_positions() {
        let dir = temp_dir("delete-rule-refs");
        let nodes = ["node-1", "node-2", "node-3"].map(|id| Node {
            id: id.to_owned(),
            name: id.to_owned(),
            address: "127.0.0.1".to_owned(),
            port: 443,
            uuid: "b831381d-6324-4d53-ad4f-8cda48b30811".to_owned(),
            flow: xrz_share::Flow::None,
            network: xrz_share::Network::Tcp,
            security: xrz_share::Security::None,
            reality: None,
            tls: None,
            transport: None,
            note: None,
        });
        let store = Store::new(&dir);
        store.save_nodes(&nodes).expect("save nodes");
        let mut settings = store.load_settings();
        let mut prefs = xrz_model::routing::RoutingPrefs::default();
        let mut disabled = prefs.rules[0].clone();
        disabled.id = "rule-disabled".to_owned();
        disabled.kind = xrz_model::routing::RuleKind::Domain;
        disabled.pattern = "full:disabled.example".to_owned();
        disabled.fixed_node_id = Some("node-1".to_owned());
        disabled.enabled = false;
        prefs.rules.push(disabled);
        let mut enabled = prefs.rules[0].clone();
        enabled.id = "rule-enabled".to_owned();
        enabled.kind = xrz_model::routing::RuleKind::Domain;
        enabled.pattern = "full:enabled.example".to_owned();
        enabled.fixed_node_id = Some("node-2".to_owned());
        prefs.rules.push(enabled);
        settings.routing = prefs;
        settings.current_node = None;
        store.save_settings(&settings).expect("save settings");
        let _guard = EnvGuard::set(&dir);
        let runtime = Box::leak(Box::new(nsh_core::element::reactive::Runtime::default()));
        let _entered = runtime.enter();
        Owner::detached().run(|| {
            let data = DataStore::open();
            let disabled_error = data.delete_node("node-1", false).unwrap_err();
            assert!(
                disabled_error.contains("第 2 条规则") && disabled_error.contains("固定出口"),
                "停用规则引用也应阻止删除并提示位置：{disabled_error}"
            );
            let enabled_error = data.delete_node("node-2", true).unwrap_err();
            assert!(
                enabled_error.contains("第 3 条规则") && enabled_error.contains("固定出口"),
                "无当前节点时也应检查规则引用：{enabled_error}"
            );
            let ids = ["node-1", "node-2", "node-3"].map(str::to_owned);
            let report = data.delete_nodes(&ids, false, &[]).expect("batch delete");
            assert_eq!(report.deleted, vec!["node-3".to_owned()]);
            assert_eq!(report.skipped.len(), 2);
            let skip = |id: &str| {
                report
                    .skipped
                    .iter()
                    .find(|skip| skip.id == id)
                    .map(|skip| skip.reason.clone())
                    .expect("skip reason")
            };
            assert!(skip("node-1").contains("第 2 条规则"));
            assert!(skip("node-2").contains("第 3 条规则"));
            assert_eq!(data.nodes().len(), 2);
        });
        assert_eq!(Store::new(&dir).load_nodes().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_arch = "wasm32"))]
    mod slow_save_tests {
        use super::super::*;
        use super::temp_dir;
        use std::cell::Cell;

        pub(super) fn test_node(id: &str, name: &str) -> Node {
            Node {
                id: id.to_owned(),
                name: name.to_owned(),
                address: "127.0.0.1".to_owned(),
                port: 443,
                uuid: "b831381d-6324-4d53-ad4f-8cda48b30811".to_owned(),
                flow: xrz_share::Flow::None,
                network: xrz_share::Network::Tcp,
                security: xrz_share::Security::None,
                reality: None,
                tls: None,
                transport: None,
                note: None,
            }
        }

        fn block_on<F: std::future::Future>(future: F) -> F::Output {
            tokio::runtime::Builder::new_current_thread()
                .build()
                .expect("tokio runtime")
                .block_on(future)
        }

        fn temp_files(dir: &Path) -> Vec<String> {
            std::fs::read_dir(dir)
                .expect("read dir")
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.ends_with(".tmp"))
                .collect()
        }

        fn with_save_store(tag: &str, run: impl FnOnce(DataStore, &Path)) {
            let dir = temp_dir(tag);
            {
                let runtime = nsh_core::element::reactive::Runtime::default();
                let _entered = runtime.enter();
                Owner::detached().run(|| {
                    let data = DataStore::open_in(&dir);
                    run(data.clone(), &dir);
                    assert!(!data.node_save_pending());
                    assert!(temp_files(&dir).is_empty());
                });
            }
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn recovery_blocks_all_settings_commits_but_can_still_add_a_node() {
            with_save_store("protect-settings", |initial, dir| {
                let path = initial.store.settings_path();
                std::fs::create_dir(&path).unwrap();
                let data = DataStore::open_in(dir);
                std::fs::remove_dir(&path).unwrap();
                let original = br#"{"auto_connect":true}"#;
                std::fs::write(&path, original).unwrap();
                assert!(data.set_auto_connect(false).is_err());
                assert!(data.save_proxy_marker(true, None).is_err());
                assert!(data.writable_settings_path().is_err());
                let staged = PreparedWrite::new(&path, b"{}").unwrap();
                assert!(
                    data.confirm_switch("b".into(), data.settings(), staged)
                        .is_err()
                );
                let warning =
                    block_on(data.save_node_changes(vec![test_node("a", "A")], vec![], || true))
                        .unwrap()
                        .expect("首次选择无法保存");
                assert!(warning.contains("修复"));
                assert_eq!(data.nodes().len(), 1);
                assert_eq!(std::fs::read(&path).unwrap(), original);
                let reopened = DataStore::open_in(dir);
                assert!(reopened.settings().auto_connect);
                reopened.set_auto_connect(false).unwrap();
            });
        }

        #[test]
        fn recovery_blocks_both_node_writers_without_blocking_other_files() {
            with_save_store("protect-nodes", |initial, dir| {
                let path = initial.store.nodes_path();
                std::fs::create_dir(&path).unwrap();
                let data = DataStore::open_in(dir);
                std::fs::remove_dir(&path).unwrap();
                std::fs::write(&path, b"[ ]").unwrap();
                assert!(data.add_nodes(vec![test_node("a", "A")]).is_err());
                assert!(
                    block_on(data.save_node_changes(vec![test_node("b", "B")], vec![], || true))
                        .is_err()
                );
                assert_eq!(std::fs::read(&path).unwrap(), b"[ ]");
                assert!(data.nodes().is_empty());
                data.set_auto_connect(true).unwrap();
            });
        }

        #[test]
        fn corrupt_node_prefs_survive_new_saves() {
            with_save_store("prefs-resave", |initial, dir| {
                assert!(initial.corrupt_fallbacks().is_empty());
                let path = initial.store.node_prefs_path();
                let original = br#"{"favorites":["old"],"#;
                std::fs::write(&path, original).unwrap();
                let data = DataStore::open_in(dir);
                assert_eq!(*data.node_prefs(), NodePrefs::default());
                let [event] = data.corrupt_fallbacks() else {
                    panic!("expected one fallback");
                };
                let backup = event.backup.as_ref().unwrap();
                assert_eq!(backup.parent(), Some(dir));
                let (title, detail) = crate::fallback_message(event);
                assert!(title.contains("收藏与置顶配置损坏"));
                assert!(detail.contains(backup.file_name().unwrap().to_str().unwrap()));
                data.set_favorite("a", true).unwrap();
                data.set_pinned("b", true).unwrap();
                assert_eq!(std::fs::read(backup).unwrap(), original.as_slice());
                let restored = DataStore::open_in(dir);
                assert!(restored.corrupt_fallbacks().is_empty());
                assert!(restored.is_favorite("a"));
                assert!(restored.is_pinned("b"));
            });
        }

        #[test]
        fn unreadable_node_prefs_block_all_writes_until_reopen() {
            with_save_store("prefs-protect", |initial, dir| {
                let path = initial.store.node_prefs_path();
                std::fs::create_dir(&path).unwrap();
                let data = DataStore::open_in(dir);
                assert!(path.is_dir());
                let [event] = data.corrupt_fallbacks() else {
                    panic!("expected one fallback");
                };
                let (title, detail) = crate::fallback_message(event);
                assert!(title.contains("收藏与置顶配置读取失败"));
                assert!(detail.contains("暂停保存"));
                assert!(!detail.contains("已备份"));
                std::fs::remove_dir(&path).unwrap();
                let original = br#"{"favorites":["a"]}"#;
                std::fs::write(&path, original).unwrap();
                assert!(
                    data.set_favorite("b", true)
                        .unwrap_err()
                        .contains("暂停保存")
                );
                assert!(data.set_pinned("b", true).unwrap_err().contains("暂停保存"));
                assert_eq!(*data.node_prefs(), NodePrefs::default());
                data.add_nodes(vec![test_node("a", "原节点")]).unwrap();
                data.node_prefs.set(Rc::new(NodePrefs {
                    favorites: HashSet::from(["a".to_owned()]),
                    ..NodePrefs::default()
                }));
                let report = data.delete_nodes(&["a".to_owned()], false, &[]).unwrap();
                assert_eq!(report.deleted, ["a"]);
                assert!(report.pref_error.unwrap().contains("暂停保存"));
                assert!(data.store.load_nodes().is_empty());
                assert_eq!(std::fs::read(&path).unwrap(), original.as_slice());
                let reopened = DataStore::open_in(dir);
                assert!(reopened.is_favorite("a"));
                reopened.set_pinned("b", true).unwrap();
                assert!(reopened.store.load_node_prefs().pinned.contains("b"));
            });
        }

        #[test]
        fn failed_switch_choice_survives_failed_retry_until_any_settings_save() {
            with_save_store("unsaved-choice", |data, _| {
                data.add_nodes(vec![test_node("a", "原节点"), test_node("b", "新节点")])
                    .unwrap();
                let path = data.store.settings_path();
                let original = data.settings();
                let staged = PreparedWrite::new(&path, b"{}").unwrap();
                std::fs::create_dir(&path).unwrap();
                assert!(data.confirm_switch("b".into(), original, staged).is_err());
                let flow = crate::switch::SwitchFlow::new();
                let session = crate::session::KernelSession::start();
                let toasts = crate::ui::Toasts::new();
                flow.retry_choice(&data, &session, &toasts, "b");
                assert_eq!(data.unsaved_choice().as_deref(), Some("b"));
                std::fs::remove_dir(&path).unwrap();
                flow.retry_choice(&data, &session, &toasts, "a");
                assert!(!path.exists());
                data.set_auto_connect(true).unwrap();
                assert_eq!(data.unsaved_choice(), None);
                assert_eq!(
                    data.store.load_settings().current_node.as_deref(),
                    Some("b")
                );
                data.set_current_node(Some("a".into())).unwrap();
                flow.retry_choice(&data, &session, &toasts, "b");
                assert_eq!(
                    data.store.load_settings().current_node.as_deref(),
                    Some("a")
                );
            });
        }

        #[test]
        fn save_node_changes_persists_first_node_and_selection() {
            with_save_store("slow-first", |data, dir| {
                let node = test_node("node-1", "首个");
                let result = block_on(data.save_node_changes(vec![node.clone()], vec![], || true));
                assert_eq!(result, Ok(None));
                assert_eq!(*data.nodes(), vec![node.clone()]);
                assert_eq!(data.settings().current_node.as_deref(), Some("node-1"));
                let store = Store::new(dir);
                assert_eq!(store.load_nodes(), vec![node]);
                assert_eq!(store.load_settings(), data.settings());
            });
        }

        #[test]
        fn save_node_changes_updates_existing_node_without_losing_id() {
            with_save_store("slow-update", |data, dir| {
                let original = test_node("node-1", "原名称");
                data.add_nodes(vec![original.clone()]).unwrap();
                let mut updated = original;
                updated.name = "新名称".to_owned();
                let result =
                    block_on(data.save_node_changes(vec![], vec![updated.clone()], || true));
                assert_eq!(result, Ok(None));
                assert_eq!(data.nodes()[0].id, "node-1");
                assert_eq!(data.nodes()[0].name, "新名称");
                assert_eq!(Store::new(dir).load_nodes(), vec![updated]);
            });
        }

        #[test]
        fn save_node_changes_skips_commit_when_draft_became_invalid() {
            with_save_store("slow-invalid", |data, dir| {
                let node = test_node("node-1", "草稿");
                let result = block_on(data.save_node_changes(vec![node], vec![], || false));
                assert_eq!(result, Ok(None));
                assert!(data.nodes().is_empty());
                assert_eq!(data.settings().current_node, None);
                assert!(!dir.join("nodes.json").exists());
                assert!(!dir.join("settings.json").exists());
            });
        }

        #[test]
        fn save_node_changes_preserves_concurrent_library_and_prompts_retry() {
            with_save_store("slow-conflict", |data, dir| {
                let writer = data.clone();
                let concurrent = test_node("node-other", "并发");
                let triggered = Cell::new(false);
                let node = test_node("node-1", "旧草稿");
                let result = block_on(data.save_node_changes(vec![node], vec![], || {
                    if !triggered.replace(true) {
                        writer.add_nodes(vec![concurrent.clone()]).unwrap();
                    }
                    true
                }));
                let error = result.expect_err("节点库冲突必须失败");
                assert!(error.contains("重试"), "应提示重试：{error}");
                assert_eq!(*data.nodes(), vec![concurrent.clone()]);
                assert_eq!(data.settings().current_node, None);
                assert_eq!(Store::new(dir).load_nodes(), vec![concurrent]);
            });
        }

        #[test]
        fn save_node_changes_reprepares_selection_after_preference_change() {
            with_save_store("slow-settings-change", |data, dir| {
                data.set_auto_connect(false).unwrap();
                let writer = data.clone();
                let calls = Cell::new(0);
                let node = test_node("node-1", "首选");
                let result = block_on(data.save_node_changes(vec![node.clone()], vec![], || {
                    let count = calls.get() + 1;
                    calls.set(count);
                    if count == 2 {
                        writer.set_auto_connect(true).unwrap();
                    }
                    true
                }));
                assert_eq!(result, Ok(None));
                let saved = Store::new(dir).load_settings();
                assert_eq!(saved.current_node.as_deref(), Some("node-1"));
                assert!(saved.auto_connect);
                assert_eq!(saved, data.settings());
                assert_eq!(Store::new(dir).load_nodes(), vec![node]);
            });
        }

        #[test]
        fn save_node_changes_safely_reports_unstable_settings_after_nodes_commit() {
            with_save_store("slow-settings-churn", |data, dir| {
                data.set_auto_connect(false).unwrap();
                let writer = data.clone();
                let flips = Cell::new(false);
                let node = test_node("node-1", "首选");
                let result = block_on(data.save_node_changes(vec![node.clone()], vec![], || {
                    let next = !flips.get();
                    flips.set(next);
                    writer.set_auto_connect(next).unwrap();
                    true
                }));
                let error = result
                    .expect("节点已保存，设置问题应在 Ok 内分报")
                    .expect("设置持续变化应报告首选失败");
                assert!(
                    error.contains("设置已变化") && error.contains("重试"),
                    "{error}"
                );
                assert_eq!(*data.nodes(), vec![node.clone()]);
                assert_eq!(data.settings().current_node, None);
                assert!(!data.settings().auto_connect);
                assert_eq!(Store::new(dir).load_nodes(), vec![node]);
            });
        }

        #[test]
        fn save_node_changes_reports_selection_failure_after_nodes_commit() {
            with_save_store("slow-partial", |data, dir| {
                std::fs::create_dir(dir.join("settings.json")).unwrap();
                let node = test_node("node-1", "部分成功");
                let result = block_on(data.save_node_changes(vec![node.clone()], vec![], || true));
                let error = result
                    .expect("节点保存成功应在 Ok 内分报设置失败")
                    .expect("设置提交失败应报告");
                assert!(error.contains("保存设置失败"), "{error}");
                assert_eq!(*data.nodes(), vec![node.clone()]);
                assert_eq!(data.settings().current_node, None);
                assert_eq!(Store::new(dir).load_nodes(), vec![node]);
            });
        }

        #[test]
        fn save_node_changes_keeps_state_untouched_when_nodes_commit_fails() {
            with_save_store("slow-nodes-fail", |data, dir| {
                std::fs::create_dir(dir.join("nodes.json")).unwrap();
                let node = test_node("node-1", "失败");
                let result = block_on(data.save_node_changes(vec![node], vec![], || true));
                let error = result.expect_err("节点提交失败必须报错");
                assert!(error.contains("保存节点失败"), "{error}");
                assert!(data.nodes().is_empty());
                assert_eq!(data.settings().current_node, None);
            });
        }

        #[test]
        fn pending_node_save_guard_restores_on_drop() {
            let counter = Rc::new(Cell::new(0));
            {
                let first = PendingNodeSave::begin(&counter);
                let second = PendingNodeSave::begin(&counter);
                assert_eq!(counter.get(), 2);
                drop(second);
                assert_eq!(counter.get(), 1);
                drop(first);
            }
            assert_eq!(counter.get(), 0);
        }

        #[test]
        fn missing_updated_node_id_is_rejected_without_changes() {
            with_save_store("missing-update", |data, dir| {
                let original = test_node("node-1", "原节点");
                data.add_nodes(vec![original.clone()]).unwrap();
                let missing = test_node("missing", "已删除");
                assert_eq!(
                    data.apply_node_changes(vec![], vec![missing.clone()])
                        .unwrap_err(),
                    "节点已被删除，保存未生效"
                );
                let result = block_on(data.save_node_changes(vec![], vec![missing], || true));
                assert_eq!(result.unwrap_err(), "节点已被删除，保存未生效");
                assert_eq!(*data.nodes(), vec![original.clone()]);
                assert_eq!(Store::new(dir).load_nodes(), vec![original]);
            });
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    mod console_view_tests {
        use super::super::*;
        use super::{EnvGuard, temp_dir};
        use crate::ui::{Toasts, default_button};
        use nsh_engine::{EngineConfig, Root};
        use nsh_testing::Headless;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};

        fn view_body(data: DataStore, toasts: Toasts) -> impl IntoElement {
            let label = data.clone();
            let advanced = data.clone();
            let advanced_toasts = toasts.clone();
            let default = data.clone();
            let default_toasts = toasts.clone();
            let auto = data.clone();
            let toggles = data.clone();
            let notify = toasts.clone();
            view()
                .flex_col()
                .child(text(move || {
                    format!(
                        "view={:?} saved={:?} pending={} auto={}",
                        label.console_view(),
                        label.settings().console_view,
                        label.preference_save_pending(),
                        label.settings().auto_connect,
                    )
                }))
                .child(default_button(
                    "高级视图",
                    || true,
                    move || {
                        advanced.request_console_view(ConsoleView::Advanced, &advanced_toasts);
                    },
                ))
                .child(default_button(
                    "默认视图",
                    || true,
                    move || {
                        default.request_console_view(ConsoleView::Default, &default_toasts);
                    },
                ))
                .child(default_button(
                    "合并偏好",
                    || true,
                    move || {
                        toggles.request_preference(Preference::Accent("honey".into()), &notify);
                        toggles.request_preference(Preference::Probe(ProbeMode::Quick), &notify);
                        toggles.request_preference(Preference::Accent("graphite".into()), &notify);
                    },
                ))
                .child(default_button(
                    "开启自动连接",
                    || true,
                    move || {
                        auto.set_auto_connect(true).expect("保存自动连接");
                    },
                ))
                .child(toasts.mount())
        }

        #[component]
        fn ConsoleViewFixture() -> impl IntoElement {
            let data = DataStore::open();
            let toasts = Toasts::new();
            view_body(data, toasts)
        }

        #[component]
        fn UnsavedChoiceFixture() -> impl IntoElement {
            let data = DataStore::open();
            let path = data.store.settings_path();
            let staged = PreparedWrite::new(&path, b"{}").unwrap();
            std::fs::create_dir(path).unwrap();
            assert!(
                data.confirm_switch("b".into(), data.settings(), staged)
                    .is_err()
            );
            view()
                .flex_col()
                .child(view_body(data.clone(), Toasts::new()))
                .child(text(move || {
                    format!("unsaved={}", data.unsaved_choice().is_some())
                }))
        }

        #[test]
        fn console_view_only_clears_unsaved_choice_after_commit() {
            let dir = temp_dir("view-choice");
            let _guard = EnvGuard::set(&dir);
            let store = Store::new(&dir);
            store
                .save_nodes(&[super::slow_save_tests::test_node("b", "新节点")])
                .unwrap();
            let mut app =
                Headless::start(EngineConfig::new(Root::of::<UnsavedChoiceFixture>())).unwrap();
            let wait = Duration::from_secs(10);
            app.wait_for_within("text:unsaved=true", wait).unwrap();
            app.press("text:高级视图").unwrap();
            app.wait_for_within(&format!("text:{CONSOLE_VIEW_SAVE_FAILED_TITLE}"), wait)
                .unwrap();
            assert!(app.shows("unsaved=true"));
            std::fs::remove_dir(store.settings_path()).unwrap();
            app.press("text:高级视图").unwrap();
            app.wait_for_within("text:unsaved=false", wait).unwrap();
            assert_eq!(store.load_settings().current_node.as_deref(), Some("b"));
            drop(app);
            std::fs::remove_dir_all(dir).unwrap();
        }

        #[component]
        fn GatedConsoleViewFixture() -> impl IntoElement {
            let data = DataStore::open();
            let toasts = Toasts::new();
            let dir = data.dir();
            let calls = Arc::new(AtomicUsize::new(0));
            data.set_console_view_prepare_hook(Some(Arc::new(move || {
                let call = calls.fetch_add(1, Ordering::SeqCst) + 1;
                let _ = std::fs::write(dir.join("prepare-count"), call.to_string());
                if call == 1 {
                    let _ = std::fs::write(dir.join("prepare-entered"), b"1");
                    let deadline = Instant::now() + Duration::from_secs(10);
                    while !dir.join("prepare-release").exists() && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            })));
            let flow = crate::exit::ExitFlow::new();
            let session = crate::session::KernelSession::start();
            let proxy = crate::proxy::ProxyService::with_backend(
                &data,
                Arc::new(xrz_sysproxy::platform_backend()),
            );
            view()
                .flex_col()
                .child(view_body(data.clone(), toasts))
                .child(default_button(
                    "尝试退出",
                    || true,
                    move || {
                        flow.begin(&session, &proxy, &data);
                        assert!(!session.is_exiting() && !flow.is_open());
                    },
                ))
        }

        fn start_gated(dir: &Path) -> Headless {
            let mut app = Headless::start(EngineConfig::new(Root::of::<GatedConsoleViewFixture>()))
                .expect("headless 启动");
            app.wait_for_within(
                "text:/view=Default saved=Default pending=false auto=false/",
                Duration::from_secs(10),
            )
            .expect("首帧");
            assert!(dir.is_dir());
            app
        }

        fn wait_for_path(app: &mut Headless, path: &Path) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !path.exists() {
                assert!(Instant::now() < deadline, "等待超时：{path:?}");
                app.wait(Duration::from_millis(20)).expect("推进界面");
            }
        }

        fn release(dir: &Path) {
            std::fs::write(dir.join("prepare-release"), b"1").expect("放行准备任务");
        }

        fn tmp_files(dir: &Path) -> usize {
            std::fs::read_dir(dir)
                .expect("读取目录")
                .filter_map(Result::ok)
                .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "tmp"))
                .count()
        }

        fn wait_without_tmp(app: &mut Headless, dir: &Path) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while tmp_files(dir) != 0 {
                assert!(Instant::now() < deadline, "临时文件未清理");
                app.wait(Duration::from_millis(20)).expect("推进界面");
            }
        }

        fn prepare_count(dir: &Path) -> String {
            std::fs::read_to_string(dir.join("prepare-count")).expect("读取准备次数")
        }

        #[test]
        fn pending_preferences_defer_exit_before_cleanup() {
            let dir = temp_dir("preferences-exit");
            let _guard = EnvGuard::set(&dir);
            let mut app = start_gated(&dir);
            app.answer_dialogs_myself();
            app.press("text:合并偏好").unwrap();
            wait_for_path(&mut app, &dir.join("prepare-entered"));
            app.press("text:尝试退出").unwrap();
            assert!(
                app.pending_dialog()
                    .unwrap()
                    .title
                    .as_deref()
                    .unwrap()
                    .contains("偏好正在保存")
            );
            app.answer_dialog(nsh_testing::DialogAnswer::Press("知道了".into()))
                .unwrap();
            assert!(!app.quit());
            release(&dir);
            app.wait_for_within("text:/pending=false/", Duration::from_secs(10))
                .unwrap();
            assert_eq!(
                Store::new(&dir).load_settings().probe.mode,
                ProbeMode::Quick
            );
            drop(app);
            std::fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn preference_changes_coalesce_while_a_write_is_blocked() {
            let dir = temp_dir("preferences-merge");
            let _guard = EnvGuard::set(&dir);
            let mut app = start_gated(&dir);
            app.press("text:高级视图").unwrap();
            wait_for_path(&mut app, &dir.join("prepare-entered"));
            app.press("text:合并偏好").unwrap();
            app.press("text:开启自动连接").unwrap();
            assert!(app.shows("view=Advanced saved=Default pending=true auto=true"));
            release(&dir);
            app.wait_for_within(
                "text:/view=Advanced saved=Advanced pending=false auto=true/",
                Duration::from_secs(10),
            )
            .unwrap();
            let saved = Store::new(&dir).load_settings();
            assert_eq!(saved.accent, "graphite");
            assert_eq!(saved.probe.mode, ProbeMode::Quick);
            assert_eq!(saved.console_view, ConsoleView::Advanced);
            assert!(saved.auto_connect);
            assert_eq!(prepare_count(&dir), "2");
            drop(app);
            std::fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn recovery_blocks_background_preference_commit() {
            let dir = temp_dir("preferences-protected");
            let _guard = EnvGuard::set(&dir);
            let path = dir.join("settings.json");
            std::fs::create_dir(&path).unwrap();
            let mut app =
                Headless::start(EngineConfig::new(Root::of::<ConsoleViewFixture>())).unwrap();
            app.wait_for("text:合并偏好").unwrap();
            std::fs::remove_dir(&path).unwrap();
            std::fs::write(&path, b"{ }").unwrap();
            app.press("text:合并偏好").unwrap();
            app.wait_for("text:设置保存失败").unwrap();
            assert_eq!(std::fs::read(path).unwrap(), b"{ }");
            assert_eq!(tmp_files(&dir), 0);
            drop(app);
            std::fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn console_view_save_merges_concurrent_settings_change() {
            let dir = temp_dir("view-merge");
            let _guard = EnvGuard::set(&dir);
            let mut app = start_gated(&dir);
            app.press("text:高级视图").expect("选择高级视图");
            wait_for_path(&mut app, &dir.join("prepare-entered"));
            app.press("text:开启自动连接").expect("并发修改其他设置");
            app.wait_for_within(
                "text:/view=Advanced saved=Default pending=true auto=true/",
                Duration::from_secs(5),
            )
            .expect("视图写入仍在等待，自动连接已保存");
            assert!(Store::new(&dir).load_settings().auto_connect);
            release(&dir);
            app.wait_for_within(
                "text:/view=Advanced saved=Advanced pending=false auto=true/",
                Duration::from_secs(10),
            )
            .expect("合并保存完成");
            assert_eq!(prepare_count(&dir), "2");
            let saved = Store::new(&dir).load_settings();
            assert_eq!(saved.console_view, ConsoleView::Advanced);
            assert!(saved.auto_connect);
            drop(app);
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn console_view_reverse_to_saved_discards_stale_result() {
            let dir = temp_dir("view-reverse");
            let _guard = EnvGuard::set(&dir);
            let mut app = start_gated(&dir);
            app.press("text:高级视图").expect("选择高级视图");
            wait_for_path(&mut app, &dir.join("prepare-entered"));
            app.press("text:默认视图").expect("反向选择已保存值");
            assert!(app.shows("view=Default saved=Default pending=false auto=false"));
            release(&dir);
            wait_without_tmp(&mut app, &dir);
            assert_eq!(
                Store::new(&dir).load_settings().console_view,
                ConsoleView::Default
            );
            assert!(!dir.join("settings.json").exists());
            assert!(!app.shows(CONSOLE_VIEW_SAVE_FAILED_TITLE));
            app.press("text:高级视图").expect("取消后可再次保存");
            app.wait_for_within(
                "text:/view=Advanced saved=Advanced pending=false auto=false/",
                Duration::from_secs(10),
            )
            .expect("后续保存成功");
            assert_eq!(
                Store::new(&dir).load_settings().console_view,
                ConsoleView::Advanced
            );
            drop(app);
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn console_view_aba_reprepares_latest_choice() {
            let dir = temp_dir("view-aba");
            let _guard = EnvGuard::set(&dir);
            let mut app = start_gated(&dir);
            app.press("text:高级视图").expect("选择高级视图");
            wait_for_path(&mut app, &dir.join("prepare-entered"));
            app.press("text:默认视图").expect("切回默认");
            app.press("text:高级视图").expect("再次切到高级");
            assert!(app.shows("view=Advanced saved=Default pending=true auto=false"));
            release(&dir);
            app.wait_for_within(
                "text:/view=Advanced saved=Advanced pending=false auto=false/",
                Duration::from_secs(10),
            )
            .expect("最新选择保存完成");
            assert_eq!(prepare_count(&dir), "2");
            assert_eq!(
                Store::new(&dir).load_settings().console_view,
                ConsoleView::Advanced
            );
            drop(app);
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn console_view_failure_reverts_to_saved_value() {
            let dir = temp_dir("view-fail");
            let _guard = EnvGuard::set(&dir);
            let mut app = Headless::start(EngineConfig::new(Root::of::<ConsoleViewFixture>()))
                .expect("headless 启动");
            app.wait_for_within(
                "text:/view=Default saved=Default pending=false auto=false/",
                Duration::from_secs(10),
            )
            .expect("首帧");
            std::fs::create_dir(dir.join("settings.json")).expect("阻塞设置文件");
            app.press("text:高级视图").expect("选择高级视图");
            app.wait_for_within(
                &format!("text:{CONSOLE_VIEW_SAVE_FAILED_TITLE}"),
                Duration::from_secs(10),
            )
            .expect("失败提示");
            app.wait_for_within(
                "text:/view=Default saved=Default pending=false auto=false/",
                Duration::from_secs(10),
            )
            .expect("回到已保存值");
            assert!(!app.shows("view=Advanced"));
            assert_eq!(tmp_files(&dir), 0);
            assert!(dir.join("settings.json").is_dir());
            drop(app);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
