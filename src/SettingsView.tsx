import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { dateLabel } from "./runtimeTypes";
import type { ActivityRecord, RuntimeStatus, Settings } from "./runtimeTypes";

const INTERVALS = [15, 30, 60, 120];
const ACTIVITY_LABELS: Record<string, string> = {
  skipped: "Revisión sin liberar memoria", running: "Liberando memoria",
  failed: "No se pudo completar", measuring: "Comprobando el resultado",
  completed: "Liberación completada", incomplete: "Comprobación incompleta",
  interrupted: "Operación interrumpida",
};

function activityDescription(record: ActivityRecord): string {
  if (record.status === "skipped") {
    if (/umbral|muestras/i.test(record.reason)) return "La memoria no se mantuvo alta. No fue necesario actuar.";
    if (/espera entre/i.test(record.reason)) return "Todavía es pronto para volver a liberar memoria.";
    if (/suspensión|reprogram/i.test(record.reason)) return "Se programó una nueva revisión después de un cambio en el equipo.";
    if (/helper|autorizar/i.test(record.reason)) return "Falta dar permiso para liberar memoria automáticamente.";
    if (/paus|desactiv/i.test(record.reason)) return "La liberación automática estaba pausada o apagada.";
    if (/otra|curso/i.test(record.reason)) return "Ya había otra liberación en marcha.";
    return "Se dejó esta revisión para más adelante.";
  }
  if (record.status === "failed") return "La liberación no pudo completarse. Puedes consultar el motivo en los detalles.";
  if (record.status === "running") return "Espera un momento mientras termina la liberación.";
  if (record.status === "interrupted") return "La app se cerró antes de confirmar el resultado.";
  if (record.status === "incomplete") return "No se pudo terminar la comprobación de memoria después de un minuto.";
  if (record.status === "measuring") return "La liberación terminó. En un minuto se comprobará cómo cambió la memoria.";
  if (record.before_mb !== null && record.after_mb !== null) {
    const difference = record.before_mb - record.after_mb;
    return difference > 0 ? `La memoria en uso bajó aproximadamente ${difference} MB.` : "La liberación terminó sin una bajada visible en la memoria en uso.";
  }
  return "La operación ha terminado.";
}

export function AutomationSummary({ status }: { status: RuntimeStatus | null }) {
  if (!status) return <p className="panel-subtext">Cargando ajustes…</p>;
  const last = status.records.find(record => record.status !== "skipped");
  return <div className="automation-summary">
    <span className="automation-state">{status.busy ? "Liberando memoria…" : !status.settings.automation_enabled ? "Liberación automática apagada" : status.paused ? "Liberación automática pausada" : "Revisión automática activada"}</span>
    {status.settings.automation_enabled && !status.paused && <span>Próxima revisión: {dateLabel(status.next_check)}</span>}
    {last && <span>Último intento de liberación: {dateLabel(last.timestamp)} · {ACTIVITY_LABELS[last.status] ?? "Consulta la actividad"}</span>}
  </div>;
}

export default function SettingsView({ status, onStatus }: { status: RuntimeStatus | null; onStatus: (status: RuntimeStatus) => void }) {
  const [draft, setDraft] = useState<Settings | null>(status?.settings ?? null);
  const [customInterval, setCustomInterval] = useState(false);
  const [pending, setPending] = useState(false);
  const [message, setMessage] = useState("");
  const [errorDetails, setErrorDetails] = useState("");
  const settingsKey = JSON.stringify(status?.settings);
  useEffect(() => {
    if (status) { setDraft(status.settings); setCustomInterval(false); }
  }, [settingsKey]);
  if (!status || !draft) return <p>Cargando ajustes…</p>;
  const usesCustomInterval = customInterval || !INTERVALS.includes(draft.interval_minutes);
  const thresholds = [...new Set([70, 80, 85, 90, 95, draft.threshold_percent])].sort((a, b) => a - b);

  function update<K extends keyof Settings>(key: K, value: Settings[K]) {
    setDraft(current => current ? { ...current, [key]: value } : current);
    setMessage(""); setErrorDetails("");
  }
  async function action(command: string, args: Record<string, unknown>) {
    setPending(true); setMessage(""); setErrorDetails("");
    try {
      onStatus(await invoke<RuntimeStatus>(command, args));
      setMessage(command === "save_settings" ? "Tus cambios se guardaron." : command === "configure_helper" ? (args.install ? "Permiso concedido." : "Permiso retirado.") : (args.paused ? "La liberación automática está pausada." : "Las revisiones vuelven a estar activadas."));
    } catch (error) {
      setMessage(command === "configure_helper" ? "No se pudo cambiar el permiso. Comprueba que usas la versión instalada y una cuenta administradora." : "No se pudieron aplicar los cambios. Inténtalo de nuevo.");
      setErrorDetails(String(error));
    } finally { setPending(false); }
  }

  return <>
    <h2 className="view-title">Ajustes</h2>
    <p className="settings-intro">Elige cómo quieres que funcione la app.</p>
    <form onSubmit={event => { event.preventDefault(); action("save_settings", { settings: draft }); }}>
      <fieldset className="panel settings-fields" disabled={pending}>
        <legend>Al abrir y cerrar la app</legend>
        <label className="check-label"><input type="checkbox" checked={draft.close_to_tray} onChange={e => update("close_to_tray", e.target.checked)} /><span>Seguir funcionando al cerrar la ventana<small>La encontrarás en el icono junto al reloj. Desde allí puedes abrirla o salir.</small></span></label>
        <label className="check-label"><input type="checkbox" checked={draft.start_with_windows} onChange={e => update("start_with_windows", e.target.checked)} /><span>Abrir la app al encender el equipo<small>Se iniciará sin abrir una ventana.</small></span></label>
        <label className="check-label"><input type="checkbox" checked={draft.notifications} onChange={e => update("notifications", e.target.checked)} /><span>Avisarme cuando termine una liberación</span></label>
      </fieldset>

      <fieldset className="panel settings-fields" disabled={pending}>
        <legend>Liberación automática de memoria</legend>
        <label className="check-label"><input type="checkbox" checked={draft.automation_enabled} onChange={e => update("automation_enabled", e.target.checked)} /><span>Dejar que la app revise y libere memoria por mí<small>Está apagado de inicio. Actívalo solo si quieres usar esta función.</small></span></label>
        <p className="panel-subtext">Si lo activas, la app solo intentará liberar memoria cuando se mantenga alta. Tener menos memoria en uso no siempre hace que el equipo vaya más rápido.</p>
        {draft.automation_enabled && <>
        <div className="settings-grid">
          <label>¿Cada cuánto revisar?
            <select disabled={!draft.automation_enabled} value={usesCustomInterval ? "custom" : String(draft.interval_minutes)} onChange={e => {
              setCustomInterval(e.target.value === "custom");
              if (e.target.value !== "custom") update("interval_minutes", Number(e.target.value));
            }}>
              {INTERVALS.map(minutes => <option value={minutes} key={minutes}>{minutes < 60 ? `Cada ${minutes} minutos` : minutes === 60 ? "Cada hora" : "Cada 2 horas"}</option>)}
              <option value="custom">Elegir otro tiempo…</option>
            </select>
          </label>
          <label>Actuar solo si la memoria llega al…
            <select disabled={!draft.automation_enabled} value={draft.threshold_percent} onChange={e => update("threshold_percent", Number(e.target.value))}>
              {thresholds.map(percent => <option value={percent} key={percent}>{percent}% de uso</option>)}
            </select>
          </label>
          {usesCustomInterval && <label>Revisar cada cuántos minutos<input type="number" min={5} max={1440} required disabled={!draft.automation_enabled} value={draft.interval_minutes} onChange={e => update("interval_minutes", Number(e.target.value))} /></label>}
        </div>
        <p className="panel-subtext">Por ejemplo: con 85%, no intentará liberar memoria mientras el uso siga por debajo de ese porcentaje. Puedes ajustar estos valores a tu equipo.</p>
        <details className="settings-details">
          <summary>Más opciones</summary>
          <div className="settings-grid">
            <label>Confirmar que la memoria sigue alta<input type="number" min={2} max={20} required disabled={!draft.automation_enabled} value={draft.consecutive_samples} onChange={e => update("consecutive_samples", Number(e.target.value))} /><small>Número de comprobaciones seguidas antes de actuar. Evita liberar por una subida breve.</small></label>
            <label>Esperar antes de volver a liberar<input type="number" min={5} max={1440} required disabled={!draft.automation_enabled} value={draft.cooldown_minutes} onChange={e => update("cooldown_minutes", Number(e.target.value))} /><small>Minutos de descanso entre liberaciones.</small></label>
          </div>
          <p className="panel-subtext">Si el equipo entra en reposo, la app programará una nueva revisión al volver. No hay un tiempo o porcentaje ideal para todos los equipos.</p>
        </details>
        <div className="settings-permission">
          <strong>{status.helper_status === "ready" ? "Permiso de Windows concedido" : status.helper_status === "checking" ? "Comprobando el permiso de Windows…" : "Necesita permiso de Windows para actuar por su cuenta"}</strong>
          <p className="panel-subtext">Concede este permiso para permitir liberaciones automáticas sin tener que confirmarlas cada vez.</p>
          <div className="settings-actions">
            {status.helper_status === "ready"
              ? <button type="button" className="btn-kill" disabled={pending || status.busy} onClick={() => action("configure_helper", { install: false })}>Quitar permiso…</button>
              : <button type="button" className="btn-scan" disabled={pending || status.busy || status.helper_status === "checking"} onClick={() => action("configure_helper", { install: true })}>Dar permiso…</button>}
          </div>
          <details className="settings-details">
            <summary>Ayuda con este permiso</summary>
            <p className="panel-subtext">Usa el instalador de la app y tu propia cuenta administradora. Windows te pedirá confirmar. Si abriste una copia sin instalar, puedes seguir liberando memoria con el botón manual.</p>
            <p className="panel-subtext">Puedes elegir dónde instalar la app. Para usar este permiso, elige una carpeta protegida, como Archivos de programa. También puedes seguir usando solo el botón manual.</p>
          </details>
        </div>
        </>}
        <button className="btn-scan settings-save" type="submit">{pending ? "Aplicando…" : "Guardar cambios"}</button>
      </fieldset>
    </form>

    {message && <div className="settings-message" role={errorDetails ? "alert" : "status"}>
      {message}
      {errorDetails && <details className="settings-details"><summary>Ver detalles del problema</summary><pre>{errorDetails}</pre></details>}
    </div>}
    {status.persistence_error && <div className="settings-alert" role="alert">Hubo un problema al leer o guardar tus ajustes.<details className="settings-details"><summary>Ver detalles</summary><p>{status.persistence_error}</p></details></div>}

    <section className="panel">
      <h3>Cómo está funcionando ahora</h3>
      <AutomationSummary status={status} />
      {status.settings.automation_enabled && <button type="button" className="btn-scan" disabled={pending} onClick={() => action("set_automation_paused", { paused: !status.paused })}>{status.paused ? "Reanudar" : "Pausar por ahora"}</button>}
      <p className="panel-subtext">Los cambios de arriba se aplican al pulsar «Guardar cambios».</p>
      <details className="settings-details">
        <summary>Ver actividad reciente{status.records.length > 0 ? ` (${status.records.length})` : ""}</summary>
        {status.records.length === 0 && <p className="panel-subtext">Todavía no hay actividad. Aquí verás qué hizo la app y cuándo.</p>}
        <div className="activity-list">{status.records.map(record => <article className={`activity-record activity-record--${record.status}`} key={record.id}>
          <div className="activity-heading"><strong>{ACTIVITY_LABELS[record.status] ?? "Actividad de memoria"}</strong><time>{dateLabel(record.timestamp)}</time></div>
          <p>{activityDescription(record)}</p>
          <details className="settings-details">
            <summary>Ver mediciones y detalles</summary>
            <p>{record.source === "automatic" ? "Revisión automática" : "Solicitud con el botón manual"} · {record.reason}</p>
            {record.before_mb !== null && <div className="measurement-grid">
              <span>Antes<strong>{record.before_mb} MB</strong></span>
              <span>Justo después<strong>{record.after_mb === null ? "—" : `${record.after_mb} MB`}</strong></span>
              <span>Un minuto después<strong>{record.after_60s_mb === null ? "—" : `${record.after_60s_mb} MB`}</strong></span>
              <span>Cambio durante ese minuto<strong>{record.after_60s_mb !== null && record.after_mb !== null ? `${record.after_60s_mb - record.after_mb > 0 ? "+" : ""}${record.after_60s_mb - record.after_mb} MB` : "—"}</strong></span>
            </div>}
            <p className="panel-subtext">Otros programas también usan memoria mientras se mide. Una bajada no demuestra que el equipo vaya más rápido.</p>
          </details>
        </article>)}</div>
      </details>
      <details className="settings-details"><summary>Dónde se guardan mis ajustes</summary><p className="data-path">Se guardan solo en este equipo: {status.data_directory}</p></details>
    </section>
  </>;
}
