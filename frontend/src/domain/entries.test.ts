import { describe, expect, it } from 'vitest'

import { reactive } from 'vue'

import { cloneContent, compareFeed, convertFormat, emptyContent, isBlank, matchesFeed, orderedItems, toggled } from './entries'
import type { Entry } from './types'

const base: Entry = {
  id: '01',
  kind: 'note',
  title: 't',
  content: emptyContent(),
  color: null,
  pinned: false,
  archived: false,
  trashed_at: null,
  entry_date: null,
  reminder_at: null,
  version: 1,
  label_ids: [],
  created_at: '2026-12-01T00:00:00Z',
  updated_at: '2026-12-01T00:00:00Z',
}
const e = (p: Partial<Entry>): Entry => ({ ...base, ...p })

describe('feeds', () => {
  it('routes entries to exactly one of active / archived / trash', () => {
    const trashedArchived = e({ archived: true, trashed_at: '2026-12-02T00:00:00Z' })
    expect(matchesFeed(trashedArchived, { view: 'trash' })).toBe(true)
    expect(matchesFeed(trashedArchived, { view: 'archived' })).toBe(false)
    expect(matchesFeed(e({ archived: true }), { view: 'active' })).toBe(false)
    expect(matchesFeed(e({}), { view: 'active', kind: 'diary' })).toBe(false)
    expect(matchesFeed(e({ label_ids: ['L'] }), { view: 'active', label: 'L' })).toBe(true)
    expect(matchesFeed(e({}), { view: 'active', label: 'L' })).toBe(false)
  })

  it('orders like the server: pinned, newest, id', () => {
    const list = [
      e({ id: 'a', updated_at: '2026-12-03T00:00:00Z' }),
      e({ id: 'b', pinned: true, updated_at: '2026-12-01T00:00:00Z' }),
      e({ id: 'c', updated_at: '2026-12-03T00:00:00Z' }),
      e({ id: 'd', updated_at: '2026-12-04T00:00:00Z' }),
    ].sort(compareFeed)
    expect(list.map((x) => x.id)).toEqual(['b', 'd', 'c', 'a'])
  })
})

describe('content', () => {
  it('converts text ↔ checklist without losing words', () => {
    const list = convertFormat({ format: 'text', text: '- telur\n* [x] susu\n\nroti', items: [] }, 'checklist')
    expect(list.items.map((i) => i.text)).toEqual(['telur', 'susu', 'roti'])
    expect(convertFormat({ ...list, text: '' }, 'markdown').text).toBe('- telur\n- susu\n- roti')
  })

  it('toggles one item and keeps unchecked items first', () => {
    const c = convertFormat({ format: 'text', text: 'a\nb', items: [] }, 'checklist')
    const t = toggled(c, c.items[0]!.id)
    expect(t.items[0]!.checked).toBe(true)
    expect(orderedItems(t.items).map((i) => i.text)).toEqual(['b', 'a'])
  })

  it('clones reactive content into an independent plain copy', () => {
    const live = reactive({ format: 'checklist' as const, text: '', items: [{ id: '1', text: 'a', checked: false }] })
    const copy = cloneContent(live)
    copy.items[0]!.checked = true
    expect(live.items[0]!.checked).toBe(false)
    expect(() => structuredClone(copy)).not.toThrow()
  })

  it('treats whitespace-only drafts as blank', () => {
    expect(isBlank('  ', { format: 'checklist', text: '', items: [{ id: '1', text: ' ', checked: false }] })).toBe(true)
    expect(isBlank('', { format: 'text', text: 'x', items: [] })).toBe(false)
  })
})
