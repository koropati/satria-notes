// Reminder times, Keep-style: quick presets in local time and short human labels.

export interface ReminderPreset {
  label: string
  /** Shown on the right, e.g. "20.00" or "Sen, 08.00". */
  hint: string
  at: Date
}

const at = (base: Date, dayOffset: number, hour: number) =>
  new Date(base.getFullYear(), base.getMonth(), base.getDate() + dayOffset, hour, 0, 0, 0)

const time = (d: Date) => d.toLocaleTimeString('id-ID', { hour: '2-digit', minute: '2-digit' })
const weekday = (d: Date) => d.toLocaleDateString('id-ID', { weekday: 'short' })

export function reminderPresets(now = new Date()): ReminderPreset[] {
  const out: ReminderPreset[] = []
  const tonight = at(now, 0, 20)
  if (tonight > now) out.push({ label: 'Nanti hari ini', hint: time(tonight), at: tonight })
  const tomorrow = at(now, 1, 8)
  out.push({ label: 'Besok', hint: time(tomorrow), at: tomorrow })
  // Next Monday (a full week ahead when today is Monday).
  const nextMonday = at(now, ((8 - now.getDay()) % 7) || 7, 8)
  out.push({ label: 'Minggu depan', hint: `${weekday(nextMonday)}, ${time(nextMonday)}`, at: nextMonday })
  return out
}

/** "Hari ini, 20.00" / "Besok, 08.00" / "Kemarin, …" / "22 Des, 08.00" / "22 Des 2027, 08.00". */
export function formatReminder(iso: string, now = new Date()): string {
  const d = new Date(iso)
  const days = Math.round((at(d, 0, 0).getTime() - at(now, 0, 0).getTime()) / 86_400_000)
  const day =
    days === 0
      ? 'Hari ini'
      : days === 1
        ? 'Besok'
        : days === -1
          ? 'Kemarin'
          : d.toLocaleDateString('id-ID', {
              day: 'numeric',
              month: 'short',
              year: d.getFullYear() === now.getFullYear() ? undefined : 'numeric',
            })
  return `${day}, ${time(d)}`
}

export const isPast = (iso: string, now = new Date()) => new Date(iso) <= now

/** Value for `<input type="datetime-local">` (local time, minutes). */
export function toLocalInput(d: Date): string {
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`
}
