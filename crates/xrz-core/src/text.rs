pub(crate) fn truncate_tail(text: &str, max: usize) -> String {
    match text.char_indices().rev().nth(max) {
        Some((offset, ch)) => format!("…{}", &text[offset + ch.len_utf8()..]),
        None => text.to_owned(),
    }
}

pub(crate) fn exit_code_text(exit_code: Option<i32>) -> String {
    exit_code
        .map(|code| code.to_string())
        .unwrap_or_else(|| "信号终止".to_owned())
}

pub(crate) fn with_detail(head: String, detail: &str) -> String {
    if detail.trim().is_empty() {
        head
    } else {
        format!("{head}；{detail}")
    }
}

pub fn io_reason(error: &std::io::Error) -> String {
    use std::io::ErrorKind;
    let known = match error.kind() {
        ErrorKind::NotFound => "文件或目录不存在",
        ErrorKind::PermissionDenied => "没有权限访问文件或目录",
        ErrorKind::ReadOnlyFilesystem => "文件系统只读",
        ErrorKind::IsADirectory => "文件路径指向了目录",
        ErrorKind::StorageFull => "磁盘空间不足",
        ErrorKind::AlreadyExists => "目标位置已有同名文件",
        ErrorKind::WouldBlock | ErrorKind::TimedOut => "操作超时",
        ErrorKind::Interrupted => "操作被中断",
        ErrorKind::ConnectionRefused => "连接被拒绝",
        ErrorKind::ConnectionReset | ErrorKind::BrokenPipe => "连接已断开",
        ErrorKind::AddrNotAvailable => "本机没有可用的网络地址",
        ErrorKind::InvalidInput => "地址或参数无效",
        _ => {
            return match error.raw_os_error() {
                Some(code) => format!("系统错误码 {code}"),
                None => "系统未给出可读原因".to_owned(),
            };
        }
    };
    known.to_owned()
}

#[cfg(test)]
mod tests {
    use super::{exit_code_text, io_reason, truncate_tail, with_detail};

    #[test]
    fn io_reason_speaks_chinese_for_known_kinds() {
        use std::io::ErrorKind;
        let cases = [
            (ErrorKind::NotFound, "文件或目录不存在"),
            (ErrorKind::PermissionDenied, "没有权限访问文件或目录"),
            (ErrorKind::ReadOnlyFilesystem, "文件系统只读"),
            (ErrorKind::IsADirectory, "文件路径指向了目录"),
            (ErrorKind::StorageFull, "磁盘空间不足"),
            (ErrorKind::TimedOut, "操作超时"),
            (ErrorKind::ConnectionRefused, "连接被拒绝"),
        ];
        for (kind, expected) in cases {
            assert_eq!(io_reason(&std::io::Error::from(kind)), expected);
        }
    }

    #[test]
    fn io_reason_keeps_only_the_numeric_code_for_unknown_kinds() {
        let text = io_reason(&std::io::Error::from_raw_os_error(9999));
        assert_eq!(text, "系统错误码 9999");
        assert!(!text.contains("os error"), "{text}");
    }

    #[test]
    fn keeps_short_text_verbatim() {
        assert_eq!(truncate_tail("abc", 10), "abc");
    }

    #[test]
    fn keeps_the_end_and_marks_the_cut() {
        assert_eq!(truncate_tail("abcdef", 3), "…def");
        assert_eq!(truncate_tail("a错😀", 2), "…错😀");
        assert_eq!(truncate_tail("错😀", 2), "错😀");
        assert_eq!(truncate_tail("😀", 0), "…");
        assert_eq!(truncate_tail("", 0), "");
    }

    #[test]
    fn exit_code_text_names_signal_death() {
        assert_eq!(exit_code_text(Some(1)), "1");
        assert_eq!(exit_code_text(None), "信号终止");
    }

    #[test]
    fn with_detail_joins_only_when_there_is_detail() {
        assert_eq!(with_detail("头部".to_owned(), ""), "头部");
        assert_eq!(with_detail("头部".to_owned(), "   "), "头部");
        assert_eq!(with_detail("头部".to_owned(), "细节"), "头部；细节");
        assert_eq!(with_detail("头部".to_owned(), "  细节  "), "头部；  细节  ");
    }
}
