use nsh_core::prelude::*;
#[cfg(not(target_arch = "wasm32"))]
use xrz_core::{TempConfig, locate_kernel, validate_config};
#[cfg(not(target_arch = "wasm32"))]
use xrz_model::Node;

use super::{LinkState, VALIDATE_PENDING};
use crate::data::DataStore;

#[derive(Clone, Copy)]
pub(super) struct Validation(Signal<Run>);

#[derive(Clone, Default, PartialEq)]
struct Run {
    generation: u64,
    status: Status,
}

#[derive(Clone, Default, PartialEq)]
enum Status {
    #[default]
    Idle,
    Pending,
    Finished(String),
}

impl Run {
    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.status = Status::Idle;
    }

    fn begin(&mut self) -> Option<u64> {
        if self.status == Status::Pending {
            return None;
        }
        self.invalidate();
        self.status = Status::Pending;
        Some(self.generation)
    }

    fn finish(&mut self, generation: u64, message: String) {
        if self.generation == generation && self.status == Status::Pending {
            self.status = Status::Finished(message);
        }
    }
}

impl Validation {
    pub(super) fn new() -> Self {
        Self(signal(Run::default()))
    }

    pub(super) fn note(self) -> Option<String> {
        self.0.with(|run| match &run.status {
            Status::Idle => None,
            Status::Pending => Some(VALIDATE_PENDING.to_owned()),
            Status::Finished(message) => Some(message.clone()),
        })
    }

    pub(super) fn pending(self) -> bool {
        self.0.with(|run| run.status == Status::Pending)
    }

    pub(super) fn invalidate(self) {
        self.0.update(Run::invalidate);
    }

    pub(super) fn run(self, data: &DataStore, links: Memo<LinkState>) {
        let state = links.get();
        let Some(parsed) = state.single().and_then(|line| line.outcome.as_ref().ok()) else {
            return;
        };
        let mut run = self.0.get();
        let Some(generation) = run.begin() else {
            return;
        };
        self.0.set(run);
        let finish = move |message| self.0.update(|run| run.finish(generation, message));
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (data, parsed);
            finish("当前平台不支持内核校验".to_owned());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let node = parsed.node.clone();
            let settings = data.settings();
            let data_dir = data.dir();
            let nodes = (*data.nodes()).clone();
            let worker_nodes = nodes.clone();
            let check_data = (*data).clone();
            let (sender, receiver) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("xrz-validate".into())
                .spawn(move || {
                    let _ = sender.send(validate_assembled(
                        &node,
                        &settings,
                        &worker_nodes,
                        &data_dir,
                    ));
                });
            if let Err(error) = spawned {
                finish(crate::io_copy::thread_spawn("校验", &error));
                return;
            }
            spawn(async move {
                use std::sync::mpsc::TryRecvError;
                let deadline = std::time::Instant::now() + VALIDATE_DEADLINE;
                let result = loop {
                    if self.0.with(|run| run.generation != generation) {
                        return;
                    }
                    if check_data.nodes().as_slice() != nodes.as_slice() {
                        break "节点库已变化，请重新校验".to_owned();
                    }
                    match receiver.try_recv() {
                        Ok(message) => break message,
                        Err(TryRecvError::Disconnected) => break "校验线程异常退出".to_owned(),
                        Err(TryRecvError::Empty) if std::time::Instant::now() >= deadline => {
                            break validate_timeout_note();
                        }
                        Err(TryRecvError::Empty) => {
                            timer(std::time::Duration::from_millis(50)).await
                        }
                    }
                };
                finish(result);
            });
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
const VALIDATE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);

#[cfg(not(target_arch = "wasm32"))]
fn validate_timeout_note() -> String {
    format!(
        "校验超时（超过 {} 秒）：内核没有给出结论。检查节点参数或内核是否可用。",
        VALIDATE_DEADLINE.as_secs()
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn validate_assembled(
    node: &Node,
    settings: &xrz_model::Settings,
    nodes: &[Node],
    data_dir: &std::path::Path,
) -> String {
    let cfg = match xrz_model::assemble_with_nodes(Some(node), settings, nodes) {
        Ok(cfg) => cfg,
        Err(error) => return format!("装配失败：{error}"),
    };
    let json = match serde_json::to_string_pretty(&cfg.json) {
        Ok(json) => json,
        Err(_) => return "配置生成失败，无法校验这个节点".to_owned(),
    };
    let temp = match TempConfig::write(json.as_bytes()) {
        Ok(temp) => temp,
        Err(error) => {
            return format!("无法写入临时配置文件：{}", xrz_core::io_reason(&error));
        }
    };
    let kernel = match locate_kernel(data_dir) {
        Ok(kernel) => kernel,
        Err(error) => return crate::kernel_error::describe(&error),
    };
    validate_config(&kernel, temp.path()).conclusion()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn validate_timeout_note_matches_deadline() {
        let note = validate_timeout_note();
        assert!(
            note.contains(&VALIDATE_DEADLINE.as_secs().to_string()),
            "文案应包含期限秒数：{note}"
        );
    }

    #[test]
    fn only_the_current_validation_can_complete() {
        let mut run = Run::default();
        let old = run.begin().unwrap();
        assert!(run.begin().is_none());
        run.invalidate();
        let current = run.begin().unwrap();
        run.finish(old, "旧结果".into());
        assert!(run.status == Status::Pending);
        run.finish(current, "新结果".into());
        run.finish(old, "旧错误".into());
        assert!(run.status == Status::Finished("新结果".into()));
        run.invalidate();
        assert!(run.status == Status::Idle);
    }
}
