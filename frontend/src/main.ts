import { mount } from 'svelte'
import App from './App.svelte'
import { live } from './lib/live.ts'
import './app.css'

mount(App, {
  target: document.getElementById('app')!,
  props: { journal: live },
})
