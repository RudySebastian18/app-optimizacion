mod cleaning;
mod privileged;
mod runtime;
mod startup;
use cleaning::{clean_temp_category, get_temp_categories};
use startup::{get_startup_programs, toggle_startup_program};
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use sysinfo::System;
use tauri::Emitter;
use tauri::Manager;

use std::collections::{HashMap, VecDeque};

const MAX_HISTORY_SAMPLES: usize = 30;
const MIN_SAMPLES_FOR_BASELINE: usize = 5;

#[derive(Default)]
struct ProcessHistory {
    cpu_samples: VecDeque<f32>,
    mem_samples: VecDeque<u64>,
}

struct AppState {
    sys: Mutex<System>,
    history: Mutex<HashMap<String, ProcessHistory>>,
    snapshot: Mutex<Option<runtime::Snapshot>>,
}

#[tauri::command]
fn greet(name: &str) -> String {
    format!("Hello, {}! You've been greeted from Rust!", name)
}

#[derive(Clone, serde::Serialize)]
struct SystemInfo {
    total_ram_mb: u64,
    used_ram_mb: u64,
    cpu_usage: f32,
}

#[tauri::command]
fn get_system_info(state: tauri::State<AppState>) -> SystemInfo {
    let sys = state.sys.lock().unwrap();

    SystemInfo {
        total_ram_mb: sys.total_memory() / 1024 / 1024,
        used_ram_mb: sys.used_memory() / 1024 / 1024,
        cpu_usage: sys.global_cpu_usage(),
    }
}

#[derive(Clone, serde::Serialize)]
struct ProcessInfo {
    pid: u32,
    start_time: u64,
    name: String,
    memory_mb: u64,
    cpu_usage: f32,
    protected: bool,
}

const PROTECTED_PROCESSES: &[&str] = &[
    "system",
    "system idle process",
    "registry",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "smss.exe",
    "svchost.exe",
    "explorer.exe",
    "dwm.exe",
    "fontdrvhost.exe",
    "memory compression",
    "runtimebroker.exe",
];

fn is_protected(name: &str) -> bool {
    let lower = name.to_lowercase();
    PROTECTED_PROCESSES.contains(&lower.as_str())
}

#[tauri::command]
fn get_processes(state: tauri::State<AppState>) -> Vec<ProcessInfo> {
    let sys = state.sys.lock().unwrap();

    let mut processes: Vec<ProcessInfo> = sys
        .processes()
        .iter()
        .map(|(pid, process)| {
            let name: String = process.name().to_string_lossy().into_owned();
            ProcessInfo {
                pid: pid.as_u32(),
                start_time: process.start_time(),
                protected: is_protected(&name),
                name,
                memory_mb: process.memory() / 1024 / 1024,
                cpu_usage: process.cpu_usage() / sys.cpus().len().max(1) as f32,
            }
        })
        .collect();

    processes.sort_by(|a, b| b.memory_mb.cmp(&a.memory_mb));

    processes
}

#[tauri::command]
fn kill_process(state: tauri::State<AppState>, pid: u32, start_time: u64) -> Result<(), String> {
    let mut sys = state.sys.lock().unwrap();
    sys.refresh_all();

    if pid == std::process::id() {
        return Err("No puedes cerrar la propia app de optimización.".into());
    }

    let sys_pid = sysinfo::Pid::from_u32(pid);

    let Some(process) = sys.process(sys_pid) else {
        return Err("El proceso ya no existe (puede que se haya cerrado solo).".into());
    };

    let name = process.name().to_string_lossy().to_string();
    if process.start_time() != start_time {
        return Err("El PID pertenece ahora a otro proceso. Actualiza la lista.".into());
    }
    if is_protected(&name) {
        return Err(format!(
            "\"{}\" es un proceso protegido del sistema y no puede cerrarse.",
            name
        ));
    }

    if process.kill() {
        Ok(())
    } else {
        Err("No se pudo cerrar el proceso (puede requerir permisos de administrador).".into())
    }
}

use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, GetTokenInformation, LookupPrivilegeValueW, TokenElevation,
    LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION,
    TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use windows::core::{PCSTR, PCWSTR};

const SYSTEM_MEMORY_LIST_INFORMATION: u32 = 80;
const MEMORY_EMPTY_WORKING_SETS: u32 = 2;
const MEMORY_FLUSH_MODIFIED_LIST: u32 = 3;
const MEMORY_PURGE_STANDBY_LIST: u32 = 4;

type NtSetSystemInformationFn = unsafe extern "system" fn(u32, *mut core::ffi::c_void, u32) -> i32;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }

        let mut elevation = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut core::ffi::c_void),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        );

        let _ = CloseHandle(token);
        ok.is_ok() && elevation.TokenIsElevated != 0
    }
}

fn resolve_nt_set_system_information() -> Result<NtSetSystemInformationFn, String> {
    unsafe {
        let module_name = wide("ntdll.dll");
        let module = GetModuleHandleW(PCWSTR(module_name.as_ptr()))
            .map_err(|e| format!("No se pudo obtener ntdll.dll: {e}"))?;

        match GetProcAddress(module, PCSTR(b"NtSetSystemInformation\0".as_ptr())) {
            Some(addr) => Ok(std::mem::transmute::<_, NtSetSystemInformationFn>(addr)),
            None => Err("No se encontró NtSetSystemInformation en ntdll.dll".into()),
        }
    }
}

fn enable_privilege(name: &str) -> Result<(), String> {
    unsafe {
        let mut token_handle = HANDLE::default();
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token_handle,
        )
        .map_err(|e| format!("No se pudo abrir el token del proceso: {e}"))?;

        let wide_name = wide(name);
        let mut luid = LUID::default();
        if let Err(e) = LookupPrivilegeValueW(PCWSTR::null(), PCWSTR(wide_name.as_ptr()), &mut luid)
        {
            let _ = CloseHandle(token_handle);
            return Err(format!("No se encontró el privilegio {name}: {e}"));
        }

        let mut tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };

        let result = AdjustTokenPrivileges(token_handle, false, Some(&mut tp), 0, None, None);
        let assignment_error = windows::Win32::Foundation::GetLastError();
        let _ = CloseHandle(token_handle);
        if assignment_error.0 == 1300 {
            return Err(format!("La cuenta no dispone del privilegio {name}."));
        }
        result.map_err(|e| format!("No se pudo activar el privilegio {name}: {e}"))
    }
}

fn purge_memory_command(func: NtSetSystemInformationFn, mut command: u32) -> Result<(), String> {
    unsafe {
        let status = func(
            SYSTEM_MEMORY_LIST_INFORMATION,
            &mut command as *mut u32 as *mut core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );

        if status != 0 {
            return Err(format!(
                "El sistema rechazó la operación (código {status})."
            ));
        }
    }
    Ok(())
}

#[derive(Clone, serde::Serialize)]
struct FreeRamProgress {
    stage: String,
    label: String,
}

#[derive(Clone, serde::Serialize)]
struct FreeRamResult {
    message: String,
    freed_mb: i64,
    after_mb: u64,
}

#[tauri::command]
async fn free_ram(app: tauri::AppHandle) -> Result<FreeRamResult, String> {
    tauri::async_runtime::spawn_blocking(move || runtime::run_memory(&app, false))
        .await
        .map_err(|e| e.to_string())?
}

fn perform_memory_release(mut progress: impl FnMut(FreeRamProgress)) -> Result<(), String> {
    if !is_elevated() {
        return Err("La operación requiere permisos de administrador.".into());
    }
    let _guard = privileged::MemoryGuard::acquire()?;
    enable_privilege("SeProfileSingleProcessPrivilege")?;
    enable_privilege("SeIncreaseQuotaPrivilege")?;
    let function = resolve_nt_set_system_information()?;
    for (command, stage, label) in [
        (
            MEMORY_EMPTY_WORKING_SETS,
            "working_sets",
            "Vaciando espacios de trabajo...",
        ),
        (
            MEMORY_FLUSH_MODIFIED_LIST,
            "modified_list",
            "Escribiendo páginas modificadas...",
        ),
        (
            MEMORY_PURGE_STANDBY_LIST,
            "standby_list",
            "Purgando caché en espera...",
        ),
    ] {
        progress(FreeRamProgress {
            stage: stage.into(),
            label: label.into(),
        });
        purge_memory_command(function, command)?;
    }
    progress(FreeRamProgress {
        stage: "done".into(),
        label: "Operación completada; comprobando memoria en uso.".into(),
    });
    Ok(())
}

fn run_manual_elevated() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let literal = exe.to_string_lossy().replace('\'', "''");
    privileged::powershell(&format!("$ErrorActionPreference='Stop'; $p=Start-Process -FilePath '{}' -ArgumentList '--free-ram' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; if ($p.ExitCode -ne 0) {{ throw ('La liberación terminó con código ' + $p.ExitCode) }}", literal))?;
    Ok(())
}
// ---- Analizador de espacio en disco ----

#[derive(Clone, serde::Serialize)]
struct FolderEntry {
    name: String,
    path: String,
    size_mb: u64,
    is_dir: bool,
}

const SKIP_ENTRIES: &[&str] = &[
    "system volume information",
    "$recycle.bin",
    "pagefile.sys",
    "hiberfil.sys",
    "swapfile.sys",
    "recovery",
];

fn should_skip(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    if SKIP_ENTRIES.contains(&name.as_str()) {
        return true;
    }

    // Evita seguir junctions/symlinks: es la causa más común de recursión infinita en Windows.
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes() & 0x400 != 0
        }
        Err(_) => true, // si no se puede leer, mejor omitir que arriesgarse
    }
}

use jwalk::WalkDir;

fn calc_dir_size(path: &Path) -> u64 {
    WalkDir::new(path)
        .skip_hidden(false)
        .into_iter()
        .filter_map(|entry| entry.ok())
        .filter(|entry| !should_skip(&entry.path()))
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.metadata().map(|m| m.len()).unwrap_or(0))
        .sum()
}

#[tauri::command]
fn get_drives() -> Vec<String> {
    let mut drives = Vec::new();
    for letter in b'A'..=b'Z' {
        let drive = format!("{}:\\", letter as char);
        if Path::new(&drive).exists() {
            drives.push(drive);
        }
    }
    drives
}
use rayon::prelude::*;

#[tauri::command]
async fn get_folder_sizes(path: String) -> Result<Vec<FolderEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let base = Path::new(&path);
        if !base.exists() {
            return Err("La ruta no existe.".into());
        }

        let read = fs::read_dir(base).map_err(|e| format!("No se pudo leer la carpeta ({e})"))?;

        let raw_entries: Vec<(String, std::path::PathBuf, bool)> = read
            .filter_map(|e| e.ok())
            .map(|entry| {
                let p = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                let is_dir = p.is_dir();
                (name, p, is_dir)
            })
            .filter(|(_, p, _)| !should_skip(p))
            .collect();

        // Cada carpeta se calcula en un hilo distinto, aprovechando todos los núcleos.
        let mut entries: Vec<FolderEntry> = raw_entries
            .par_iter()
            .map(|(name, p, is_dir)| {
                let size = if *is_dir {
                    calc_dir_size(p)
                } else {
                    fs::metadata(p).map(|m| m.len()).unwrap_or(0)
                };

                FolderEntry {
                    name: name.clone(),
                    path: p.to_string_lossy().to_string(),
                    size_mb: size / 1024 / 1024,
                    is_dir: *is_dir,
                }
            })
            .collect();

        entries.sort_by(|a, b| b.size_mb.cmp(&a.size_mb));
        Ok(entries)
    })
    .await
    .map_err(|e| format!("Error interno: {e}"))?
}

fn mean_and_stddev(samples: &VecDeque<f32>) -> (f64, f64) {
    let n = samples.len() as f64;
    if n == 0.0 {
        return (0.0, 0.0);
    }
    let mean: f64 = samples.iter().map(|&v| v as f64).sum::<f64>() / n;
    let variance: f64 = samples
        .iter()
        .map(|&v| (v as f64 - mean).powi(2))
        .sum::<f64>()
        / n;
    (mean, variance.sqrt())
}

#[derive(Clone, serde::Serialize)]
struct AnomalyAlert {
    process_name: String,
    metric: String, // "ram" o "cpu"
    current_value: f64,
    baseline_avg: f64,
    severity: String, // "warning" o "critical"
    message: String,
}

#[tauri::command]
fn get_anomalies(state: tauri::State<AppState>) -> Vec<AnomalyAlert> {
    let sys = state.sys.lock().unwrap();

    // Agrupa por nombre de proceso (puede haber varias instancias, ej. varios "chrome.exe")
    let mut aggregated: HashMap<String, (f32, u64)> = HashMap::new();
    for (_, process) in sys.processes() {
        let name = process.name().to_string_lossy().to_string();
        let entry = aggregated.entry(name).or_insert((0.0, 0));
        entry.0 += process.cpu_usage() / sys.cpus().len().max(1) as f32;
        entry.1 += process.memory() / 1024 / 1024;
    }

    let mut history = state.history.lock().unwrap();
    history.retain(|name, _| aggregated.contains_key(name));
    let mut alerts = Vec::new();

    for (name, (cpu, mem_mb)) in aggregated.iter() {
        let record = history.entry(name.clone()).or_default();

        // Compara contra el historial ANTES de agregar la muestra actual.
        if record.cpu_samples.len() >= MIN_SAMPLES_FOR_BASELINE {
            let (cpu_mean, cpu_std) = mean_and_stddev(&record.cpu_samples);
            let (mem_mean, _mem_std) = {
                let float_samples: VecDeque<f32> =
                    record.mem_samples.iter().map(|&v| v as f32).collect();
                mean_and_stddev(&float_samples)
            };

            // RAM: solo alerta si el salto es grande Y relevante en términos absolutos (evita ruido en procesos que usan pocos MB)
            if mem_mean > 20.0 && (*mem_mb as f64) > mem_mean * 1.6 {
                let severity = if (*mem_mb as f64) > mem_mean * 2.5 {
                    "critical"
                } else {
                    "warning"
                };
                alerts.push(AnomalyAlert {
                    process_name: name.clone(),
                    metric: "ram".into(),
                    current_value: *mem_mb as f64,
                    baseline_avg: mem_mean,
                    severity: severity.into(),
                    message: format!(
                        "\"{}\" está usando {} MB de RAM, muy por encima de su promedio habitual (~{:.0} MB).",
                        name, mem_mb, mem_mean
                    ),
                });
            }

            // CPU: umbral absoluto también (evita marcar saltos de 0.1% a 0.3% como "anomalía")
            if cpu_mean > 3.0
                && (*cpu as f64)
                    > cpu_mean as f64 + (cpu_std as f64 * 2.0).max(cpu_mean as f64 * 0.6)
            {
                let severity = if (*cpu as f64) > cpu_mean as f64 * 2.5 {
                    "critical"
                } else {
                    "warning"
                };
                alerts.push(AnomalyAlert {
                    process_name: name.clone(),
                    metric: "cpu".into(),
                    current_value: *cpu as f64,
                    baseline_avg: cpu_mean as f64,
                    severity: severity.into(),
                    message: format!(
                        "\"{}\" está usando {:.1}% de CPU, muy por encima de su promedio habitual (~{:.1}%).",
                        name, cpu, cpu_mean
                    ),
                });
            }
        }

        // Guarda la muestra actual para futuras comparaciones
        record.cpu_samples.push_back(*cpu);
        record.mem_samples.push_back(*mem_mb);
        if record.cpu_samples.len() > MAX_HISTORY_SAMPLES {
            record.cpu_samples.pop_front();
        }
        if record.mem_samples.len() > MAX_HISTORY_SAMPLES {
            record.mem_samples.pop_front();
        }
    }

    alerts.sort_by(|a, b| b.current_value.partial_cmp(&a.current_value).unwrap());
    alerts
}

#[derive(Clone, serde::Serialize)]
struct DiskHealth {
    name: String,
    total_gb: f64,
    free_gb: f64,
    used_pct: f64,
}

#[tauri::command]
fn get_disk_health() -> Vec<DiskHealth> {
    let disks = sysinfo::Disks::new_with_refreshed_list();

    disks
        .iter()
        .map(|d| {
            let total = d.total_space() as f64 / 1024.0 / 1024.0 / 1024.0;
            let free = d.available_space() as f64 / 1024.0 / 1024.0 / 1024.0;
            let used_pct = if total > 0.0 {
                (total - free) / total * 100.0
            } else {
                0.0
            };

            DiskHealth {
                name: d.mount_point().to_string_lossy().to_string(),
                total_gb: total,
                free_gb: free,
                used_pct,
            }
        })
        .filter(|d| d.total_gb > 0.0)
        .collect()
}

pub fn run() {
    // Command modes are resolved before creating a WebView or starting a sampler.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(mode) = args.first() {
        let operation = match mode.as_str() {
            "--free-ram" => Some(perform_memory_release(|_| {})),
            "--install-helper" if is_elevated() => Some(privileged::task("install").map(|_| ())),
            "--remove-helper" if is_elevated() => Some(privileged::task("remove").map(|_| ())),
            "--remove-all-helpers" if is_elevated() => {
                Some(privileged::task("remove-all").map(|_| ()))
            }
            "--install-helper" | "--remove-helper" | "--remove-all-helpers" => {
                Some(Err("Se requiere administrador.".into()))
            }
            "--background" => None,
            _ => Some(Err("Argumento no válido.".into())),
        };
        if let Some(result) = operation {
            if let Err(error) = result {
                eprintln!("{error}");
                std::process::exit(20);
            }
            return;
        }
    }
    let engine = runtime::Engine::load().expect("No se pudo abrir la carpeta de datos en D:");
    let _instance = match privileged::app_instance() {
        Ok(Some(g)) => g,
        Ok(None) => return,
        Err(e) => {
            eprintln!("{e}");
            return;
        }
    };
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .manage(engine)
        .manage(AppState {
            sys: Mutex::new(System::new_all()),
            history: Mutex::new(HashMap::new()),
            snapshot: Mutex::new(None),
        })
        .setup(|app| {
            use tauri::{
                menu::{Menu, MenuItem},
                tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
            };
            let background = std::env::args().any(|a| a == "--background");
            let window =
                tauri::WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])?
                    .data_directory(app.state::<runtime::Engine>().data_dir.join("webview"))
                    .visible(!background)
                    .build()?;
            let open = MenuItem::with_id(app, "open", "Abrir AppOptimización", true, None::<&str>)?;
            let pause = MenuItem::with_id(
                app,
                "pause",
                "Pausar / reanudar automatización",
                true,
                None::<&str>,
            )?;
            let quit = MenuItem::with_id(app, "quit", "Salir", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &pause, &quit])?;
            let mut tray = TrayIconBuilder::with_id("main-tray")
                .menu(&menu)
                .tooltip("AppOptimización 3.0")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => show_main(app),
                    "pause" => {
                        let paused = !app.state::<runtime::Engine>().status().paused;
                        runtime::set_automation_paused(app.clone(), app.state(), paused);
                    }
                    "quit" => app.exit(0),
                    _ => (),
                })
                .on_tray_icon_event(|tray, event| {
                    if matches!(
                        event,
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                    ) {
                        show_main(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            let handle = app.handle().clone();
            window.on_window_event(move |event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    let engine = handle.state::<runtime::Engine>();
                    let settings = engine.status().settings;
                    if settings.close_to_tray {
                        api.prevent_close();
                        if !settings.close_notice_seen {
                            // Keep the first notice in the visible app, even if notifications are disabled.
                            let _ = handle.emit("close-notice", ());
                        } else if let Some(window) = handle.get_webview_window("main") {
                            let _ = window.hide();
                        }
                    } else {
                        handle.exit(0);
                    }
                }
            });
            runtime::start(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            greet,
            get_system_info,
            get_processes,
            kill_process,
            free_ram,
            get_startup_programs,
            toggle_startup_program,
            get_temp_categories,
            clean_temp_category,
            get_drives,
            get_folder_sizes,
            get_anomalies,
            get_disk_health,
            runtime::get_runtime_status,
            runtime::get_snapshot,
            runtime::save_settings,
            runtime::set_automation_paused,
            runtime::configure_helper,
            acknowledge_close
        ])
        .run(tauri::generate_context!())
        .expect("Error al iniciar AppOptimización");
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[tauri::command]
fn acknowledge_close(app: tauri::AppHandle) -> Result<(), String> {
    let engine = app.state::<runtime::Engine>();
    let mut settings = engine.status().settings;
    settings.close_notice_seen = true;
    runtime::save_settings(app.clone(), app.state(), settings)?;
    if let Some(window) = app.get_webview_window("main") {
        window.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}
