use nsh_core::canvas::{Path, svg_path};
use std::sync::LazyLock;

#[derive(Clone, Copy)]
pub(super) enum Paint {
    Stroke,
    Fill,
}

macro_rules! glyphs {
    ($($name:ident: $paint:ident $path:expr),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum IconName { $($name),+ }

        impl IconName {
            pub(super) fn geometry(self) -> (Paint, &'static Path) {
                match self {
                    $(Self::$name => {
                        static PATH: LazyLock<Path> = LazyLock::new(|| svg_path($path));
                        (Paint::$paint, &PATH)
                    }),+
                }
            }

            #[cfg(test)]
            pub(super) const CATALOG: &'static [(Self, &'static str)] = &[$((Self::$name, $path)),+];
        }
    };
}

glyphs! {
    Search: Stroke "M18 10.5 A7.5 7.5 0 1 1 3 10.5 A7.5 7.5 0 1 1 18 10.5 Z M16 16 L21 21",
    Plus: Stroke "M12 4 V20 M4 12 H20",
    Clear: Stroke "M5.5 5.5 L18.5 18.5 M5.5 18.5 L18.5 5.5",
    Copy: Stroke "M10 9 H19 Q21 9 21 11 V19 Q21 21 19 21 H10 Q8 21 8 19 V11 Q8 9 10 9 Z M15.5 5.5 V5 Q15.5 3 13.5 3 H5 Q3 3 3 5 V14 Q3 16 5 16",
    Edit: Stroke "M4 15 L16 3 Q17 2 18 3 L21 6 Q22 7 21 8 L9 20 L3 21 Z M14 5 L19 10",
    Trash: Stroke "M3 6 H21 M9 6 V3 H15 V6 M5 6 L6 20 Q6 21 8 21 H16 Q18 21 18 20 L19 6 M10 10 V17 M14 10 V17",
    Check: Stroke "M4 12.5 L9.5 18 L20.5 6.5",
    Ellipsis: Fill "M6 12 A2 2 0 1 1 2 12 A2 2 0 1 1 6 12 Z M14 12 A2 2 0 1 1 10 12 A2 2 0 1 1 14 12 Z M22 12 A2 2 0 1 1 18 12 A2 2 0 1 1 22 12 Z",
    ChevronDown: Stroke "M5.5 9 L12 15.5 L18.5 9",
    ChevronUp: Stroke "M5.5 15 L12 8.5 L18.5 15",
    ChevronRight: Stroke "M9 5.5 L15.5 12 L9 18.5",
    ArrowUp: Stroke "M12 20 V4 M5 11 L12 4 L19 11",
    ArrowDown: Stroke "M12 4 V20 M5 13 L12 20 L19 13",
    ArrowRight: Stroke "M4 12 H20 M13 5 L20 12 L13 19",
    Globe: Stroke "M22 12 A10 10 0 1 1 2 12 A10 10 0 1 1 22 12 Z M2 12 H22 M12 2 C6 7 6 17 12 22 C18 17 18 7 12 2 Z",
    Enter: Stroke "M20 5 V12 Q20 14 18 14 H4 M9 9 L4 14 L9 19",
    Exit: Stroke "M10 3 H5 Q3 3 3 5 V19 Q3 21 5 21 H10 M9 12 H21 M16 7 L21 12 L16 17",
    Info: Stroke "M22 12 A10 10 0 1 1 2 12 A10 10 0 1 1 22 12 Z M12 7.5 V7.6 M11 11 H12 V16 H13",
    Select: Stroke "M6.5 8.5 L12 3 L17.5 8.5 M6.5 15.5 L12 21 L17.5 15.5",
    Star: Fill "M12.51 2.02 L14.98 7.57 Q15.29 8.26 16.03 8.33 L22.07 8.97 Q23.32 9.10 22.39 9.94 L17.88 14.01 Q17.32 14.51 17.47 15.24 L18.74 21.18 Q18.99 22.41 17.91 21.78 L12.65 18.75 Q12 18.37 11.35 18.75 L6.09 21.78 Q5.01 22.41 5.26 21.18 L6.53 15.24 Q6.68 14.51 6.12 14.01 L1.61 9.94 Q0.68 9.10 1.93 8.97 L7.97 8.33 Q8.71 8.26 9.02 7.57 L11.49 2.02 Z",

    Panels: Stroke "M5 4 H19 Q21 4 21 6 V18 Q21 20 19 20 H5 Q3 20 3 18 V6 Q3 4 5 4 Z M9 4 V20 M9 11 H21",
    Refresh: Stroke "M21 4 V10 H15 M3 20 V14 H9 M21 10 L18 6.5 A8.5 8.5 0 0 0 3.5 9 M3 14 L6 17.5 A8.5 8.5 0 0 0 20.5 15",
    Settings: Stroke "M10 2.5 H14 L14.8 5.2 L17 6.5 L19.7 5.9 L21.7 9.4 L19.7 11.4 V12.6 L21.7 14.6 L19.7 18.1 L17 17.5 L14.8 18.8 L14 21.5 H10 L9.2 18.8 L7 17.5 L4.3 18.1 L2.3 14.6 L4.3 12.6 V11.4 L2.3 9.4 L4.3 5.9 L7 6.5 L9.2 5.2 Z M15.5 12 A3.5 3.5 0 1 1 8.5 12 A3.5 3.5 0 1 1 15.5 12 Z",
    Plug: Stroke "M8.5 3 V8 M15.5 3 V8 M4 8 H20 M6 8 V11 A6 6 0 0 0 18 11 V8 M12 17 V21",
    Kernel: Stroke "M7 5 H17 Q19 5 19 7 V17 Q19 19 17 19 H7 Q5 19 5 17 V7 Q5 5 7 5 Z M9.5 9.5 H14.5 V14.5 H9.5 Z M9 2 V5 M15 2 V5 M9 19 V22 M15 19 V22 M2 9 H5 M2 15 H5 M19 9 H22 M19 15 H22",
    Routing: Stroke "M8 12 H10 Q12 12 12 10 V8 Q12 5 15 5 H16 M10 12 Q12 12 12 14 V16 Q12 19 15 19 H16 M8 12 A2.5 2.5 0 1 1 3 12 A2.5 2.5 0 1 1 8 12 Z M21 5 A2.5 2.5 0 1 1 16 5 A2.5 2.5 0 1 1 21 5 Z M21 19 A2.5 2.5 0 1 1 16 19 A2.5 2.5 0 1 1 21 19 Z",
    Logs: Stroke "M5 4 H19 Q21 4 21 6 V18 Q21 20 19 20 H5 Q3 20 3 18 V6 Q3 4 5 4 Z M7 9 L10 12 L7 15 M13 15 H17",
    Shield: Stroke "M12 2.5 Q16 5 20 5.5 V11 Q20 17.5 12 21.5 Q4 17.5 4 11 V5.5 Q8 5 12 2.5 Z",
    Privacy: Stroke "M3 3 L21 21 M9 5.5 Q10.5 5 12 5 Q18 5 22 12 Q21 14 19 16 M15 18.5 Q13.5 19 12 19 Q6 19 2 12 Q3 10 5 8 M9.5 9.5 A3.5 3.5 0 0 0 14.5 14.5",
    ErrorRecord: Stroke "M7 3 H17 Q19 3 19 5 V19 Q19 21 17 21 H7 Q5 21 5 19 V5 Q5 3 7 3 Z M12 7 V12.5 M12 16.5 V16.6",
    Feedback: Stroke "M6 4 H18 Q21 4 21 7 V14 Q21 17 18 17 H10 L4 21 V16 Q3 15 3 14 V7 Q3 4 6 4 Z M8 9 H16 M8 12.5 H13",
    File: Stroke "M7 3 H14 L19 8 V19 Q19 21 17 21 H7 Q5 21 5 19 V5 Q5 3 7 3 Z M14 3 V8 H19 M9 12 H15 M9 16 H13",
    Nodes: Stroke "M5 4 H19 Q21 4 21 6 V10 H3 V6 Q3 4 5 4 Z M3 14 H21 V18 Q21 20 19 20 H5 Q3 20 3 18 Z M7 7 H8 M7 17 H8",
    Overview: Stroke "M3 3 H10 V10 H3 Z M14 3 H21 V10 H14 Z M3 14 H10 V21 H3 Z M14 14 H21 V21 H14 Z",
    Brand: Fill include_str!("../../../assets/brand.path"),
}
