<script lang="ts">
  import { onMount } from 'svelte'
  import { useJournalRequest } from './live.ts'
  import { withTag, type Day, type Writing } from './journal.ts'

  const request = useJournalRequest()

  type Question = { id: number, wording: string, archived: boolean }
  type Choices = { tags: string[], questions: Question[] }
  type Answer = { day: string, wording: string, answer: string }
  let { entry, writing = $bindable(), question = $bindable(), changed, begin, finish }: {
    entry: Day
    writing: Writing
    question: { id: number, wording: string }
    changed: () => void
    begin: () => void
    finish: () => void
  } = $props()

  let choices = $state<Choices>()
  let error = $state('')
  let selected = $state(0)
  let history = $state<Promise<Answer[]>>()
  const tags = $derived(withTag(writing.tags, writing.tag))

  async function load() {
    error = ''
    try {
      choices = await request<Choices>('writing')
    } catch {
      error = 'Could not load tags and questions.'
    }
  }
  onMount(() => { load() })

  function addTag() {
    writing.tags = tags
    writing.tag = ''
    changed()
  }

  function pick({ id, wording }: Question) {
    // Removing and reselecting a saved response still edits its original wording.
    const original = entry.reflections.find(item => item.id === id)
    writing.reflections.push({ id, wording: original?.wording ?? wording, answer: '' })
    changed()
  }

  async function saveQuestion(archive?: number) {
    if (archive && !window.confirm('Archive this question permanently? Saved answers will remain available.')) return
    const id = archive ?? question.id
    error = ''
    begin()
    try {
      await request(id ? 'questions/' + id : 'questions', {
        method: id ? 'PATCH' : 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(archive ? { archived: true } : { wording: question.wording }),
      })
      question = { id: 0, wording: '' }
      choices = undefined
      await load()
    } catch {
      error = 'Could not save the question. Try again.'
    } finally {
      finish()
    }
  }

  function browse(id: number) {
    selected = id
    history = id ? request<Answer[]>('questions/' + id) : undefined
  }
</script>

<div class="writing">
  <label for="tag">Tags</label>
  <div class="row">
    {#each writing.tags as tag}
      <button type="button" aria-label="Remove tag {tag}" onclick={() => {
        writing.tags = writing.tags.filter(item => item !== tag)
        changed()
      }}>{tag} ×</button>
    {/each}
    <input id="tag" placeholder="New or existing tag" list="known-tags" bind:value={writing.tag}
      onkeydown={event => {
        if (event.key === 'Enter' && !event.isComposing) {
          event.preventDefault()
          addTag()
        }
      }}/>
    <datalist id="known-tags">
      {#each choices?.tags ?? [] as tag}
        {#if !writing.tags.includes(tag)}<option value={tag}></option>{/if}
      {/each}
    </datalist>
    <button type="button" disabled={tags.length === writing.tags.length} onclick={addTag}>Add tag</button>
  </div>

  {#each writing.reflections as response (response.id)}
    <div class="row">
      <label for="answer-{response.id}">{response.wording}</label>
      <button type="button" class="link" onclick={() => {
        writing.reflections = writing.reflections.filter(item => item.id !== response.id)
        changed()
      }}>Remove answer</button>
    </div>
    <textarea id="answer-{response.id}" rows="3" bind:value={response.answer}></textarea>
  {/each}

  {#if error}
    <div role="alert">{error}
      {#if !choices}<button type="button" onclick={load}>Retry</button>{/if}
    </div>
  {/if}
  {#if choices}
    <details>
      <summary>Add a reflection</summary>
      <div class="row">
        {#each choices.questions as item}
          {#if !item.archived && !writing.reflections.some(answer => answer.id === item.id)}
            <button type="button" onclick={() => pick(item)}>{item.wording}</button>
          {/if}
        {/each}
      </div>
      {#if choices.questions.every(item => item.archived)}
        <small>Create a question under Manage questions.</small>
      {/if}
    </details>
    <details>
      <summary>Manage questions</summary>
      <label for="question">{question.id ? 'Edit question' : 'New question'}</label>
      <div class="row">
        <input id="question" bind:value={question.wording} onkeydown={event => {
          if (event.key === 'Enter') event.preventDefault()
        }}/>
        <button type="button" disabled={!question.wording.trim()} onclick={() => saveQuestion()}>Save question</button>
        {#if question.id || question.wording}
          <button type="button" onclick={() => question = { id: 0, wording: '' }}>Cancel</button>
        {/if}
      </div>
      <small>Changes to questions save separately. Previous answers keep their original wording.</small>
      {#each choices.questions as item}
        {#if !item.archived}
          <div class="row">
            <span>{item.wording}</span>
            <button type="button" class="link" disabled={!!question.id || !!question.wording}
              onclick={() => question = { id: item.id, wording: item.wording }}>Edit question</button>
            <button type="button" class="link" disabled={!!question.id || !!question.wording}
              onclick={() => saveQuestion(item.id)}>Archive question</button>
          </div>
        {/if}
      {/each}
    </details>
    <details>
      <summary>Browse answers</summary>
      <select aria-label="Browse by question" value={selected} onchange={event => browse(Number(event.currentTarget.value))}>
        <option value={0}>Choose a question</option>
        {#each choices.questions as item}
          <option value={item.id}>{item.wording}{item.archived ? ' (archived)' : ''}</option>
        {/each}
      </select>
      {#if history}
        {#await history}
          <small>Loading answers…</small>
        {:then answers}
          {#each answers as item}
            <article>
              <a href="#track/{item.day}">{item.day}</a> · {item.wording}
              <p>{item.answer}</p>
            </article>
          {:else}
            <small>No answers yet.</small>
          {/each}
        {:catch}
          Could not load answers. <button type="button" onclick={() => browse(selected)}>Retry</button>
        {/await}
      {/if}
    </details>
  {/if}
</div>

<style>
  .writing { min-width: 0; overflow-wrap: anywhere; }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin: 6px 0; }
  input, span { flex: 1 1 10rem; }
  summary, a { cursor: pointer; color: var(--green); font-weight: 600; }
  details, article { border-top: var(--rule); padding: 10px 0; }
  select { width: 100%; margin: 10px 0; }
  p { white-space: pre-wrap; }
</style>
