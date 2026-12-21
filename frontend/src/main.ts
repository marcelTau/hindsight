import { mount } from 'svelte'
import App from './App.svelte'
import { demo } from './lib/demo.ts'
import './app.css'

mount(App, {
  target: document.getElementById('app')!,
  props: { journal: demo() },
})
