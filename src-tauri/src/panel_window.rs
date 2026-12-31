use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[cfg(feature = "desktop")]
use tauri::{Emitter, Manager};

const PANEL_GEOMETRY_FILE: &str = "panel-geometry.json";

/// A closed panel window in logical units, the units of the window builder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct PanelGeometry {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    /// Scale of the window at the save. Entries without it come from versions that
    /// stored physical pixels without their scale, so they are ignored: the panel
    /// opens once at its default size and the next close replaces the entry.
    #[serde(default)]
    scale: Option<f64>,
}

impl PanelGeometry {
    fn from_physical(position: (i32, i32), size: (u32, u32), scale: f64) -> Self {
        Self {
            x: (f64::from(position.0) / scale).round() as i32,
            y: (f64::from(position.1) / scale).round() as i32,
            width: (f64::from(size.0) / scale).round() as u32,
            height: (f64::from(size.1) / scale).round() as u32,
            scale: Some(scale),
        }
    }
}

/// Usable part of one monitor in logical units.
#[derive(Clone, Copy)]
struct WorkArea {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl WorkArea {
    fn from_physical(position: (i32, i32), size: (u32, u32), scale: f64) -> Self {
        Self {
            x: f64::from(position.0) / scale,
            y: f64::from(position.1) / scale,
            width: f64::from(size.0) / scale,
            height: f64::from(size.1) / scale,
        }
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

type PanelGeometryMap = HashMap<String, PanelGeometry>;

fn load_geometry() -> PanelGeometryMap {
    crate::config::load_json_config(PANEL_GEOMETRY_FILE)
}

/// Logical size and place to open a panel window with. A saved window stays inside
/// the work area that holds its center, else inside the first of `areas`. Without a
/// usable saved one, `default_size` is limited to the first of `areas` and the
/// platform chooses the place. Without any known monitor nothing is limited.
///
/// The size is the content size: the title bar height is not subtracted, because the
/// main window has an overlay title bar and cannot tell it.
fn opening_geometry(
    saved: Option<&PanelGeometry>,
    default_size: (f64, f64),
    areas: &[WorkArea],
) -> ((f64, f64), Option<(f64, f64)>) {
    let saved = saved.filter(|geometry| geometry.scale.is_some());
    let (width, height) = saved.map_or(default_size, |g| (f64::from(g.width), f64::from(g.height)));
    let place = saved.map(|g| (f64::from(g.x), f64::from(g.y)));
    let Some(area) = place
        .and_then(|(x, y)| {
            areas
                .iter()
                .find(|area| area.contains(x + width / 2.0, y + height / 2.0))
        })
        .or(areas.first())
    else {
        return ((width, height), place);
    };
    let width = width.min(area.width);
    let height = height.min(area.height);
    let (free_x, free_y) = (area.width - width, area.height - height);
    let place = place.map(|(x, y)| {
        (
            area.x + (x - area.x).clamp(0.0, free_x),
            area.y + (y - area.y).clamp(0.0, free_y),
        )
    });
    ((width, height), place)
}

fn validate_panel_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(format!("Invalid panel_id: {id}"));
    }
    Ok(())
}

fn panel_profile_identifier(windows: &[tauri::utils::config::WindowConfig]) -> Option<[u8; 16]> {
    windows
        .iter()
        .find(|window| window.label == "main")
        .and_then(|window| window.profile_identifier)
}

#[tauri::command]
pub async fn open_panel_window(
    app: tauri::AppHandle,
    panel_id: String,
    title: String,
    params: HashMap<String, String>,
    width: Option<f64>,
    height: Option<f64>,
) -> Result<(), String> {
    validate_panel_id(&panel_id)?;
    let label = format!("panel-{panel_id}");
    if let Some(existing) = app.get_webview_window(&label) {
        existing.set_focus().map_err(|e| e.to_string())?;
        return Ok(());
    }
    let mut query = format!("mode=panel&panel={panel_id}");
    if !params.is_empty() {
        let mut enc = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in &params {
            enc.append_pair(k, v);
        }
        let encoded = enc.finish();
        if !encoded.is_empty() {
            query.push('&');
            query.push_str(&encoded);
        }
    }

    // The monitor of the main window comes first, then the primary one.
    let areas: Vec<WorkArea> = app
        .get_webview_window("main")
        .and_then(|main| main.current_monitor().ok().flatten())
        .into_iter()
        .chain(app.primary_monitor().ok().flatten())
        .chain(app.available_monitors().unwrap_or_default())
        .map(|monitor| {
            let area = monitor.work_area();
            WorkArea::from_physical(
                (area.position.x, area.position.y),
                (area.size.width, area.size.height),
                monitor.scale_factor(),
            )
        })
        .collect();
    let ((w, h), place) = opening_geometry(
        load_geometry().get(&panel_id),
        (width.unwrap_or(500.0), height.unwrap_or(600.0)),
        &areas,
    );

    let url = tauri::WebviewUrl::App(format!("/?{query}").into());
    let mut builder = tauri::WebviewWindowBuilder::new(&app, &label, url)
        .title(&title)
        .inner_size(w, h)
        .min_inner_size(300.0, 300.0);

    if let Some((x, y)) = place {
        builder = builder.position(x, y);
    }
    // Keep local storage shared with main, including isolated named profiles.
    if let Some(profile) = panel_profile_identifier(&app.config().app.windows) {
        builder = builder.profile_identifier(profile);
    }

    let window = crate::themes::window_background::configure(
        builder,
        crate::themes::window_background::current(&app),
    )
    .build()
    .map_err(|e| format!("Failed to create panel window: {e}"))?;

    let panel_id_close = panel_id.clone();
    let app_handle = app.clone();
    window.on_window_event(move |event| match event {
        tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed => {
            if let tauri::WindowEvent::CloseRequested { .. } = event
                && let Some(w) = app_handle.get_webview_window(&format!("panel-{panel_id_close}"))
            {
                save_window_geometry(&panel_id_close, &w);
            }
            if let tauri::WindowEvent::Destroyed = event
                && let Err(e) = app_handle.emit("panel-window-closed", &panel_id_close)
            {
                tracing::warn!(
                    "Failed to emit panel-window-closed for {}: {e}",
                    panel_id_close
                );
            }
        }
        _ => {}
    });
    Ok(())
}

fn save_window_geometry(panel_id: &str, window: &tauri::WebviewWindow) {
    let Ok(pos) = window.outer_position() else {
        return;
    };
    let Ok(size) = window.inner_size() else {
        return;
    };
    let Ok(scale) = window.scale_factor() else {
        return;
    };
    if size.width < 100 || size.height < 100 {
        return;
    }
    let geometry = PanelGeometry::from_physical((pos.x, pos.y), (size.width, size.height), scale);
    let _ = crate::config::ConfigFile::<PanelGeometryMap>::new(PANEL_GEOMETRY_FILE).update(
        move |map| {
            map.insert(panel_id.to_string(), geometry.clone());
            true
        },
    );
}

#[tauri::command]
pub async fn focus_panel_window(app: tauri::AppHandle, panel_id: String) -> Result<(), String> {
    validate_panel_id(&panel_id)?;
    let label = format!("panel-{panel_id}");
    if let Some(w) = app.get_webview_window(&label) {
        w.set_focus().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub async fn close_panel_window(app: tauri::AppHandle, panel_id: String) -> Result<(), String> {
    validate_panel_id(&panel_id)?;
    let label = format!("panel-{panel_id}");
    if let Some(w) = app.get_webview_window(&label) {
        save_window_geometry(&panel_id, &w);
        w.destroy().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub async fn focus_main_window(app: tauri::AppHandle) -> Result<(), String> {
    let w = app
        .get_webview_window("main")
        .ok_or_else(|| "Main window not found".to_string())?;
    super::ensure_window_visible(&w);
    w.unminimize().map_err(|e| e.to_string())?;
    w.set_focus().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_panel_inherits_main_profile_without_changing_the_default_store() {
        use tauri::utils::config::WindowConfig;

        let other = WindowConfig {
            label: "other".into(),
            profile_identifier: Some([9; 16]),
            ..Default::default()
        };
        let mut main = WindowConfig {
            label: "main".into(),
            profile_identifier: Some([7; 16]),
            ..Default::default()
        };
        assert_eq!(
            panel_profile_identifier(&[other.clone(), main.clone()]),
            Some([7; 16])
        );
        main.profile_identifier = None;
        assert_eq!(panel_profile_identifier(&[other.clone(), main]), None);
        assert_eq!(panel_profile_identifier(&[other]), None);
        assert_eq!(panel_profile_identifier(&[]), None);
    }

    #[test]
    fn test_validate_panel_id_rejects_invalid() {
        assert!(validate_panel_id("").is_err(), "empty string");
        assert!(validate_panel_id(&"a".repeat(65)).is_err(), ">64 chars");
        assert!(validate_panel_id("has spaces").is_err(), "spaces");
        assert!(validate_panel_id("has/slash").is_err(), "slash");
        assert!(validate_panel_id("has.dot").is_err(), "dot");
        assert!(validate_panel_id("under_score").is_err(), "underscore");
        assert!(validate_panel_id("semi;colon").is_err(), "semicolon");
        assert!(
            validate_panel_id("<script>alert(1)</script>").is_err(),
            "html injection"
        );
    }

    #[test]
    fn test_validate_panel_id_accepts_valid() {
        assert!(validate_panel_id("ai-chat").is_ok());
        assert!(validate_panel_id("inbox").is_ok());
        assert!(validate_panel_id("my-panel-123").is_ok());
        assert!(validate_panel_id("a").is_ok(), "single char");
        assert!(
            validate_panel_id(&"a".repeat(64)).is_ok(),
            "exactly 64 chars"
        );
        assert!(validate_panel_id("ABC-123-def").is_ok(), "mixed case");
    }

    /// The size the Inbox asks for.
    const DEFAULT_SIZE: (f64, f64) = (640.0, 760.0);

    /// A 1512x944 work area below the menu bar, as the platform reports it at `scale`.
    fn main_area(scale: f64) -> WorkArea {
        let physical = |value: f64| (value * scale) as i32;
        WorkArea::from_physical(
            (0, physical(38.0)),
            (physical(1512.0) as u32, physical(944.0) as u32),
            scale,
        )
    }

    #[test]
    fn a_closed_panel_window_reopens_with_its_logical_size_and_place() {
        // The same 640x760 window at (413, 81), as the platform reports it.
        for (position, size, scale) in [
            ((413, 81), (640, 760), 1.0),
            ((826, 162), (1280, 1520), 2.0),
        ] {
            let saved = PanelGeometry::from_physical(position, size, scale);
            let stored = serde_json::to_string(&saved).unwrap();
            let loaded: PanelGeometry = serde_json::from_str(&stored).unwrap();
            assert_eq!(
                opening_geometry(Some(&loaded), DEFAULT_SIZE, &[main_area(scale)]),
                ((640.0, 760.0), Some((413.0, 81.0))),
                "scale {scale}"
            );
        }
    }

    #[test]
    fn a_window_without_a_usable_entry_gets_a_default_size_that_fits_and_no_place() {
        let old: PanelGeometry =
            serde_json::from_str(r#"{"x":826,"y":162,"width":1280,"height":1520}"#).unwrap();
        let small = WorkArea::from_physical((0, 25), (1280, 695), 1.0);
        for saved in [None, Some(&old)] {
            assert_eq!(
                opening_geometry(saved, DEFAULT_SIZE, &[main_area(2.0)]),
                ((640.0, 760.0), None)
            );
            assert_eq!(
                opening_geometry(saved, DEFAULT_SIZE, &[small, main_area(2.0)]),
                ((640.0, 695.0), None)
            );
        }
    }

    #[test]
    fn a_saved_window_stays_inside_the_monitor_that_holds_it() {
        // A second monitor at scale 1, right of the scale 2 one.
        let second = WorkArea::from_physical((1512, 0), (1920, 1080), 1.0);
        let saved = PanelGeometry::from_physical((1600, 10), (2400, 1000), 1.0);
        assert_eq!(
            opening_geometry(Some(&saved), DEFAULT_SIZE, &[main_area(2.0), second]),
            ((1920.0, 1000.0), Some((1512.0, 10.0)))
        );
    }

    #[test]
    fn a_saved_window_returns_to_view_after_its_monitor_is_removed() {
        let remaining = WorkArea::from_physical((0, 0), (1280, 720), 1.0);
        // It spanned a removed left monitor; its center is on the remaining one.
        let spanning = PanelGeometry::from_physical((-1400, 100), (3000, 500), 1.0);
        assert_eq!(
            opening_geometry(Some(&spanning), DEFAULT_SIZE, &[remaining]),
            ((1280.0, 500.0), Some((0.0, 100.0)))
        );
        // It was wholly on a removed right monitor: it goes to the first area.
        let left = WorkArea::from_physical((-1920, 0), (1920, 1080), 1.0);
        let gone = PanelGeometry::from_physical((1600, 300), (600, 500), 1.0);
        assert_eq!(
            opening_geometry(Some(&gone), DEFAULT_SIZE, &[remaining, left]),
            ((600.0, 500.0), Some((680.0, 220.0)))
        );
    }
}
