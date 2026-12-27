use std::io;

pub(crate) use xrz_core::io_reason as reason;

pub(crate) fn thread_spawn(what: &str, error: &io::Error) -> String {
    format!("无法启动{what}线程：{}", reason(error))
}

#[cfg(test)]
mod tests {
    use super::thread_spawn;

    #[test]
    fn thread_failure_names_the_work_and_the_cause() {
        let text = thread_spawn(
            "更新检查",
            &std::io::Error::from(std::io::ErrorKind::WouldBlock),
        );
        assert_eq!(text, "无法启动更新检查线程：操作超时");
    }
}
