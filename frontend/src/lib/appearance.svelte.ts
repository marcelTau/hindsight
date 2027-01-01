import { createContext } from 'svelte'
import { MediaQuery } from 'svelte/reactivity'

export const [useAppearance, provideAppearance] = createContext<ReturnType<typeof createAppearance>>()

export function createAppearance(accountKey?: string) {
  const key = 'hindsight.appearance' + (accountKey ? '.' + accountKey : '')
  const systemDark = new MediaQuery('(prefers-color-scheme: dark)')

  function initial() {
    try {
      const saved = localStorage.getItem(key)
      if (saved === 'light' || saved === 'dark') return saved
    } catch {
      // Browser storage is optional.
    }
    return 'system'
  }

  const appearance = $state({ mode: initial() })

  const dark = $derived(appearance.mode === 'system' ? systemDark.current : appearance.mode === 'dark')

  function applyAppearance() {
    document.documentElement.dataset.theme = dark ? 'dark' : 'light'
  }

  function rememberAppearance(mode: string) {
    appearance.mode = mode
    try {
      localStorage.setItem(key, appearance.mode)
    } catch {
      // The selection still works in this tab.
    }
  }

  // ECharts needs resolved colors when it builds the SVG.
  function chartColors() {
    return dark ? {
      text: '#aec2b9', grid: '#364b43', happiness: '#79d6b9', steps: '#efae74',
      energy: '#f0a1b5', protein: '#c8d981', caffeine: '#c9a3f7', weight: '#91bbef',
      habit: '#bcaceb', no: '#ea986d', inactive: '#96a8a0', weekly: '#c99161',
    } : {
      text: '#54645f', grid: '#e5e9e4', happiness: '#166557', steps: '#905224',
      energy: '#905264', protein: '#6c7026', caffeine: '#774fab', weight: '#395e9b',
      habit: '#65528b', no: '#b46946', inactive: '#778781', weekly: '#eab487',
    }
  }
  return { appearance, applyAppearance, rememberAppearance, chartColors }
}
