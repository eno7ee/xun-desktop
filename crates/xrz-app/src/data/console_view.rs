use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use nsh_core::prelude::*;
use xrz_model::{ConsoleView, Settings};

use super::{CONSOLE_VIEW_SAVE_FAILED_TITLE, SETTINGS_PREPARE_RETRIES, prepare_settings_write};
use crate::ui::Toasts;

const SETTINGS_CHANGED_DURING_SAVE: &str = "保存设置失败：设置已变化，未保存，请重试";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ViewRequest {
    generation: u64,
    view: ConsoleView,
}

#[cfg(test)]
pub(super) type PrepareHook = std::sync::Arc<dyn Fn() + Send + Sync>;

#[cfg(test)]
type PrepareHookSlot = Rc<std::cell::RefCell<Option<PrepareHook>>>;

#[derive(Clone)]
pub(super) struct ConsoleViewSave {
    settings_path: PathBuf,
    settings: Signal<Settings>,
    unsaved_choice: Signal<Option<String>>,
    pending: Signal<Option<ViewRequest>>,
    in_flight: Rc<Cell<bool>>,
    next_generation: Rc<Cell<u64>>,
    owner: Owner,
    #[cfg(test)]
    prepare_hook: PrepareHookSlot,
}

impl ConsoleViewSave {
    pub(super) fn new(
        settings_path: PathBuf,
        settings: Signal<Settings>,
        unsaved_choice: Signal<Option<String>>,
        owner: Owner,
    ) -> Self {
        Self {
            settings_path,
            settings,
            unsaved_choice,
            pending: signal(None),
            in_flight: Rc::new(Cell::new(false)),
            next_generation: Rc::new(Cell::new(0)),
            owner,
            #[cfg(test)]
            prepare_hook: Rc::new(std::cell::RefCell::new(None)),
        }
    }

    pub(super) fn view(&self) -> ConsoleView {
        self.pending
            .get()
            .map(|request| request.view)
            .unwrap_or_else(|| self.settings.get().console_view)
    }

    pub(super) fn pending(&self) -> bool {
        self.pending
            .get()
            .is_some_and(|request| request.view != self.settings.get().console_view)
    }

    pub(super) fn request(&self, view: ConsoleView, toasts: &Toasts) {
        let generation = self.next_generation.get().wrapping_add(1);
        self.next_generation.set(generation);
        if view == self.settings.get().console_view {
            self.pending.set(None);
            return;
        }
        self.pending.set(Some(ViewRequest { generation, view }));
        if self.in_flight.replace(true) {
            return;
        }
        let save = self.clone();
        let toasts = toasts.clone();
        self.owner.run(|| {
            spawn(async move {
                save.drive(toasts).await;
            });
        });
    }

    async fn drive(&self, toasts: Toasts) {
        while let Some(request) = self.pending.get() {
            let outcome = self.save(request).await;
            if self.pending.get() != Some(request) {
                continue;
            }
            self.pending.set(None);
            if let Err(message) = outcome {
                toasts.failure(CONSOLE_VIEW_SAVE_FAILED_TITLE, message);
            }
        }
        self.in_flight.set(false);
    }

    async fn save(&self, request: ViewRequest) -> Result<(), String> {
        for _ in 0..SETTINGS_PREPARE_RETRIES {
            if self.pending.get() != Some(request) {
                return Ok(());
            }
            let observed = self.settings.get();
            if observed.console_view == request.view {
                return Ok(());
            }
            let path = self.settings_path.clone();
            let view = request.view;
            #[cfg(test)]
            let hook = self.prepare_hook.borrow().clone();
            let prepared = blocking(move || {
                let result = prepare_settings_write(&path, observed, |settings| {
                    settings.console_view = view;
                });
                #[cfg(test)]
                if let Some(hook) = hook {
                    hook();
                }
                result
            })
            .await
            .unwrap_or_else(|_| Err("保存设置失败：后台任务未完成".to_owned()));
            if self.pending.get() != Some(request) {
                return Ok(());
            }
            let (observed, next, write) = prepared?;
            if self.settings.get() != observed {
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
