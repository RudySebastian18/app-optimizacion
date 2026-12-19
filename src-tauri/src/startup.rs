use winreg::{
    enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_SZ},
    RegKey, RegValue,
};
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const BACKUP: &str = r"Software\AppOptimizacion\DisabledStartupV3";
const LEGACY: &str = r"Software\AppOptimizacion\DisabledStartup";

#[derive(Clone, serde::Serialize)]
pub struct StartupProgram {
    pub name: String,
    pub command: String,
    pub location: String,
    pub enabled: bool,
}

fn root(location: &str) -> Result<RegKey, String> {
    match location {
        "HKCU" => Ok(RegKey::predef(HKEY_CURRENT_USER)),
        "HKLM" => Ok(RegKey::predef(HKEY_LOCAL_MACHINE)),
        _ => Err("Origen de inicio no válido.".into()),
    }
}
fn backup_id(location: &str, name: &str) -> String {
    format!(
        "{}-{}",
        location,
        name.as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    )
}
fn text(value: &RegValue) -> String {
    value.to_string()
}
fn backup_value(name: &str, location: &str) -> Result<(RegKey, RegValue<'static>), String> {
    let hkcu = root("HKCU")?;
    if let Ok(key) = hkcu.open_subkey(format!(r"{}\{}", BACKUP, backup_id(location, name))) {
        let value = key.get_raw_value("value").map_err(|e| e.to_string())?;
        return Ok((key, value));
    }
    // Read old backups without mixing entries from different hives.
    if name.contains(['\\', '/']) {
        return Err("No se encontró el respaldo.".into());
    }
    let key = hkcu
        .open_subkey(format!(r"{LEGACY}\{name}"))
        .map_err(|e| e.to_string())?;
    if key
        .get_value::<String, _>("location")
        .map_err(|e| e.to_string())?
        != location
    {
        return Err("El respaldo pertenece a otro origen.".into());
    }
    let command: String = key.get_value("command").map_err(|e| e.to_string())?;
    Ok((
        key,
        RegValue {
            bytes: command
                .encode_utf16()
                .chain(Some(0))
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
                .into(),
            vtype: REG_SZ,
        },
    ))
}

#[tauri::command]
pub fn get_startup_programs() -> Vec<StartupProgram> {
    let mut result = Vec::new();
    for location in ["HKCU", "HKLM"] {
        if let Ok(key) = root(location).and_then(|r| r.open_subkey(RUN).map_err(|e| e.to_string()))
        {
            for (name, value) in key.enum_values().filter_map(Result::ok) {
                result.push(StartupProgram {
                    name,
                    command: text(&value),
                    location: location.into(),
                    enabled: true,
                });
            }
        }
    }
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    for path in [BACKUP, LEGACY] {
        if let Ok(parent) = hkcu.open_subkey(path) {
            for id in parent.enum_keys().filter_map(Result::ok) {
                if let Ok(key) = parent.open_subkey(&id) {
                    let name = if path == LEGACY {
                        id
                    } else {
                        match key.get_value::<String, _>("name") {
                            Ok(n) => n,
                            Err(_) => continue,
                        }
                    };
                    let location = match key.get_value::<String, _>("location") {
                        Ok(l) if l == "HKCU" || l == "HKLM" => l,
                        _ => continue,
                    };
                    if result
                        .iter()
                        .any(|p| p.location == location && p.name.eq_ignore_ascii_case(&name))
                    {
                        continue;
                    }
                    if let Ok((_, value)) = backup_value(&name, &location) {
                        result.push(StartupProgram {
                            name,
                            command: text(&value),
                            location,
                            enabled: false,
                        });
                    }
                }
            }
        }
    }
    result.sort_by_key(|p| (p.name.to_lowercase(), p.location.clone()));
    result
}

#[tauri::command]
pub fn toggle_startup_program(name: String, location: String, enable: bool) -> Result<(), String> {
    if name.is_empty() {
        return Err("Nombre de entrada no válido.".into());
    }
    let root = root(&location)?;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    // Opening the destination for writing before touching the backup avoids false success.
    let run = root
        .open_subkey_with_flags(RUN, KEY_READ | KEY_WRITE)
        .map_err(|e| {
            format!(
                "No se puede modificar {location}. Las entradas HKLM requieren administrador: {e}"
            )
        })?;
    if enable {
        let (_, value) = backup_value(&name, &location)?;
        if run.get_raw_value(&name).is_ok() {
            return Err("La entrada ya existe. Actualiza la lista antes de continuar.".into());
        }
        run.set_raw_value(&name, &value)
            .map_err(|e| e.to_string())?;
        if let Ok(parent) = hkcu.open_subkey_with_flags(BACKUP, KEY_READ | KEY_WRITE) {
            if let Err(e) = parent.delete_subkey_all(backup_id(&location, &name)) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    return Err(format!(
                        "Entrada restaurada; no se pudo quitar el respaldo: {e}"
                    ));
                }
            }
        }
        if !name.contains(['\\', '/']) {
            if let Ok(parent) = hkcu.open_subkey_with_flags(LEGACY, KEY_READ | KEY_WRITE) {
                if let Ok(old) = parent.open_subkey(&name) {
                    if old.get_value::<String, _>("location").ok().as_deref() == Some(&location) {
                        parent.delete_subkey_all(&name).map_err(|e| {
                            format!(
                                "Entrada restaurada; no se pudo quitar el respaldo antiguo: {e}"
                            )
                        })?;
                    }
                }
            }
        }
    } else {
        // The command is read from Windows, never supplied by the webview.
        let value = run.get_raw_value(&name).map_err(|e| e.to_string())?;
        let (parent, _) = hkcu.create_subkey(BACKUP).map_err(|e| e.to_string())?;
        let (key, _) = parent
            .create_subkey(backup_id(&location, &name))
            .map_err(|e| e.to_string())?;
        key.set_value("name", &name).map_err(|e| e.to_string())?;
        key.set_value("location", &location)
            .map_err(|e| e.to_string())?;
        key.set_raw_value("value", &value)
            .map_err(|e| e.to_string())?;
        run.delete_value(&name)
            .map_err(|e| format!("No se desactivó la entrada; se conserva el respaldo: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_are_collision_free_across_hives_and_separators() {
        assert_ne!(backup_id("HKCU", "App"), backup_id("HKLM", "App"));
        assert!(!backup_id("HKCU", r"A\B").contains('\\'));
        assert_ne!(backup_id("HKCU", r"A\B"), backup_id("HKCU", "AB"));
        assert!(root("HKCR").is_err());
    }
}
