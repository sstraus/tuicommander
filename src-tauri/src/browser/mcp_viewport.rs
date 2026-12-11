//! `viewport`: the agent can emulate another device size. The agent's override
//! WINS over the user's canvas size until `viewport {reset:true}`: while it is
//! set, resizing the canvas only rescales the streamed frame; the page keeps the
//! emulated layout. The user's last size is kept so a reset restores it.
use super::screencast::Viewport;
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Override {
    pub width: u32,
    pub height: u32,
    /// Device scale factor; 0 keeps the browser's.
    pub scale: f64,
    /// Mobile emulation: touch events and `pointer: coarse`.
    pub mobile: bool,
}

#[derive(Default)]
pub(crate) struct Emulation {
    agent: Mutex<Option<Override>>,
    user: Mutex<Option<Viewport>>,
}

impl Emulation {
    pub(crate) fn set(&self, value: Option<Override>) {
        *self.agent.lock().unwrap() = value;
    }

    pub(crate) fn current(&self) -> Option<Override> {
        *self.agent.lock().unwrap()
    }

    pub(crate) fn note_user(&self, viewport: Viewport) {
        *self.user.lock().unwrap() = Some(viewport);
    }

    pub(crate) fn user(&self) -> Option<Viewport> {
        *self.user.lock().unwrap()
    }

    /// The viewport the screencast must run for: the override while one is set.
    pub(crate) fn effective(&self, user: Viewport) -> (Viewport, Option<Override>) {
        match self.current() {
            Some(o) => (
                Viewport {
                    width: o.width,
                    height: o.height,
                    dpr: user.dpr,
                },
                Some(o),
            ),
            None => (user, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: Viewport = Viewport {
        width: 800,
        height: 500,
        dpr: 2.0,
    };

    // Catches: the user's canvas resize silently undoing the agent's device emulation (or the reverse
    // after a reset: the page stuck at the emulated size).
    #[test]
    fn the_override_wins_until_reset_then_the_user_size_returns() {
        let emulation = Emulation::default();
        emulation.note_user(USER);
        assert_eq!(emulation.effective(USER).0, USER);
        emulation.set(Some(Override {
            width: 390,
            height: 844,
            scale: 3.0,
            mobile: true,
        }));
        let (viewport, applied) = emulation.effective(Viewport {
            width: 1000,
            height: 700,
            dpr: 2.0,
        });
        assert_eq!(
            (viewport.width, viewport.height),
            (390, 844),
            "a later canvas resize must not win"
        );
        assert!(applied.is_some_and(|o| o.mobile));
        emulation.set(None);
        assert_eq!(emulation.effective(USER).0, USER);
        assert_eq!(emulation.user(), Some(USER));
    }
}
