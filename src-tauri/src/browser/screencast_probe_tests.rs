//! Retina sharpness measurement (S0 follow-up). Needs an installed browser:
//! `TUIC_BROWSER_PROBE=1 cargo nextest run --run-ignored ignored-only --no-capture -E 'test(retina_probe)'`.
use super::{
    cdp::ChromeLauncher,
    port::{LaunchSpec, Launcher, Session},
};
use base64::Engine;
use chromiumoxide::cdp::browser_protocol::emulation::{
    SetDeviceMetricsOverrideParams, SetFocusEmulationEnabledParams,
};
use chromiumoxide::cdp::browser_protocol::page::{
    EventScreencastFrame, ScreencastFrameAckParams, StartScreencastParams, StopScreencastParams,
};
use futures_util::StreamExt;

#[tokio::test]
#[ignore = "launches a real browser; measurement harness"]
async fn retina_probe() {
    if std::env::var("TUIC_BROWSER_PROBE").is_err() {
        return;
    }
    let exe = super::install::resolve().expect("browser").path;
    let dir = std::env::temp_dir().join(format!("tuic-probe-{}", std::process::id()));
    let session = ChromeLauncher
        .launch(&LaunchSpec {
            executable: exe.clone(),
            profile: dir.clone(),
        })
        .await
        .unwrap();
    let page = session.new_page("about:blank").await.unwrap();
    measure(
        &page,
        &[
            ("A dsf2 max1600", 800, 500, 2.0, 1600, 1000),
            ("B 1600x1000 dsf1", 1600, 1000, 1.0, 1600, 1000),
        ],
    )
    .await;
    session.shutdown().await;
    // E: browser-wide --force-device-scale-factor=2, page override keeps the browser DSF (0).
    let dir2 = dir.join("e");
    let (browser, mut handler) = chromiumoxide::Browser::launch(
        chromiumoxide::BrowserConfig::builder()
            .with_head()
            .chrome_executable(&exe)
            .user_data_dir(&dir2)
            .disable_default_args()
            .args(super::port::launch_args())
            .build()
            .unwrap(),
    )
    .await
    .unwrap();
    tokio::spawn(async move { while handler.next().await.is_some() {} });
    let page = browser.new_page("about:blank").await.unwrap();
    measure(
        &page,
        &[
            ("E force-dsf2 override dsf0", 800, 500, 0.0, 1600, 1000),
            ("E2 no override", 0, 0, 0.0, 1600, 1000),
        ],
    )
    .await;
    let _ = browser.close().await;
    let _ = std::fs::remove_dir_all(dir);
}

async fn measure(page: &chromiumoxide::Page, cases: &[(&str, i64, i64, f64, i64, i64)]) {
    page.evaluate("document.body.innerHTML='<h1>probe</h1>'; setInterval(()=>document.body.style.background='#'+(Date.now()%999),30)").await.unwrap();
    page.execute(SetFocusEmulationEnabledParams::new(true))
        .await
        .unwrap();
    let mut frames = page.event_listener::<EventScreencastFrame>().await.unwrap();
    // (label, layout w, h, dsf, maxW, maxH) for a canvas of 800x500 CSS px at DPR 2.
    for &(label, w, h, dsf, mw, mh) in cases {
        if w > 0 {
            page.execute(
                SetDeviceMetricsOverrideParams::builder()
                    .width(w)
                    .height(h)
                    .device_scale_factor(dsf)
                    .mobile(false)
                    .build()
                    .unwrap(),
            )
            .await
            .unwrap();
        }
        page.execute(
            StartScreencastParams::builder()
                .format(chromiumoxide::cdp::browser_protocol::page::StartScreencastFormat::Jpeg)
                .quality(70)
                .max_width(mw)
                .max_height(mh)
                .every_nth_frame(1)
                .build(),
        )
        .await
        .unwrap();
        let started = std::time::Instant::now();
        let mut sizes = vec![];
        for _ in 0..30 {
            let event = tokio::time::timeout(std::time::Duration::from_secs(10), frames.next())
                .await
                .unwrap()
                .unwrap();
            let jpeg = base64::engine::general_purpose::STANDARD
                .decode(event.data.as_ref() as &str)
                .unwrap();
            sizes.push((super::screencast::jpeg_size(&jpeg).unwrap(), jpeg.len()));
            page.execute(ScreencastFrameAckParams::new(event.session_id))
                .await
                .unwrap();
        }
        let inner = page
            .evaluate("[innerWidth,innerHeight,devicePixelRatio].join('x')")
            .await
            .unwrap()
            .into_value::<String>()
            .unwrap();
        let avg = sizes.iter().map(|s| s.1).sum::<usize>() / sizes.len();
        println!(
            "PROBE {label}: first {:?} last {:?} page {inner} avg {avg} B, 30 frames in {:?}",
            sizes[0].0,
            sizes[29].0,
            started.elapsed()
        );
        page.execute(StopScreencastParams::default()).await.unwrap();
    }
}

/// Which binding setup reaches a hook script in an isolated world? Prints `BINDING <case>: <calls>`.
#[tokio::test]
#[ignore = "launches a real browser; measurement harness"]
async fn binding_probe() {
    use chromiumoxide::cdp::browser_protocol::page::AddScriptToEvaluateOnNewDocumentParams;
    use chromiumoxide::cdp::js_protocol::runtime::{AddBindingParams, EventBindingCalled};
    if std::env::var("TUIC_BROWSER_PROBE").is_err() {
        return;
    }
    let exe = super::install::resolve().expect("browser").path;
    let dir = std::env::temp_dir().join(format!("tuic-bprobe-{}", std::process::id()));
    let session = ChromeLauncher
        .launch(&LaunchSpec {
            executable: exe,
            profile: dir.clone(),
        })
        .await
        .unwrap();
    for (case, world, named) in [
        ("main", None, false),
        ("isolated-unnamed", Some("w"), false),
        ("isolated-named", Some("w"), true),
    ] {
        let page = session.new_page("about:blank").await.unwrap();
        if std::env::var("PROBE_RUNTIME_ENABLE").is_ok() {
            page.execute(chromiumoxide::cdp::js_protocol::runtime::EnableParams::default())
                .await
                .unwrap();
        }
        let mut script =
            AddScriptToEvaluateOnNewDocumentParams::new("window.__b && window.__b('hello')");
        script.world_name = world.map(String::from);
        page.execute(script).await.unwrap();
        page.execute(AddBindingParams::new("__b")).await.unwrap();
        if named {
            let mut p = AddBindingParams::new("__b");
            p.execution_context_name = world.map(String::from);
            page.execute(p).await.unwrap();
        }
        let mut calls = page.event_listener::<EventBindingCalled>().await.unwrap();
        page.goto("http://127.0.0.1:1/").await.ok();
        page.goto("data:text/html,<p>x</p>").await.ok();
        let got = tokio::time::timeout(std::time::Duration::from_secs(2), calls.next()).await;
        println!(
            "BINDING {case}: {}",
            if got.is_ok() { "delivered" } else { "silent" }
        );
    }
    session.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}
