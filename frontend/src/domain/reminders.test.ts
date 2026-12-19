import { describe, expect, it } from 'vitest'

import { formatReminder, isPast, reminderPresets, toLocalInput } from './reminders'

describe('reminders', () => {
  it('offers tonight only before 20:00 and next Monday a week ahead on Mondays', () => {
    const monMorning = new Date(2026, 11, 21, 9, 30) // Monday
    const p = reminderPresets(monMorning)
    expect(p.map((x) => x.label)).toEqual(['Nanti hari ini', 'Besok', 'Minggu depan'])
    expect(p[0]!.at).toEqual(new Date(2026, 11, 21, 20))
    expect(p[1]!.at).toEqual(new Date(2026, 11, 22, 8))
    expect(p[2]!.at).toEqual(new Date(2026, 11, 28, 8))

    const satNight = new Date(2026, 11, 26, 21) // Saturday
    const q = reminderPresets(satNight)
    expect(q.map((x) => x.label)).toEqual(['Besok', 'Minggu depan'])
    expect(q[1]!.at).toEqual(new Date(2026, 11, 28, 8))
  })

  it('formats relative days and past times', () => {
    const now = new Date(2026, 11, 21, 9, 30)
    expect(formatReminder(new Date(2026, 11, 21, 20).toISOString(), now)).toMatch(/^Hari ini, 20[.:]00$/)
    expect(formatReminder(new Date(2026, 11, 22, 8).toISOString(), now)).toMatch(/^Besok, 08[.:]00$/)
    expect(formatReminder(new Date(2027, 0, 5, 8).toISOString(), now)).toContain('2027')
    expect(isPast(new Date(2026, 11, 21, 9).toISOString(), now)).toBe(true)
    expect(toLocalInput(new Date(2026, 0, 2, 3, 4))).toBe('2026-01-02T03:04')
  })
})
