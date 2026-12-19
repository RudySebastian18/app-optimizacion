export interface Settings {
  automation_enabled: boolean;
  interval_minutes: number;
  threshold_percent: number;
  consecutive_samples: number;
  cooldown_minutes: number;
  notifications: boolean;
  close_to_tray: boolean;
  start_with_windows: boolean;
  close_notice_seen: boolean;
}
export interface ActivityRecord {
  id: number;
  timestamp: number;
  source: string;
  status: string;
  reason: string;
  before_mb: number | null;
  after_mb: number | null;
  after_60s_mb: number | null;
  measured_at: number | null;
}
export interface RuntimeStatus {
  settings: Settings;
  paused: boolean;
  busy: boolean;
  helper_status: string;
  next_check: number | null;
  high_samples: number;
  records: ActivityRecord[];
  data_directory: string;
  persistence_error: string | null;
}
export function dateLabel(value: number | null): string {
  return value === null ? "—" : new Date(value).toLocaleString("es", { dateStyle: "short", timeStyle: "medium" });
}
