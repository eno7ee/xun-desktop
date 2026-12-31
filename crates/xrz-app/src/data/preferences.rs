use std::cell::Cell;
use std::rc::Rc;

use nsh_core::prelude::*;
use xrz_model::{Settings, Store, store::ConfigFile};

use super::{
    CONSOLE_VIEW_SAVE_FAILED_TITLE, DisplayPreferences, Preference, SETTINGS_PREPARE_RETRIES,
    prepare_settings_write,
};
use crate::ui::Toasts;

const SETTINGS_CHANGED_DURING_SAVE: &str = "保存设置失败：设置已变化，未保存，请重试";

#[cfg(test)]
pub(super) type PrepareHook = std::sync::Arc<dyn Fn() + Send + Sync>;

#[cfg(test)]
type PrepareHookSlot = Rc<std::cell::RefCell<Option<PrepareHook>>>;

#[derive(Clone)]
pub(super) struct PreferenceSave {
    store: Store,
    settings: Signal<Settings>,
    unsaved_choice: Signal<Option<String>>,
    pending: Signal<Vec<Preference>>,
    notify: Stored<Option<Toasts>>,
    in_flight: Rc<Cell<bool>>,
    next_generation: Rc<Cell<u64>>,
    owner: Owner,
    #[cfg(test)]
    prepare_hook: PrepareHookSlot,
}

impl PreferenceSave {
    pub(super) fn new(
        store: Store,
        settings: Signal<Settings>,
        unsaved_choice: Signal<Option<String>>,
        owner: Owner,
    ) -> Self {
        Self {
            store,
            settings,
            unsaved_choice,
            pending: signal(Vec::new()),
            notify: stored(None),
            in_flight: Rc::new(Cell::new(false)),
            next_generation: Rc::new(Cell::new(0)),
            owner,
            #[cfg(test)]
            prepare_hook: Rc::new(std::cell::RefCell::new(None)),
        }
    }

    pub(super) fn overlay(&self, mut prefs: DisplayPreferences) -> DisplayPreferences {
        self.pending.with(|changes| {
            for change in changes {
                change.apply(&mut prefs);
            }
        });
        prefs
    }

    pub(super) fn pending(&self) -> bool {
        self.pending.with(|changes| !changes.is_empty())
    }

    pub(super) fn request(&self, change: Preference, toasts: &Toasts) {
        let generation = self.next_generation.get().wrapping_add(1);
        self.next_generation.set(generation);
        let mut changes = self.pending.get_untracked();
        changes.retain(|old| std::mem::discriminant(old) != std::mem::discriminant(&change));
        let saved = self
            .settings
            .with_untracked(DisplayPreferences::from_settings);
        let mut next = saved.clone();
        change.apply(&mut next);
        if saved != next {
            changes.push(change);
        }
        self.pending.set(changes);
        if !self.pending() {
            self.notify.replace(None);
            return;
        }
        self.notify.replace(Some(toasts.clone()));
        if self.in_flight.replace(true) {
            return;
        }
        let save = self.clone();
        self.owner.run(|| {
            spawn(async move {
                save.drive().await;
            });
        });
    }

    async fn drive(&self) {
        while self.pending() {
            let generation = self.next_generation.get();
            let changes = self.pending.get();
            let outcome = self.save(generation, &changes).await;
            if self.next_generation.get() != generation {
                continue;
            }
            let notify = self.notify.replace(None);
            self.pending.set(Vec::new());
            if let (Err(message), Some(toasts)) = (outcome, notify) {
                let title = match changes.as_slice() {
                    [Preference::View(_)] => CONSOLE_VIEW_SAVE_FAILED_TITLE,
                    [Preference::Probe(_)] => "保存探测档位失败",
                    [Preference::Appearance(_)] => "外观模式保存失败",
                    [Preference::Fonts(_)] => "字体方案保存失败",
                    [Preference::UpdateChannel(_)] => "渠道未保存",
                    _ => "设置保存失败",
                };
                let fields = changes
                    .iter()
                    .map(|change| match change {
                        Preference::View(_) => "控制台视图",
                        Preference::AutoConnect(_) => "自动连接",
                        Preference::BackgroundAlerts(_) => "后台异常通知",
                        #[cfg(any(target_os = "windows", target_os = "macos"))]
                        Preference::StartMinimized(_) => "启动方式",
                        Preference::CloseToTray(_) => "关闭主窗口",
                        Preference::Appearance(_) => "外观模式",
                        Preference::Accent(_) => "主题色",
                        Preference::Probe(_) => "探测档位",
                        Preference::Fonts(_) => "字体方案",
                        Preference::UpdateChannel(_) => "更新渠道",
                    })
                    .collect::<Vec<_>>()
                    .join("、");
                toasts.failure(title, format!("{fields}未保存。{message}"));
            }
        }
        self.in_flight.set(false);
    }

    async fn save(&self, generation: u64, changes: &[Preference]) -> Result<(), String> {
        let path = self
            .store
            .writable_path(ConfigFile::Settings)
            .map_err(|e| e.to_string())?;
        for _ in 0..SETTINGS_PREPARE_RETRIES {
            if self.next_generation.get() != generation {
                return Ok(());
            }
            let observed = self.settings.get();
            let path = path.clone();
            let changes = changes.to_vec();
            #[cfg(test)]
            let hook = self.prepare_hook.borrow().clone();
            let prepared = blocking(move || {
                let result = prepare_settings_write(&path, observed, |settings| {
                    DisplayPreferences::update(settings, &changes);
                });
                #[cfg(test)]
                if let Some(hook) = hook {
                    hook();
                }
                result
            })
            .await
            .unwrap_or_else(|_| Err("保存设置失败：后台任务未完成".to_owned()));
            if self.next_generation.get() != generation {
                return Ok(());
            }
            let (observed, next, write) = prepared?;
            if self.settings.with(|saved| *saved != observed) {
                continue;
            }
            write
                .commit()
                .map_err(|error| format!("保存设置失败：{}", crate::io_copy::reason(&error)))?;
            self.unsaved_choice.set(None);
            self.settings.set(next);
            return Ok(());
        }
        Err(SETTINGS_CHANGED_DURING_SAVE.to_owned())
    }

    #[cfg(test)]
    pub(super) fn set_prepare_hook(&self, hook: Option<PrepareHook>) {
        *self.prepare_hook.borrow_mut() = hook;
    }
}
