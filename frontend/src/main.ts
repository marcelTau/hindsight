import { mount } from 'svelte'
import App from './App.svelte'
import { legacyRequest, liveJournal } from './lib/live.ts'
import { startHousehold } from './lib/household.ts'
import './app.css'

const target = document.getElementById('app')!
if (location.pathname === '/journal') {
  startHousehold(target, document.getElementById('session-notice')!)
} else {
  mount(App, {
    target,
    props: { journal: liveJournal(legacyRequest), request: legacyRequest },
  })
}
