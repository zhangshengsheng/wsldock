mod backend;
mod commands;
mod docker;
mod models;
mod state;

use state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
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
            Ok(())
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
