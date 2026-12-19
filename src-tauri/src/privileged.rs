use std::{os::windows::process::CommandExt, process::Command};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
};

pub fn powershell(script: &str) -> Result<String, String> {
    let script = format!("[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); $ErrorActionPreference='Stop';\n{script}");
    let output = Command::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &script,
        ])
        .creation_flags(0x08000000)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}
fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}
pub fn user_sid() -> Result<String, String> {
    let sid = powershell("[System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value")?;
    if !sid.starts_with("S-1-")
        || !sid
            .chars()
            .all(|c| c.is_ascii_digit() || c == 'S' || c == '-')
    {
        return Err("Identidad de Windows no válida.".into());
    }
    Ok(sid)
}
pub fn task(operation: &str) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    powershell(&format!(
        "$operation = {}; $exePath = {};\n{}",
        quote(operation),
        quote(&exe.to_string_lossy()),
        include_str!("../scripts/helper.ps1")
    ))
}
pub fn configure(install: bool) -> Result<(), String> {
    if install {
        task("validate")?;
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let arg = if install {
        "--install-helper"
    } else {
        "--remove-helper"
    };
    powershell(&format!("$ErrorActionPreference='Stop'; $p=Start-Process -FilePath {} -ArgumentList {} -Verb RunAs -WindowStyle Hidden -Wait -PassThru; if ($p.ExitCode -ne 0) {{ throw 'No se pudo configurar el helper. Comprueba la ruta de instalación y que uses la misma cuenta administradora.' }}", quote(&exe.to_string_lossy()), quote(arg)))?;
    if install && task("status")? != "ready" {
        return Err(
            "El helper no se registró para esta cuenta. No uses credenciales de otro usuario."
                .into(),
        );
    }
    Ok(())
}

// Process-independent guard shared by GUI, CLI and scheduled helper.
pub struct MemoryGuard(HANDLE);
impl MemoryGuard {
    pub fn acquire() -> Result<Self, String> {
        let name: Vec<u16> = "Global\\AppOptimizacion-FreeRam-v3"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }
            .map_err(|e| e.to_string())?;
        let result = unsafe { WaitForSingleObject(handle, 0) }.0;
        if result != 0 && result != 0x80 {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err("Ya hay otra liberación en curso o no se pudo adquirir el bloqueo.".into());
        }
        Ok(Self(handle))
    }
}
impl Drop for MemoryGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn app_instance() -> Result<Option<MemoryGuard>, String> {
    let sid = user_sid()?;
    let name: Vec<u16> = format!("Local\\AppOptimizacion-v3-{sid}")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let handle =
        unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }.map_err(|e| e.to_string())?;
    let result = unsafe { WaitForSingleObject(handle, 0) }.0;
    if result == 0 || result == 0x80 {
        return Ok(Some(MemoryGuard(handle)));
    }
    unsafe {
        let _ = CloseHandle(handle);
        use windows::Win32::UI::WindowsAndMessaging::{
            FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
        };
        let title: Vec<u16> = "AppOptimización 3.0"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        if let Ok(window) = FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) {
            let _ = ShowWindow(window, SW_RESTORE);
            let _ = SetForegroundWindow(window);
        }
    }
    Ok(None)
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .map_err(|e| e.to_string())?;
    if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        key.set_value(
            "AppOptimizacionV3",
            &format!("\"{}\" --background", exe.display()),
        )
        .map_err(|e| e.to_string())?;
    } else if let Err(e) = key.delete_value("AppOptimizacionV3") {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(e.to_string());
        }
    }
    Ok(())
}
