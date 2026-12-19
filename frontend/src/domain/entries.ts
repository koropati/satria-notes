// Pure rules for entries: which feed an entry belongs to, feed order, local edits.
import type { ChecklistItem, Entry, EntryContent, FeedFilter } from './types'

export function feedKey(f: FeedFilter): string {
  return `${f.view}|${f.kind ?? ''}|${f.label ?? ''}`
}

export function matchesFeed(e: Entry, f: FeedFilter): boolean {
  const inView =
    f.view === 'trash'
      ? e.trashed_at !== null
      : f.view === 'reminders'
        ? e.trashed_at === null && e.reminder_at !== null
        : e.trashed_at === null && e.archived === (f.view === 'archived')
  return inView && (!f.kind || e.kind === f.kind) && (!f.label || e.label_ids.includes(f.label))
}

/** Same order as the server: pinned first, then newest, then id (all descending). */
export function compareFeed(a: Entry, b: Entry): number {
  if (a.pinned !== b.pinned) return a.pinned ? -1 : 1
  if (a.updated_at !== b.updated_at) return a.updated_at < b.updated_at ? 1 : -1
  return a.id < b.id ? 1 : a.id > b.id ? -1 : 0
}

export function emptyContent(format: EntryContent['format'] = 'text'): EntryContent {
  return { format, text: '', items: [] }
}

/** Deep copy that also works on Vue reactive proxies (structuredClone does not). */
export function cloneContent(c: EntryContent): EntryContent {
  return { ...c, items: c.items.map((i) => ({ ...i })) }
}

export function newItem(text = ''): ChecklistItem {
  return { id: crypto.randomUUID(), text, checked: false }
}

export function isBlank(title: string, c: EntryContent): boolean {
  return !title.trim() && !c.text.trim() && !c.items.some((i) => i.text.trim())
}

/** Switching format keeps the user's words: text lines ↔ checklist items. */
export function convertFormat(c: EntryContent, format: EntryContent['format']): EntryContent {
  if (format === c.format) return c
  if (format === 'checklist') {
    const items = c.items.length
      ? c.items
      : c.text
          .split('\n')
          .map((l) => l.replace(/^\s*[-*]\s+(\[[ xX]\]\s*)?/, '').trim())
          .filter(Boolean)
          .map((t) => newItem(t))
    return { ...c, format, items }
  }
  const text = c.format === 'checklist' && !c.text.trim() ? c.items.map((i) => `- ${i.text}`).join('\n') : c.text
  return { ...c, format, text }
}

export function toggled(c: EntryContent, itemId: string, checked?: boolean): EntryContent {
  return {
    ...c,
    items: c.items.map((i) => (i.id === itemId ? { ...i, checked: checked ?? !i.checked } : i)),
  }
}

/** Unchecked first (in their order), then checked — like Keep. */
export function orderedItems(items: ChecklistItem[]): ChecklistItem[] {
  return [...items.filter((i) => !i.checked), ...items.filter((i) => i.checked)]
}

export function plainPreview(e: Entry, max = 400): string {
  const text = e.content.text
    .replace(/```[\s\S]*?```/g, '')
    .replace(/[#>*_`~[\]()!-]/g, '')
    .replace(/\n{3,}/g, '\n\n')
    .trim()
  return text.length > max ? `${text.slice(0, max)}…` : text
}
