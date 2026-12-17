import type { NoteColor } from '@/domain/types'

/** Full class strings (Tailwind only ships classes it can see in source). */
export const NOTE_COLOR_CLASS: Record<NoteColor | 'none', string> = {
  none: 'bg-white border-stone-200 dark:bg-stone-900 dark:border-stone-800',
  red: 'bg-red-100 border-red-200 dark:bg-red-950/70 dark:border-red-900',
  orange: 'bg-orange-100 border-orange-200 dark:bg-orange-950/70 dark:border-orange-900',
  yellow: 'bg-amber-100 border-amber-200 dark:bg-amber-950/70 dark:border-amber-900',
  green: 'bg-green-100 border-green-200 dark:bg-green-950/70 dark:border-green-900',
  teal: 'bg-teal-100 border-teal-200 dark:bg-teal-950/70 dark:border-teal-900',
  blue: 'bg-sky-100 border-sky-200 dark:bg-sky-950/70 dark:border-sky-900',
  purple: 'bg-violet-100 border-violet-200 dark:bg-violet-950/70 dark:border-violet-900',
  pink: 'bg-pink-100 border-pink-200 dark:bg-pink-950/70 dark:border-pink-900',
  brown: 'bg-[#efe4d8] border-[#e1d0bd] dark:bg-[#33261b] dark:border-[#4a3727]',
  gray: 'bg-stone-200 border-stone-300 dark:bg-stone-800 dark:border-stone-700',
}

export const NOTE_COLOR_NAME: Record<NoteColor | 'none', string> = {
  none: 'Default',
  red: 'Merah',
  orange: 'Oranye',
  yellow: 'Kuning',
  green: 'Hijau',
  teal: 'Toska',
  blue: 'Biru',
  purple: 'Ungu',
  pink: 'Merah muda',
  brown: 'Cokelat',
  gray: 'Abu-abu',
}
