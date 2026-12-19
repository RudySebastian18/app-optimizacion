use crate::{AnomalyAlert, AppState, DiskHealth, ProcessInfo, SystemInfo};
use std::{
    collections::VecDeque,
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub automation_enabled: bool,
    pub interval_minutes: u32,
    pub threshold_percent: u32,
    pub consecutive_samples: u32,
    pub cooldown_minutes: u32,
    pub notifications: bool,
    pub close_to_tray: bool,
    pub start_with_windows: bool,
    pub close_notice_seen: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            automation_enabled: false,
            interval_minutes: 30,
            threshold_percent: 85,
            consecutive_samples: 3,
            cooldown_minutes: 60,
            notifications: true,
            close_to_tray: true,
            start_with_windows: false,
            close_notice_seen: false,
        }
    }
}
impl Settings {
    pub fn validate(&self) -> Result<(), String> {
        if !(5..=1440).contains(&self.interval_minutes)
            || !(50..=99).contains(&self.threshold_percent)
            || !(2..=20).contains(&self.consecutive_samples)
            || !(5..=1440).contains(&self.cooldown_minutes)
        {
            return Err("Revisa los límites de intervalo, umbral, muestras y espera.".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Record {
    pub id: u64,
    pub timestamp: u64,
    pub source: String,
    pub status: String,
    pub reason: String,
    pub before_mb: Option<u64>,
    pub after_mb: Option<u64>,
    pub after_60s_mb: Option<u64>,
    pub measured_at: Option<u64>,
}
#[derive(Clone, serde::Serialize)]
pub struct Status {
    pub settings: Settings,
    pub paused: bool,
    pub busy: bool,
    pub helper_status: String,
    pub next_check: Option<u64>,
    pub high_samples: u32,
    pub records: Vec<Record>,
    pub data_directory: String,
    pub persistence_error: Option<String>,
}
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct History {
    records: VecDeque<Record>,
    last_attempt: Option<u64>,
    paused: bool,
}
pub struct Engine {
    pub data_dir: PathBuf,
    pub inner: Mutex<Inner>,
    pub busy: AtomicBool,
}
pub struct Inner {
    pub settings: Settings,
    pub paused: bool,
    pub next_check: Option<u64>,
    history: History,
    pub high_samples: u32,
    pub helper_status: String,
    pub persistence_error: Option<String>,
}

fn atomic_json<T: serde::Serialize>(path: &std::path::Path, value: &T) -> Result<(), String> {
    let temporary = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    {
        use std::io::Write;
        let mut file = fs::File::create(&temporary).map_err(|e| e.to_string())?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
    }
    fs::rename(&temporary, path).map_err(|e| e.to_string())
}

fn select_data_directory(legacy: PathBuf, standard: PathBuf) -> PathBuf {
    if legacy.is_dir() {
        legacy
    } else {
        standard
    }
}

fn user_data_directory() -> Result<PathBuf, String> {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath, KF_FLAG_DEFAULT},
    };
    let legacy = PathBuf::from(r"D:\AppOpti\AppData").join(crate::privileged::user_sid()?);
    // Keep existing preferences without making D: a requirement for new users.
    if legacy.is_dir() {
        return Ok(legacy);
    }
    let local = unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT, None)
            .map_err(|e| e.to_string())?;
        let folder = raw.to_string().map_err(|e| e.to_string());
        CoTaskMemFree(Some(raw.0.cast()));
        PathBuf::from(folder?)
    };
    Ok(select_data_directory(legacy, local.join("AppOptimizacion")))
}

impl Engine {
    pub fn load() -> Result<Self, String> {
        let data_dir = user_data_directory()?;
        fs::create_dir_all(&data_dir)
            .map_err(|e| format!("No se pudo abrir la carpeta de ajustes: {e}"))?;
        let mut error = None;
        let settings = match fs::read(data_dir.join("settings.json")) {
            Ok(bytes) => match serde_json::from_slice::<Settings>(&bytes) {
                Ok(s) if s.validate().is_ok() => s,
                _ => {
                    error = Some(
                        "Los ajustes guardados no son válidos; se cargaron valores seguros.".into(),
                    );
                    Settings::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(e) => {
                error = Some(format!("No se pudieron leer los ajustes: {e}"));
                Settings::default()
            }
        };
        // Restore the saved startup preference with this executable's path after
        // an upgrade or a change in installation directory.
        if settings.start_with_windows {
            if let Err(e) = crate::privileged::set_autostart(true) {
                error = Some(format!("No se pudo actualizar el inicio con Windows: {e}"));
            }
        }
        let mut history: History = fs::read(data_dir.join("activity.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        for record in &mut history.records {
            if record.status == "running" {
                record.status = "interrupted".into();
                record.reason = "La app se cerró antes de confirmar el resultado.".into();
            } else if record.status == "measuring" {
                record.status = "incomplete".into();
                record.reason =
                    "La medición a 60 segundos quedó incompleta al cerrar la app.".into();
            }
        }
        while history.records.len() > 100 {
            history.records.pop_back();
        }
        let paused = history.paused;
        let next_check = if settings.automation_enabled && !paused {
            Some(now_ms() + settings.interval_minutes as u64 * 60_000)
        } else {
            None
        };
        Ok(Self {
            data_dir,
            inner: Mutex::new(Inner {
                settings,
                paused,
                next_check,
                history,
                high_samples: 0,
                helper_status: "checking".into(),
                persistence_error: error,
            }),
            busy: AtomicBool::new(false),
        })
    }
    pub fn status(&self) -> Status {
        let i = self.inner.lock().unwrap();
        Status {
            settings: i.settings.clone(),
            paused: i.paused,
            busy: self.busy.load(Ordering::SeqCst),
            helper_status: i.helper_status.clone(),
            next_check: i.next_check,
            high_samples: i.high_samples,
            records: i.history.records.iter().cloned().collect(),
            data_directory: self.data_dir.display().to_string(),
            persistence_error: i.persistence_error.clone(),
        }
    }
    fn persist(&self, inner: &mut Inner) {
        if let Err(e) = atomic_json(&self.data_dir.join("activity.json"), &inner.history) {
            inner.persistence_error = Some(format!("No se pudo guardar el registro: {e}"));
        }
    }
    fn add_record(&self, source: &str, status: &str, reason: &str, before: Option<u64>) -> u64 {
        let mut i = self.inner.lock().unwrap();
        let id = now_ms().max(i.history.records.front().map(|r| r.id + 1).unwrap_or(0));
        i.history.records.push_front(Record {
            id,
            timestamp: now_ms(),
            source: source.into(),
            status: status.into(),
            reason: reason.into(),
            before_mb: before,
            after_mb: None,
            after_60s_mb: None,
            measured_at: None,
        });
        while i.history.records.len() > 100 {
            i.history.records.pop_back();
        }
        self.persist(&mut i);
        id
    }
}

#[derive(Clone, serde::Serialize)]
pub struct Snapshot {
    system: SystemInfo,
    processes: Vec<ProcessInfo>,
    anomalies: Vec<AnomalyAlert>,
    disks: Vec<DiskHealth>,
}
pub fn publish(app: &tauri::AppHandle) {
    let _ = app.emit("runtime-status", app.state::<Engine>().status());
}
#[tauri::command]
pub fn get_runtime_status(engine: tauri::State<Engine>) -> Status {
    engine.status()
}
#[tauri::command]
pub fn get_snapshot(state: tauri::State<AppState>) -> Option<Snapshot> {
    state.snapshot.lock().unwrap().clone()
}
#[tauri::command]
pub fn save_settings(
    app: tauri::AppHandle,
    engine: tauri::State<Engine>,
    settings: Settings,
) -> Result<Status, String> {
    settings.validate()?;
    let mut i = engine.inner.lock().unwrap();
    if settings.start_with_windows != i.settings.start_with_windows {
        crate::privileged::set_autostart(settings.start_with_windows)?;
    }
    if let Err(e) = atomic_json(&engine.data_dir.join("settings.json"), &settings) {
        let _ = crate::privileged::set_autostart(i.settings.start_with_windows);
        return Err(e);
    }
    i.next_check = if settings.automation_enabled && !i.paused {
        Some(now_ms() + settings.interval_minutes as u64 * 60_000)
    } else {
        None
    };
    i.high_samples = 0;
    i.settings = settings;
    drop(i);
    publish(&app);
    Ok(engine.status())
}
#[tauri::command]
pub fn set_automation_paused(
    app: tauri::AppHandle,
    engine: tauri::State<Engine>,
    paused: bool,
) -> Status {
    let mut i = engine.inner.lock().unwrap();
    i.paused = paused;
    i.history.paused = paused;
    i.high_samples = 0;
    i.next_check = if !paused && i.settings.automation_enabled {
        Some(now_ms() + i.settings.interval_minutes as u64 * 60_000)
    } else {
        None
    };
    engine.persist(&mut i);
    drop(i);
    publish(&app);
    engine.status()
}
#[tauri::command]
pub async fn configure_helper(app: tauri::AppHandle, install: bool) -> Result<Status, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::privileged::configure(install)?;
        let status = crate::privileged::task("status").unwrap_or_else(|_| "missing".into());
        app.state::<Engine>().inner.lock().unwrap().helper_status = status;
        publish(&app);
        Ok(app.state::<Engine>().status())
    })
    .await
    .map_err(|e| e.to_string())?
}
pub fn notify(app: &tauri::AppHandle, message: &str) {
    if app
        .state::<Engine>()
        .inner
        .lock()
        .unwrap()
        .settings
        .notifications
    {
        let _ = app
            .notification()
            .builder()
            .title("AppOptimización")
            .body(message)
            .show();
    }
}
fn used_memory(app: &tauri::AppHandle) -> u64 {
    let state = app.state::<AppState>();
    let mut sys = state.sys.lock().unwrap();
    sys.refresh_memory();
    sys.used_memory() / 1024 / 1024
}

pub fn run_memory(app: &tauri::AppHandle, automatic: bool) -> Result<crate::FreeRamResult, String> {
    let engine = app.state::<Engine>();
    if automatic {
        let inner = engine.inner.lock().unwrap();
        if !inner.settings.automation_enabled || inner.paused {
            drop(inner);
            engine.add_record(
                "automatic",
                "skipped",
                "Se desactivó o pausó la automatización antes de iniciar.",
                None,
            );
            publish(app);
            return Err("La automatización está desactivada o pausada.".into());
        }
    }
    if engine
        .busy
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        if automatic {
            engine.add_record(
                "automatic",
                "skipped",
                "Otra ejecución comenzó antes de poder iniciar.",
                None,
            );
            publish(app);
        }
        return Err("Ya hay una liberación en curso.".into());
    }
    struct Busy<'a>(&'a AtomicBool);
    impl Drop for Busy<'_> {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    let _busy = Busy(&engine.busy);
    let before = used_memory(app);
    let source = if automatic { "automatic" } else { "manual" };
    {
        let mut i = engine.inner.lock().unwrap();
        for r in &mut i.history.records {
            if r.status == "measuring" {
                r.status = "incomplete".into();
                r.reason = "Otra liberación impidió aislar la variación a los 60 segundos.".into();
            }
        }
    }
    let id = engine.add_record(source, "running", "Liberación iniciada.", Some(before));
    {
        let mut i = engine.inner.lock().unwrap();
        i.history.last_attempt = Some(now_ms());
        engine.persist(&mut i);
    }
    publish(app);
    let operation = if crate::is_elevated() {
        crate::perform_memory_release(|p| {
            let _ = app.emit("free-ram-progress", p);
        })
    } else if engine.inner.lock().unwrap().helper_status == "ready" {
        crate::privileged::task("run").map(|_| ())
    } else if automatic {
        Err("No hay un helper autorizado. La automatización solo avisa.".into())
    } else {
        crate::run_manual_elevated()
    };
    match operation {
        Err(error) => {
            let after = used_memory(app);
            let mut i = engine.inner.lock().unwrap();
            if let Some(r) = i.history.records.iter_mut().find(|r| r.id == id) {
                r.status = "failed".into();
                r.reason = error.clone();
                r.after_mb = Some(after);
            }
            engine.persist(&mut i);
            drop(i);
            drop(_busy);
            publish(app);
            Err(error)
        }
        Ok(()) => {
            let after = used_memory(app);
            let mut i = engine.inner.lock().unwrap();
            if let Some(r) = i.history.records.iter_mut().find(|r| r.id == id) {
                r.after_mb = Some(after);
                r.status = "measuring".into();
                r.reason = "Pendiente de medición a los 60 segundos.".into();
            }
            engine.persist(&mut i);
            drop(i);
            drop(_busy);
            publish(app);
            let difference = before as i64 - after as i64;
            let message = if difference >= 0 {
                format!("La memoria en uso bajó aproximadamente {difference} MB.")
            } else {
                "La operación terminó sin una reducción observable de la memoria en uso.".into()
            };
            notify(app, &message);
            let app = app.clone();
            std::thread::spawn(move || {
                let start = now_ms();
                std::thread::sleep(Duration::from_secs(60));
                let measured_at = now_ms();
                let after_60 = used_memory(&app);
                let engine = app.state::<Engine>();
                let mut i = engine.inner.lock().unwrap();
                if let Some(r) = i
                    .history
                    .records
                    .iter_mut()
                    .find(|r| r.id == id && r.status == "measuring")
                {
                    if measured_at < start
                        || !(55_000..=75_000).contains(&measured_at.saturating_sub(start))
                    {
                        r.status = "incomplete".into();
                        r.reason = "La suspensión o demora impidió medir a los 60 segundos.".into();
                    } else {
                        r.after_60s_mb = Some(after_60);
                        r.measured_at = Some(measured_at);
                        r.status = "completed".into();
                        r.reason = "Medición completa. La variación posterior incluye actividad de otras aplicaciones.".into();
                    }
                }
                engine.persist(&mut i);
                drop(i);
                publish(&app);
            });
            Ok(crate::FreeRamResult {
                message,
                freed_mb: difference,
                after_mb: after,
            })
        }
    }
}

// Pure policy, tested independently of Windows memory operations.
fn skip_reason(
    settings: &Settings,
    high: u32,
    last_attempt: Option<u64>,
    now: u64,
    busy: bool,
) -> Option<&'static str> {
    if busy {
        return Some("Ya hay una ejecución en curso.");
    }
    if let Some(last) = last_attempt {
        if now.saturating_sub(last) < settings.cooldown_minutes as u64 * 60_000 {
            return Some("Se mantiene el tiempo de espera entre ejecuciones.");
        }
    }
    if high < settings.consecutive_samples {
        return Some("El umbral de RAM no se sostuvo durante suficientes muestras.");
    }
    None
}

pub fn start(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let helper = crate::privileged::task("status").unwrap_or_else(|_| "missing".into());
        app.state::<Engine>().inner.lock().unwrap().helper_status = helper;
        publish(&app);
        let mut last_sample = 0u64;
        let mut last_tick = now_ms();
        let mut visible_before = false;
        let mut disks = Vec::new();
        let mut last_disk = Instant::now() - Duration::from_secs(60);
        loop {
            let now = now_ms();
            let engine = app.state::<Engine>();
            if now < last_tick || now.saturating_sub(last_tick) > 5_000 {
                last_sample = 0;
                let mut i = engine.inner.lock().unwrap();
                i.high_samples = 0;
                i.next_check = if i.settings.automation_enabled && !i.paused {
                    Some(now + i.settings.interval_minutes as u64 * 60_000)
                } else {
                    None
                };
                drop(i);
                app.state::<AppState>().history.lock().unwrap().clear();
                engine.add_record(
                    "automatic",
                    "skipped",
                    "Se reprogramó la comprobación tras suspensión o cambio del reloj.",
                    None,
                );
                publish(&app);
            }
            last_tick = now;
            let visible = app
                .get_webview_window("main")
                .map(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
                .unwrap_or(false);
            if now.saturating_sub(last_sample) >= if visible { 2000 } else { 15000 }
                || visible != visible_before
            {
                if visible != visible_before {
                    app.state::<AppState>().history.lock().unwrap().clear();
                }
                visible_before = visible;
                last_sample = now;
                let state = app.state::<AppState>();
                {
                    let mut sys = state.sys.lock().unwrap();
                    if visible {
                        sys.refresh_all();
                    } else {
                        sys.refresh_memory();
                        sys.refresh_cpu_usage();
                    }
                }
                let info = crate::get_system_info(app.state());
                let mut i = engine.inner.lock().unwrap();
                let percent = if info.total_ram_mb > 0 {
                    info.used_ram_mb as f64 * 100.0 / info.total_ram_mb as f64
                } else {
                    0.0
                };
                i.high_samples = if percent >= i.settings.threshold_percent as f64 {
                    i.high_samples
                        .saturating_add(1)
                        .min(i.settings.consecutive_samples)
                } else {
                    0
                };
                drop(i);
                if visible {
                    if last_disk.elapsed() >= Duration::from_secs(30) {
                        disks = crate::get_disk_health();
                        last_disk = Instant::now();
                    }
                    let snapshot = Snapshot {
                        system: info,
                        processes: crate::get_processes(app.state()),
                        anomalies: crate::get_anomalies(app.state()),
                        disks: disks.clone(),
                    };
                    *state.snapshot.lock().unwrap() = Some(snapshot.clone());
                    let _ = app.emit("system-snapshot", snapshot);
                    publish(&app);
                }
            }
            let due = {
                let mut i = engine.inner.lock().unwrap();
                if i.settings.automation_enabled
                    && !i.paused
                    && i.next_check.is_some_and(|t| now >= t)
                {
                    i.next_check = Some(now + i.settings.interval_minutes as u64 * 60_000);
                    Some(
                        skip_reason(
                            &i.settings,
                            i.high_samples,
                            i.history.last_attempt,
                            now,
                            engine.busy.load(Ordering::SeqCst),
                        )
                        .map(str::to_string),
                    )
                } else {
                    None
                }
            };
            if let Some(reason) = due {
                if let Some(reason) = reason {
                    engine.add_record("automatic", "skipped", &reason, None);
                } else if !crate::is_elevated()
                    && engine.inner.lock().unwrap().helper_status != "ready"
                {
                    engine.add_record("automatic", "skipped", "La condición se cumplió, pero falta autorizar el helper. No se modificó la memoria.", None);
                    notify(&app, "La RAM superó el umbral configurado. Autoriza el helper en Ajustes para permitir la liberación automática.");
                } else {
                    let app = app.clone();
                    std::thread::spawn(move || {
                        if let Err(e) = run_memory(&app, true) {
                            notify(&app, &e);
                        }
                    });
                }
                publish(&app);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_existing_data_and_uses_user_folder_for_new_installations() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "test-data-directory-{}-{}",
                std::process::id(),
                now_ms()
            ));
        let legacy = root.join("existing-user");
        let standard = root.join("local-app-data");
        fs::create_dir_all(&legacy).unwrap();
        assert_eq!(
            select_data_directory(legacy.clone(), standard.clone()),
            legacy
        );
        assert_eq!(
            select_data_directory(root.join("another-user"), standard.clone()),
            standard
        );
        fs::remove_dir(&legacy).unwrap();
        assert_eq!(select_data_directory(legacy, standard.clone()), standard);
        fs::remove_dir(&root).unwrap();
    }
    #[test]
    fn automation_is_opt_in_and_validated() {
        let mut s = Settings::default();
        assert!(!s.automation_enabled);
        assert!(s.validate().is_ok());
        s.interval_minutes = 1;
        assert!(s.validate().is_err());
        s.interval_minutes = 30;
        s.threshold_percent = 101;
        assert!(s.validate().is_err());
    }
    #[test]
    fn policy_requires_sustained_pressure_cooldown_and_exclusion() {
        let s = Settings::default();
        let now = 10_000_000;
        assert!(skip_reason(&s, 2, None, now, false).is_some());
        assert!(skip_reason(&s, 3, Some(now - 100), now, false).is_some());
        assert!(skip_reason(&s, 3, None, now, true).is_some());
        assert!(skip_reason(&s, 3, Some(now - 3_600_000), now, false).is_none());
        assert!(skip_reason(&s, 3, Some(now + 100), now, false).is_some());
    }
}
