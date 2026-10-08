# AppOptimización

Aplicación de escritorio para Windows que monitorea el sistema en tiempo real y ofrece herramientas de optimización — liberación de memoria, gestión de procesos e inicio, limpieza de archivos temporales, análisis de disco y detección de anomalías.

Construida con **Tauri + Rust + React/TypeScript**, usando las mismas APIs internas de Windows que herramientas como Sysinternals RAMMap para la liberación de memoria.

![Versión](https://img.shields.io/github/v/release/RudySebastian18/app-optimizacion)
![Plataforma](https://img.shields.io/badge/plataforma-Windows-blue)

---

## Capturas de pantalla


<img width="799" height="629" alt="image" src="https://github.com/user-attachments/assets/1f08bd65-f625-42d1-90d8-50f68000e509" />
<img width="1679" height="1049" alt="image" src="https://github.com/user-attachments/assets/a25cd7b3-925e-4260-8b3a-b1facc243799" />
<img width="1679" height="626" alt="image" src="https://github.com/user-attachments/assets/6d847c28-5fa1-40b8-910e-3facd7f5c800" />


---

## Funciones

### Monitoreo en tiempo real
- Medidores de RAM y CPU actualizados cada 2 segundos
- Lista de procesos activos, ordenable por nombre, RAM o CPU
- Cierre de procesos con protección de procesos críticos del sistema (no permite cerrar `explorer.exe`, `csrss.exe`, etc.)

### Liberación de memoria
- Vacía working sets, escribe páginas modificadas a disco y purga la caché standby — el mismo mecanismo de bajo nivel (`NtSetSystemInformation`) que usa RAMMap
- Progreso visible en tiempo real mientras se ejecuta

### Gestión de inicio de Windows
- Lista los programas configurados para iniciar con Windows (`HKCU` y `HKLM`)
- Activa/desactiva cualquiera sin desinstalarlo — las entradas desactivadas se guardan para poder reactivarlas después

### Limpieza de archivos temporales
- Escanea y limpia temporales del usuario y del sistema (`%TEMP%`, `C:\Windows\Temp`)
- Omite archivos en uso en vez de fallar la operación completa

### Analizador de espacio en disco
- Navegación por carpetas con tamaños calculados en paralelo (vía `jwalk`)
- Protección contra bucles infinitos por symlinks/junctions de Windows
- Caché en memoria para no recalcular carpetas ya visitadas

### Detección de anomalías
- Compara el consumo de CPU/RAM de cada proceso contra su propio historial reciente (no contra otros procesos)
- Marca alertas de severidad "atención" o "crítico" cuando un proceso se sale de su comportamiento habitual

### Puntaje de salud del sistema
- Resumen ponderado (0-100) de RAM, CPU, disco, anomalías activas y programas de inicio
- Desglose visual por factor, actualizado en vivo

---

## Stack técnico

| Capa | Tecnología |
|---|---|
| Framework de escritorio | [Tauri 2](https://tauri.app) |
| Backend | Rust |
| Frontend | React + TypeScript |
| Crates clave | `sysinfo`, `winreg`, `windows-rs`, `jwalk` |
| Tipografía | IBM Plex Mono / IBM Plex Sans |

**Por qué Tauri en vez de Electron:** Tauri usa el motor WebView2 ya incluido en Windows en vez de empaquetar un navegador completo, resultando en binarios de un par de decenas de MB en vez de cientos — relevante para una app cuyo propósito es *reducir* el consumo de recursos, no sumarse al problema.

---

## Descarga

Instaladores disponibles en la sección [**Releases**](../../releases):

- [**v2.0.0**](../../releases/tag/v2.0.0) — última versión: análisis de disco, anomalías, salud del sistema
- [v1.0.0](../../releases/tag/v1.0.0) — MVP original: monitoreo, liberación de RAM, inicio, temporales

> ⚠️ **Nota sobre antivirus:** el instalador puede disparar una alerta de Windows Defender/SmartScreen o de tu antivirus. Esto es esperado para software independiente sin certificado de firma de código, y ocurre porque la app usa APIs internas de Windows (las mismas que utilizan herramientas legítimas como RAMMap) para liberar memoria. El código fuente es público en este repositorio para quien quiera auditarlo.

---

## Desarrollo local

### Requisitos
- [Rust](https://rustup.rs) (edición 2021+)
- [Node.js](https://nodejs.org) (LTS)
- Microsoft C++ Build Tools (Windows)

### Instalación

```bash
npm install
npm run tauri dev
```

> La app solicita permisos de administrador únicamente al usar funciones que lo requieren (liberar RAM, cambiar programas de inicio, limpiar temporales del sistema) — no al abrir.

### Build de producción

```bash
npm run tauri build
```

El instalador se genera en `src-tauri/target/release/bundle/msi/`.

---

## Estructura del proyecto

<img width="542" height="297" alt="image" src="https://github.com/user-attachments/assets/628f7957-66b7-4e30-a6ea-2c7cd0250fa3" />


---

## Historial de versiones

- **v2.0.0** — Analizador de espacio en disco, detección de anomalías, puntaje de salud del sistema
- **v1.0.0** — MVP: monitor de sistema, liberación de RAM, gestión de inicio, limpieza de temporales

---

## Autor

Rudy Sebastián — [GitHub](https://github.com/RudySebastian18)
