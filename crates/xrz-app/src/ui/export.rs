use std::path::{Path, PathBuf};

use nsh_core::prelude::*;

use crate::ui::Toasts;

pub(crate) async fn save_private(
    toasts: &Toasts,
    dialog: FileDialog,
    contents: Vec<u8>,
    failure_title: &'static str,
    success_title: impl FnOnce(&Path) -> String,
) {
    match dialog.save_file().await {
        Ok(Some(path)) => match write_private(path.clone(), contents).await {
            Ok(()) => toasts.info(success_title(&path)),
            Err(error) => toasts.failure(failure_title, error),
        },
        Ok(None) => {}
        Err(error) => toasts.failure(failure_title, error),
    }
}

#[cfg(not(target_arch = "wasm32"))]
async fn write_private(path: PathBuf, contents: Vec<u8>) -> Result<(), String> {
    blocking(move || xrz_model::write_private(&path, &contents).map_err(|error| error.to_string()))
        .await
        .unwrap_or_else(|_| Err("写入文件的任务未完成".to_owned()))
}

#[cfg(target_arch = "wasm32")]
async fn write_private(path: PathBuf, contents: Vec<u8>) -> Result<(), String> {
    xrz_model::write_private(&path, &contents).map_err(|error| error.to_string())
}
