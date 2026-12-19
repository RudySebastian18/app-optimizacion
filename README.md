# AppOptimización

Aplicación de escritorio para Windows que monitorea el sistema en tiempo real y ofrece herramientas de optimización: liberación de memoria (manual y automática opcional), gestión de procesos e inicio, limpieza de archivos temporales, análisis de disco y detección de anomalías. Desde la v3.0 sigue funcionando en segundo plano desde la bandeja del sistema.

Construida con **Tauri + Rust + React/TypeScript**, usando las mismas APIs internas de Windows que herramientas como Sysinternals RAMMap para la liberación de memoria.

![Versión](https://img.shields.io/github/v/release/RudySebastian18/app-optimizacion)
![Plataforma](https://img.shields.io/badge/plataforma-Windows-blue)

---

## Capturas de pantalla


<img width="799" height="629" alt="image" src="https://github.com/user-attachments/assets/1f08bd65-f625-42d1-90d8-50f68000e509" />
<img width="1679" height="1049" alt="image" src="https://github.com/user-attachments/assets/a25cd7b3-925e-4260-8b3a-b1facc243799" />
<img width="1679" height="626" alt="image" src="https://github.com/user-attachments/assets/6d847c28-5fa1-40b8-910e-3facd7f5c800" />

<!-- Agrega aquí una captura de Ajustes → Liberación automática de memoria (sin rutas personales ni SID visibles). -->

---

## Funciones

### Monitoreo en tiempo real
- Medidores de RAM y CPU actualizados cada 2 segundos con la ventana visible (el muestreo se reduce cuando la app está oculta)
- Lista de procesos activos, ordenable por nombre, RAM o CPU
- Cierre de procesos con protección de procesos críticos del sistema (no permite cerrar `explorer.exe`, `csrss.exe`, etc.)

### Liberación de memoria
- Vacía working sets, escribe páginas modificadas a disco y purga la caché standby: el mismo mecanismo de bajo nivel (`NtSetSystemInformation`) que usa RAMMap
- Progreso visible en tiempo real mientras se ejecuta
- Cada liberación se mide: memoria antes, justo después y **60 segundos más tarde**

### Segundo plano y bandeja del sistema *(nuevo en v3.0)*
- Al cerrar la ventana, la app sigue activa en la bandeja (la primera vez te avisa)
- Menú de la bandeja: **Abrir**, **Pausar / reanudar automatización** y **Salir**
- Notificaciones nativas de Windows
- Opción de iniciar con Windows en segundo plano (desactivada por defecto)
- Instancia única: abrir la app por segunda vez trae la ventana existente al frente

### Liberación automática de memoria, opcional *(nuevo en v3.0)*
Desactivada de inicio. Si la activas, la app solo intenta liberar memoria cuando se cumplen todas estas condiciones:
- Llega el momento de revisión (intervalo configurable)
- El uso de RAM supera el umbral que elijas
- Se mantiene alto durante varias comprobaciones seguidas
- Pasó el tiempo de espera desde el último intento

Cada decisión, incluidas las omitidas y su motivo, queda en un registro de actividad. Si el equipo se suspende o cambia el reloj, la revisión se reprograma en vez de acumular ejecuciones.

### Gestión de inicio de Windows
- Lista los programas configurados para iniciar con Windows (`HKCU` y `HKLM`)
- Activa/desactiva cualquiera sin desinstalarlo: las entradas desactivadas se guardan para poder reactivarlas después

### Limpieza de archivos temporales
- Escanea y limpia temporales del usuario y de Windows
- Solo acepta categorías conocidas (la interfaz envía un identificador, nunca una ruta) y no sigue enlaces ni junctions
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

## Seguridad del permiso automático

La app **no se ejecuta como administrador**. Para liberar memoria sin pedir confirmación en cada ocasión, puedes conceder un permiso (Ajustes → **Dar permiso…**), que registra **una tarea programada** con estas características:

- Ejecuta únicamente `appoptimizacion.exe --free-ram`, sin argumentos variables
- Sin disparadores: solo se inicia a petición de tu propia cuenta
- Solo SYSTEM y los administradores pueden modificarla; tu cuenta solo puede leerla y ejecutarla
- Solo se concede desde la versión instalada (la ruta debe coincidir con la registrada por el instalador en `HKLM`), desde una carpeta que solo administradores puedan modificar (Archivos de programa) y con una cuenta administradora
- El ejecutable y la tarea se vuelven a validar en **cada** ejecución
- El script de validación tiene pruebas propias (`scripts/test-helper-permissions.ps1`)

---

## Una nota honesta sobre el rendimiento

Liberar memoria vacía caché que Windows mantiene a propósito para abrir programas más rápido. Tener menos memoria en uso no significa necesariamente un equipo más rápido.

En mis mediciones (8 liberaciones manuales en mi equipo), un minuto después parte de lo liberado ya había vuelto a ocuparse: entre el 12 % y el 41 %, típicamente cerca de una quinta parte. Por eso la función automática es opcional, conservadora y deja registro de cada resultado.

---

## Stack técnico

| Capa | Tecnología |
|---|---|
| Framework de escritorio | [Tauri 2](https://tauri.app) |
| Backend | Rust |
| Frontend | React + TypeScript |
| Crates clave | `sysinfo`, `winreg`, `windows-rs`, `jwalk`, `rayon`, `tauri-plugin-notification` |
| Permiso automático | Programador de tareas de Windows (script PowerShell embebido en el ejecutable) |
| Instalador | MSI (WiX) |
| Tipografía | IBM Plex Mono / IBM Plex Sans |

**Por qué Tauri en vez de Electron:** Tauri usa el motor WebView2 ya incluido en Windows en vez de empaquetar un navegador completo, resultando en binarios de unos pocos MB en vez de cientos, relevante para una app cuyo propósito es *reducir* el consumo de recursos, no sumarse al problema.

---

## Descarga

Instaladores disponibles en la sección [**Releases**](../../releases):

- [**v3.0.0**](../../releases/tag/v3.0.0): última versión, con segundo plano, bandeja y liberación automática opcional
- [v2.0.0](../../releases/tag/v2.0.0): análisis de disco, anomalías, salud del sistema
- [v1.0.0](../../releases/tag/v1.0.0): MVP original

### Instalación
1. Descarga el `.msi` de la última versión.
2. Instálalo en la ruta por defecto (`C:\Program Files\...`).
3. Para la liberación automática: **Ajustes → Dar permiso…** (requiere una cuenta administradora).

Los ajustes y el registro de actividad se guardan en `%LOCALAPPDATA%\AppOptimizacion` y se conservan al desinstalar.

> ⚠️ **Nota sobre antivirus:** el instalador no está firmado con un certificado de firma de código, así que Windows SmartScreen o tu antivirus pueden mostrar una advertencia. Además, la app usa APIs internas de Windows (las mismas que utilizan herramientas legítimas como RAMMap) para liberar memoria. El código fuente es público en este repositorio para quien quiera auditarlo.

---

## Desarrollo local

### Requisitos
- [Rust](https://rustup.rs) (edición 2021+)
- [Node.js](https://nodejs.org) (LTS)
- Microsoft C++ Build Tools (Windows)

### Ejecutar en desarrollo

```bash
npm install
npm run tauri dev
```

> En modo desarrollo no se puede conceder el permiso automático: la validación exige la copia instalada por el instalador.

### Build de producción

```bash
npm run tauri build
```

El instalador se genera en `src-tauri/target/release/bundle/msi/`.

### Pruebas

```bash
# Validación del permiso (datos simulados, no modifica el sistema)
powershell -NoProfile -File .\scripts\test-helper-permissions.ps1

# Pruebas de Rust
cd src-tauri
cargo test
```

---

## Estructura del proyecto

```
├── src/                         # Frontend React + TypeScript
├── scripts/
│   └── test-helper-permissions.ps1   # Pruebas de la validación del helper
└── src-tauri/
    ├── scripts/
    │   └── helper.ps1           # Tarea programada del permiso automático
    └── src/
        ├── lib.rs               # Comandos y arranque
        ├── runtime.rs           # Automatización, ajustes y registro de actividad
        ├── privileged.rs        # Helper, bloqueos e instancia única
        ├── cleaning.rs          # Limpieza de temporales
        └── startup.rs           # Programas de inicio
```

---

## Historial de versiones

- **v3.0.0**: segundo plano y bandeja, liberación automática opcional con medición, ajustes y registro de actividad, permiso mediante tarea programada validada
- **v2.0.0**: analizador de espacio en disco, detección de anomalías, puntaje de salud del sistema
- **v1.0.0**: MVP con monitor de sistema, liberación de RAM, gestión de inicio y limpieza de temporales

---

## Autor

Rudy Sebastián — [GitHub](https://github.com/RudySebastian18)