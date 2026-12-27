use super::TrayLook;
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
#[cfg(any(test, windows))]
use std::time::Duration;

const MASK: &[u8; 32 * 32] = include_bytes!("../../assets/tray.alpha");

type Rgb = [u8; 3];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Stopped,
    Transition,
    Running,
    Failed,
}

impl Tone {
    fn of(look: &TrayLook) -> Self {
        match look {
            TrayLook::Stopped => Self::Stopped,
            TrayLook::Transition { .. } => Self::Transition,
            TrayLook::Running { .. } => Self::Running,
            TrayLook::Failed { .. } => Self::Failed,
        }
    }

    fn color(self, dark: bool) -> Rgb {
        let pair = match self {
            Self::Stopped => [[0x85, 0x89, 0x8e], [0x93, 0x99, 0x9d]],
            Self::Transition => [[0xad, 0x66, 0x08], [0xff, 0xc4, 0x64]],
            Self::Running => [[0x15, 0x83, 0x59], [0x98, 0xd5, 0xa2]],
            Self::Failed => [[0xc4, 0x3b, 0x38], [0xff, 0x7e, 0x71]],
        };
        pair[usize::from(dark)]
    }
}

fn pixels([r, g, b]: Rgb) -> Vec<u8> {
    MASK.iter().flat_map(|&a| [r, g, b, a]).collect()
}

pub(super) fn image(look: &TrayLook, dark: bool) -> ImageSrc {
    ImageSrc::rgba(32, 32, pixels(Tone::of(look).color(dark)))
}

#[cfg(not(windows))]
pub(super) fn background() -> impl Fn() -> bool {
    dark
}

#[cfg(windows)]
pub(super) fn background() -> impl Fn() -> bool {
    let taskbar = signal(taskbar_dark());
    set_interval(Duration::from_secs(3), move || taskbar.set(taskbar_dark()));
    move || taskbar.get().unwrap_or_else(dark)
}

#[cfg(windows)]
fn taskbar_dark() -> Option<bool> {
    use std::ffi::{c_char, c_void};
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueA(
            key: *mut c_void,
            subkey: *const c_char,
            value: *const c_char,
            flags: u32,
            kind: *mut u32,
            data: *mut c_void,
            size: *mut u32,
        ) -> u32;
    }
    const HKEY_CURRENT_USER: *mut c_void = -2147483647isize as *mut c_void;
    const RRF_RT_REG_DWORD: u32 = 16;
    let mut light = 0u32;
    let mut size = size_of_val(&light) as u32;
    let result = unsafe {
        RegGetValueA(
            HKEY_CURRENT_USER,
            c"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize".as_ptr(),
            c"SystemUsesLightTheme".as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut light).cast(),
            &mut size,
        )
    };
    (result == 0).then_some(light == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::{AtomicUsize, Ordering};
    static SHOW: AtomicUsize = AtomicUsize::new(0);

    #[component]
    fn PendingTray() -> impl IntoElement {
        use super::super::{Presentation, TrayAction, bind, menu_spec};
        let presentation = Presentation {
            items: menu_spec(
                &[],
                None,
                None,
                false,
                &crate::session::Phase::Starting,
                false,
            ),
            look: TrayLook::Transition { label: "启动中" },
        };
        bind(signal(Some(presentation)), |action| {
            if action == TrayAction::ShowWindow {
                SHOW.fetch_add(1, Ordering::SeqCst);
            }
        });
        view()
    }

    #[test]
    fn pending_tray_keeps_open_menu_commands_alive() {
        use nsh_core::{
            Command, EventKind, EventPayload, MountItem, PayloadValue, ROOT_ID,
            desktop::{DesktopCommand, MenuItem},
        };
        use nsh_engine::{EngineConfig, Os, Root};
        use std::time::Instant;
        let mut config = EngineConfig::new(Root::of::<PendingTray>());
        config.environment.os = Os::Windows;
        let (engine, batches) = nsh_testing::start(config).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let id = loop {
            let batch = batches.recv_deadline(deadline).unwrap();
            if let Some(id) = batch.items.iter().find_map(|item| {
                let MountItem::Command {
                    command: Command::Desktop(command),
                    ..
                } = item
                else {
                    return None;
                };
                let DesktopCommand::SetTray(Some(tray)) = &**command else {
                    return None;
                };
                assert_eq!(tray.tooltip, "XUN Desktop：启动中…");
                tray.menu.iter().find_map(|entry| match entry {
                    MenuItem::Action(a) if a.label == "显示窗口" && a.enabled => Some(a.id),
                    _ => None,
                })
            }) {
                break id;
            }
        };
        std::thread::sleep(Duration::from_millis(320));
        engine.control().dispatch_event(
            ROOT_ID,
            EventKind::Menu,
            EventPayload::Map(vec![("id", PayloadValue::Number(f64::from(id)))]),
        );
        while SHOW.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(SHOW.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn mask_keeps_the_fold_and_diagonal_gap_in_all_tones() {
        let alpha = |x: usize, y: usize| MASK[y * 32 + x];
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(16, 11), 0);
        assert_eq!(alpha(26, 11), 255);
        assert_eq!(alpha(16, 20), 0);
        assert!(alpha(14, 23) > 230);
        assert_eq!(alpha(17, 23), 0);
        assert_eq!(alpha(14, 26), 0);
        assert!(alpha(17, 26) > 230);
        for dark in [false, true] {
            let mut colors = std::collections::HashSet::new();
            for tone in [Tone::Stopped, Tone::Running, Tone::Transition, Tone::Failed] {
                let color = tone.color(dark);
                assert!(colors.insert(color));
                let image = pixels(color);
                assert_eq!(image.len(), 32 * 32 * 4);
                assert!(
                    image
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(MASK)
                        .all(|(p, a)| p[3] == *a)
                );
            }
        }
    }
}
