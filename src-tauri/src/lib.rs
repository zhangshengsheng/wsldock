pub mod backend;
pub mod commands;
pub mod docker;
pub mod models;
pub mod state;
pub mod tools;

use state::AppState;

/// 托盘「退出」置位后，窗口关闭事件才放行，避免关窗被拦成隐藏。
static QUITTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn show_main_window(app: &tauri::AppHandle) {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// 托盘图标：左键唤起窗口，右键菜单「显示主界面 / 退出」。
fn setup_tray(app: &mut tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let show = MenuItem::with_id(app, "show", "显示主界面", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/32x32.png"))
        .expect("内置托盘图标解析失败");

    TrayIconBuilder::with_id("main")
        .icon(icon)
        .tooltip("wsldock — WSL2 Docker")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show_main_window(app),
            "quit" => {
                QUITTING.store(true, std::sync::atomic::Ordering::SeqCst);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(AppState::new())
        .invoke_handler(tauri::generate_handler![
            // system
            commands::system::wsl_list_distros,
            commands::system::wsl_get_status,
            commands::system::wsl_install,
            commands::system::wsl_shutdown,
            commands::system::wsl_update,
            commands::system::versions_check,
            commands::system::versions_update_docker,
            commands::system::versions_update_wsl,
            commands::system::set_distro,
            commands::system::engine_status,
            commands::system::docker_desktop_detect,
            commands::system::engine_set_endpoint,
            commands::system::engine_control,
            commands::system::health_check,
            commands::system::install_docker,
            commands::system::fix_permission,
            commands::system::configure_daemon,
            commands::system::create_context,
            commands::system::diagnostics_run,
            // docker
            commands::docker::docker_ping,
            commands::docker::docker_get_info,
            commands::docker::docker_list_containers,
            commands::docker::docker_start_container,
            commands::docker::docker_stop_container,
            commands::docker::docker_restart_container,
            commands::docker::docker_pause_container,
            commands::docker::docker_unpause_container,
            commands::docker::docker_remove_container,
            commands::docker::docker_get_logs,
            commands::docker::docker_export_logs,
            commands::docker::docker_recreate_container,
            commands::docker::docker_check_update,
            commands::docker::docker_scan_image,
            commands::docker::docker_fs_list,
            commands::docker::docker_fs_download,
            commands::docker::docker_fs_upload,
            commands::docker::docker_fs_delete,
            commands::docker::docker_exec_container,
            commands::docker::docker_list_images,
            commands::docker::docker_pull_image,
            commands::docker::docker_remove_image,
            commands::docker::docker_run_container,
            commands::docker::docker_list_networks,
            commands::docker::docker_list_volumes,
            commands::docker::docker_inspect_container,
            commands::docker::docker_container_top,
            commands::docker::docker_kill_container,
            commands::docker::docker_export_container,
            commands::docker::docker_export_image,
            commands::docker::docker_clone_container,
            commands::docker::docker_inspect_image,
            commands::docker::docker_container_stats,
            commands::docker::docker_prune,
            commands::docker::docker_system_df,
            commands::docker::docker_commit_container,
            // P0/P1 新增
            commands::docker::docker_rename_container,
            commands::docker::docker_create_network,
            commands::docker::docker_remove_network,
            commands::docker::docker_create_volume,
            commands::docker::docker_remove_volume,
            commands::docker::docker_load_image,
            commands::docker::docker_tag_image,
            commands::docker::docker_push_image,
            commands::docker::docker_build_image,
            commands::docker::docker_logs_follow,
            commands::docker::docker_logs_follow_stop,
            commands::docker::docker_events_start,
            commands::docker::docker_events_stop,
            commands::docker::docker_terminal_open,
            commands::docker::docker_terminal_input,
            commands::docker::docker_terminal_resize,
            commands::docker::docker_terminal_close,
            commands::docker::compose_check,
            commands::docker::compose_install,
            commands::docker::compose_ps,
            commands::docker::compose_up,
            commands::docker::compose_down,
            commands::docker::compose_restart,
            commands::docker::compose_read_file,
            commands::docker::compose_write_file,
            commands::docker::compose_list_dir,
            commands::docker::compose_validate,
            // migration
            commands::migration::dd_detect,
            commands::migration::dd_migrate,
            commands::migration::dd_uninstall,
            commands::migration::wsl_install_at_location,
            commands::migration::wsl_reinstall,
            commands::migration::wsl_vhdx_info,
            commands::migration::wsl_move_vhdx,
            commands::migration::wsl_migrate_docker,
            // proxy
            commands::proxy::proxy_presets,
            commands::proxy::proxy_get_mirrors,
            commands::proxy::proxy_set_mirrors,
            commands::proxy::proxy_set_prefix,
            commands::proxy::proxy_get_prefix,
            commands::proxy::proxy_test,
            commands::proxy::proxy_preview,
        ])
        .setup(|app| {
            // 应用启动即为目标发行版建立保活会话，避免 WSL2 空闲回收导致引擎掉线
            use tauri::Manager;
            let st = app.state::<AppState>();
            let d = st.distro();
            if !d.is_empty() {
                st.keepalive_start(&d);
            }
            // 关闭窗口只最小化到托盘，真正退出走托盘菜单
            setup_tray(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if !QUITTING.load(std::sync::atomic::Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building wsldock application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                use tauri::Manager;
                app_handle.state::<AppState>().keepalive_stop();
            }
        });
}
