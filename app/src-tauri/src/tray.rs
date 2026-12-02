use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, Rect, State,
    WebviewWindow,
};
#[cfg(target_os = "macos")]
use tauri::{WebviewUrl, WebviewWindowBuilder};
use vvault_core::{ledger::Row, limits, status, Harness, Store, Tool};

const WIDTH: f64 = 360.0;

#[derive(Default)]
pub struct PanelState(Mutex<Option<Instant>>);

#[derive(Serialize)]
pub struct Snapshot {
    accounts: Vec<AccountView>,
    providers: Vec<ProviderView>,
}

#[derive(Serialize)]
struct AccountView {
    id: String,
    label: String,
    harness: Harness,
    login: bool,
    limits: Option<limits::Limits>,
    status: Option<StatusView>,
    default: bool,
}

#[derive(Serialize)]
struct StatusView {
    logged_in: bool,
    plan: Option<String>,
}

#[derive(Serialize)]
struct ProviderView {
    id: String,
    label: String,
    tool: Tool,
}

impl From<Row> for AccountView {
    fn from(row: Row) -> Self {
        let login = row.account.is_login();
        Self {
            id: row.account.id,
            label: row.account.label,
            harness: row.account.harness,
            login,
            limits: row.limits,
            default: row.default,
            status: row.status.map(|state| StatusView {
                logged_in: state.logged_in,
                plan: state.plan,
            }),
        }
    }
}

#[cfg(target_os = "macos")]
pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    WebviewWindowBuilder::new(app, "tray", WebviewUrl::App("tray.html".into()))
        .title("Versatile Vault — Usage")
        .inner_size(WIDTH, 480.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .build()?;
    Ok(())
}

// Work in physical pixels so Retina and secondary displays use the same coordinate system.
fn position(
    anchor: (f64, f64, f64, f64),
    work: (f64, f64, f64, f64),
    size: (f64, f64),
) -> (f64, f64) {
    let (ax, ay, aw, ah) = anchor;
    let (wx, wy, ww, wh) = work;
    let (width, height) = size;
    let x = (ax + aw / 2.0 - width / 2.0).clamp(wx, (wx + ww - width).max(wx));
    let below = ay + ah;
    let y = if below + height <= wy + wh {
        below
    } else {
        ay - height
    };
    (x, y.clamp(wy, (wy + wh - height).max(wy)))
}

pub fn toggle(app: &AppHandle, rect: Rect, point: PhysicalPosition<f64>) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window("tray") else {
        return Ok(());
    };
    if window.is_visible()? {
        window.hide()?;
        return Ok(());
    }
    // A status-item click may blur the panel before the mouse-up event reaches the tray.
    // Treat that click as closing it instead of immediately opening it again.
    if app
        .state::<PanelState>()
        .0
        .lock()
        .ok()
        .and_then(|last| *last)
        .is_some_and(|last| last.elapsed() < Duration::from_millis(200))
    {
        return Ok(());
    }
    if let Some(monitor) = app.monitor_from_point(point.x, point.y)? {
        let scale = monitor.scale_factor();
        let anchor = rect.position.to_physical::<f64>(scale);
        let anchor_size = rect.size.to_physical::<f64>(scale);
        let work = monitor.work_area();
        let previous_scale = window.scale_factor()?;
        let logical_height = window.inner_size()?.height as f64 / previous_scale;
        let width = WIDTH * scale;
        let height = (logical_height * scale)
            .min((work.size.height as f64 - 16.0 * scale).max(180.0 * scale));
        let (x, y) = position(
            (anchor.x, anchor.y, anchor_size.width, anchor_size.height),
            (
                work.position.x as f64,
                work.position.y as f64,
                work.size.width as f64,
                work.size.height as f64,
            ),
            (width, height),
        );
        window.set_position(PhysicalPosition::new(x, y))?;
        window.set_size(PhysicalSize::new(
            width.round() as u32,
            height.round() as u32,
        ))?;
    }
    window.show()?;
    window.set_focus()?;
    window.emit("tray-opened", ())?;
    Ok(())
}

pub fn blurred(app: &AppHandle) {
    if let Ok(mut last) = app.state::<PanelState>().0.lock() {
        *last = Some(Instant::now());
    }
    if let Some(window) = app.get_webview_window("tray") {
        let _ = window.hide();
    }
}

#[tauri::command(async)]
pub fn tray_snapshot(store: State<Store>, refresh: bool) -> Result<Snapshot, String> {
    let config = store.load().map_err(super::fail)?;
    // Opening the panel uses existing observations immediately, without accessing credentials.
    let accounts: Vec<Row> = if refresh {
        vvault_core::ledger::rows(&store, &config, 0)
    } else {
        config
            .accounts
            .iter()
            .map(|account| Row {
                account: account.clone(),
                limits: limits::read(&store, &account.id),
                status: status::read(&store, &account.id),
                balance: None,
                default: config.defaults.get(account.harness.program()) == Some(&account.id),
            })
            .collect()
    };
    Ok(Snapshot {
        accounts: accounts.into_iter().map(AccountView::from).collect(),
        providers: config
            .providers
            .into_iter()
            .map(|provider| ProviderView {
                tool: provider.tools()[0],
                id: provider.id,
                label: provider.label,
            })
            .collect(),
    })
}

#[tauri::command]
pub fn tray_action(app: AppHandle, action: String) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("tray") {
        window.hide().map_err(|error| error.to_string())?;
    }
    match action.as_str() {
        "hide" => {}
        "open" => super::show(&app),
        "settings" => {
            super::show(&app);
            if let Some(window) = app.get_webview_window("main") {
                window
                    .emit("show-settings", ())
                    .map_err(|error| error.to_string())?;
            }
        }
        "quit" => app.exit(0),
        _ => return Err("Unknown tray action".into()),
    }
    Ok(())
}

#[tauri::command]
pub fn tray_resize(window: WebviewWindow, height: f64) -> Result<(), String> {
    if window.label() != "tray" || !height.is_finite() {
        return Err("Invalid tray size".into());
    }
    let max_height = window
        .current_monitor()
        .ok()
        .flatten()
        .map(|monitor| monitor.work_area().size.height as f64 / monitor.scale_factor() - 16.0)
        .unwrap_or(720.0)
        .max(180.0);
    window
        .set_size(LogicalSize::new(WIDTH, height.clamp(180.0, max_height)))
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_payload_excludes_paths_environment_arguments_and_email() {
        let mut account =
            vvault_core::Account::new("work", Harness::Claude, vvault_core::Auth::Login).unwrap();
        account
            .env
            .insert("PRIVATE_VALUE".into(), "not-for-the-panel".into());
        account.args.push("--some-option".into());
        let view = AccountView::from(Row {
            account,
            limits: None,
            balance: None,
            default: false,
            status: Some(status::Status {
                email: Some("not-needed@example.test".into()),
                ..status::Status::default()
            }),
        });
        let json = serde_json::to_value(view).unwrap();
        assert!(json.get("home").is_none());
        assert!(json.get("env").is_none());
        assert!(json.get("args").is_none());
        assert!(json.pointer("/status/email").is_none());
        assert_eq!(json["login"], true);
    }

    #[test]
    fn anchors_under_status_item_and_clamps_right_edge() {
        assert_eq!(
            position(
                (900.0, 0.0, 40.0, 24.0),
                (0.0, 24.0, 1000.0, 800.0),
                (360.0, 480.0)
            ),
            (640.0, 24.0)
        );
    }

    #[test]
    fn handles_negative_secondary_display_coordinates() {
        assert_eq!(
            position(
                (-1900.0, 0.0, 40.0, 48.0),
                (-1920.0, 48.0, 1920.0, 1000.0),
                (720.0, 960.0)
            ),
            (-1920.0, 48.0)
        );
    }

    #[test]
    fn positions_above_a_bottom_status_item() {
        assert_eq!(
            position(
                (500.0, 780.0, 40.0, 20.0),
                (0.0, 0.0, 1000.0, 800.0),
                (360.0, 480.0)
            ),
            (340.0, 300.0)
        );
    }
}
