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
            commands::docker::docker_list_images,
            commands::docker::docker_pull_image,
            commands::docker::docker_remove_image,
            commands::docker::docker_list_networks,
            commands::docker::docker_list_volumes,
            // migration
            commands::migration::dd_detect,
            commands::migration::dd_migrate,
            commands::migration::dd_uninstall,
            commands::migration::wsl_install_at_location,
            commands::migration::wsl_reinstall,
            // proxy
            commands::proxy::proxy_presets,
            commands::proxy::proxy_get_mirrors,
            commands::proxy::proxy_set_mirrors,
            commands::proxy::proxy_set_prefix,
            commands::proxy::proxy_get_prefix,
            commands::proxy::proxy_test,
            commands::proxy::proxy_preview,
        ])
        .run(tauri::generate_context!())
        .expect("error while running wsldock application");
}
