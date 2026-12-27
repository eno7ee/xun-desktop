use nsh_core::element::StyleRefinement;
use nsh_core::prelude::*;

pub const MOTION_FAST: f32 = 120.0;
pub const MOTION_BASE: f32 = 180.0;
pub const SWITCH_PRESS_SCALE: f32 = 0.95;

pub fn motion_ms(ms: f32) -> f32 {
    if reduce_motion() { 0.0 } else { ms }
}

pub(crate) fn feedback() -> f32 {
    motion_ms(MOTION_FAST)
}

pub(crate) fn settle() -> f32 {
    motion_ms(MOTION_BASE)
}

pub(crate) fn brand_entry() -> MotionSpec {
    MotionSpec::new(KeyframeTiming::new(settle()).easing(Easing::EaseOut)).track(
        MotionChannel::Scale,
        [Keyframe::new(0.94), Keyframe::new(1.0)],
    )
}

pub(crate) fn notice_entry() -> MotionSpec {
    MotionSpec::new(KeyframeTiming::new(motion_ms(420.0)).easing(Easing::EaseOut))
        .track(
            MotionChannel::Scale,
            [Keyframe::new(0.5), Keyframe::new(1.15), Keyframe::new(1.0)],
        )
        .track(
            MotionChannel::Opacity,
            [Keyframe::new(0.0), Keyframe::new(1.0)],
        )
}

pub(crate) fn startup_sweep() -> f32 {
    motion_ms(550.0)
}

pub(crate) fn dialog_animation() -> ModalAnimation {
    if reduce_motion() {
        ModalAnimation::None
    } else {
        ModalAnimation::Fade
    }
}

fn press(style: StyleRefinement, scale: f32) -> StyleRefinement {
    style
        .scale(move || if reduce_motion() { 1.0 } else { scale })
        .opacity(|| if reduce_motion() { 0.8_f32 } else { 1.0 })
}

pub(crate) fn press_action(style: StyleRefinement) -> StyleRefinement {
    press(style, 0.97)
}

pub(crate) fn press_compact(style: StyleRefinement) -> StyleRefinement {
    press(style, SWITCH_PRESS_SCALE)
}

pub(crate) fn reveal() -> f32 {
    motion_ms(220.0)
}

pub(crate) const ACKNOWLEDGE: std::time::Duration = std::time::Duration::from_millis(1500);

pub(crate) struct Receipt<T: 'static>(Signal<Option<T>>, Signal<u64>);

impl<T> Copy for Receipt<T> {}

impl<T> Clone for Receipt<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: PartialEq + 'static> Receipt<T> {
    pub(crate) fn new() -> Self {
        let value = signal(None);
        let revision = signal(0_u64);
        effect(move || {
            let current = revision.get();
            if current > 0 {
                set_timeout(ACKNOWLEDGE, move || {
                    if current == revision.get_untracked() {
                        value.set(None);
                    }
                });
            }
        });
        Self(value, revision)
    }

    pub(crate) fn show(&self, value: T) {
        self.0.set(Some(value));
        self.1.update(|n| *n += 1);
    }

    pub(crate) fn clear(&self) {
        self.0.set(None);
    }

    pub(crate) fn with<R>(&self, read: impl FnOnce(Option<&T>) -> R) -> R {
        self.0.with(|value| read(value.as_ref()))
    }
}
