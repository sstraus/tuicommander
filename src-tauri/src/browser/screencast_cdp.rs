//! The real screencast port: one chromey `Page` is one CDP target.
use super::screencast::{RawFrame, Relay, ScreencastPort, Viewport};
use base64::Engine;
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::emulation::{
    SetDeviceMetricsOverrideParams, SetFocusEmulationEnabledParams,
};
use chromiumoxide::cdp::browser_protocol::page::{
    EventScreencastFrame, ScreencastFrameAckParams, StartScreencastFormat, StartScreencastParams,
    StopScreencastParams,
};
use futures_util::StreamExt;

/// JPEG quality of the screencast.
const QUALITY: i64 = 70;

pub(crate) struct ChromePort {
    page: Page,
    relay: Relay,
    emulation: std::sync::Arc<super::mcp_viewport::Emulation>,
    listener: Option<tokio::task::JoinHandle<()>>,
}

impl ChromePort {
    pub(crate) fn new(
        page: Page,
        relay: Relay,
        emulation: std::sync::Arc<super::mcp_viewport::Emulation>,
    ) -> Self {
        Self {
            page,
            relay,
            emulation,
            listener: None,
        }
    }
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// The browser runs at device scale factor 2 (`launch_args`), so frames come at
/// up to 2x. `(layout w, layout h, frame max w, frame max h)`: layout stays in CSS
/// pixels (override DSF 0 keeps the browser's); the max shrinks frames for a
/// display below 2x instead of sending pixels it cannot show.
pub(crate) fn metrics(viewport: Viewport) -> (i64, i64, i64, i64) {
    let scale = |v: u32| (f64::from(v) * viewport.dpr.clamp(1.0, 2.0)).round() as i64;
    (
        i64::from(viewport.width),
        i64::from(viewport.height),
        scale(viewport.width),
        scale(viewport.height),
    )
}

impl ScreencastPort for ChromePort {
    async fn attach(&mut self) -> Result<(), String> {
        self.page
            .execute(SetFocusEmulationEnabledParams::new(true))
            .await
            .map_err(err)?;
        let mut frames = self
            .page
            .event_listener::<EventScreencastFrame>()
            .await
            .map_err(err)?;
        let relay = self.relay.clone();
        self.listener = Some(tokio::spawn(async move {
            let engine = base64::engine::general_purpose::STANDARD;
            while let Some(event) = frames.next().await {
                if let Ok(jpeg) = engine.decode(event.data.as_ref() as &str) {
                    relay.frame(RawFrame {
                        session_id: event.session_id,
                        jpeg,
                    });
                }
            }
        }));
        Ok(())
    }

    async fn start(&mut self, viewport: Viewport) -> Result<(), String> {
        self.emulation.note_user(viewport);
        // The agent's `viewport` override wins over the canvas size until reset.
        let (viewport, agent) = self.emulation.effective(viewport);
        let (w, h, max_w, max_h) = metrics(Viewport {
            dpr: agent
                .filter(|o| o.scale > 0.0)
                .map_or(viewport.dpr, |o| o.scale),
            ..viewport
        });
        let override_params = SetDeviceMetricsOverrideParams::builder()
            .width(w)
            .height(h)
            .device_scale_factor(agent.map_or(0.0, |o| o.scale))
            .mobile(agent.is_some_and(|o| o.mobile))
            .build()
            .map_err(err)?;
        self.page.execute(override_params).await.map_err(err)?;
        let start = StartScreencastParams::builder()
            .format(StartScreencastFormat::Jpeg)
            .quality(QUALITY)
            .max_width(max_w)
            .max_height(max_h)
            .every_nth_frame(1)
            .build();
        self.page.execute(start).await.map_err(err)?;
        Ok(())
    }

    async fn stop(&mut self) -> Result<(), String> {
        self.page
            .execute(StopScreencastParams::default())
            .await
            .map_err(err)?;
        Ok(())
    }

    async fn ack(&mut self, session_id: i64) -> Result<(), String> {
        self.page
            .execute(ScreencastFrameAckParams::new(session_id))
            .await
            .map_err(err)?;
        Ok(())
    }
}

impl Drop for ChromePort {
    fn drop(&mut self) {
        if let Some(listener) = self.listener.take() {
            listener.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: asking Chrome for a frame larger than the display shows (3x on a 3x phone,
    // 2x frames on a 1x screen), which costs bandwidth and decode time for no sharpness.
    #[test]
    fn frames_are_sized_to_the_display_up_to_the_browser_scale() {
        let at = |dpr| {
            metrics(Viewport {
                width: 800,
                height: 500,
                dpr,
            })
        };
        assert_eq!(at(2.0), (800, 500, 1600, 1000));
        assert_eq!(at(1.0), (800, 500, 800, 500));
        assert_eq!(at(3.0), (800, 500, 1600, 1000));
    }
}
