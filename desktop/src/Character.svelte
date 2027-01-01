<script lang="ts">
  import {untrack} from 'svelte';
  import type {Desk} from './workspace.svelte';
  import { samples, label, number, clone, catalog, rate, fullName, strengths } from './client';
  import { Dices, RotateCcw, ShieldCheck } from '@lucide/svelte';
  import Portrait from './Portrait.svelte';
  import AgentLifecycle from './AgentLifecycle.svelte';
  let {ws}:Desk=$props();
  const {kind,id}=untrack(()=>ws.modal!);
  const preview=kind==='portrait';
  const agent=untrack(()=>ws.view?.agents[id]);
  const stats=untrack(()=>ws.data?.experience[id]);
  const best=$derived(strengths(ws.data?.fit?.[id],!ws.view?.spec.repos.length));
  const retired=$derived(!!ws.view?.retired_agents?.[id]||ws.data?.lifecycle?.[id]?.state==='retired');
  const editable=$derived(preview||(!retired&&agent?.node===ws.data?.device.id));
  const initial=agent?.profile??{name:'',presentation:'',avatar:samples[1]};
  const slots=Object.keys(catalog) as (keyof typeof catalog)[];
  let profile=$state(clone(initial));
  const valid=$derived(fullName(profile.name.trim()));
  function randomize(){
    for(const k of slots)profile.avatar[k]=Math.floor(Math.random()*catalog[k].length);
  }
</script>
<div class="character">
  <div class="preview">
    <Portrait avatar={profile.avatar} name={agent?ws.name(id):'Catalog preview'} size={205}/>
    {#if editable}
      <div class="row"><button onclick={randomize}><Dices size={16}/>Shuffle</button>
      <button class="icon" aria-label="Reset appearance" title="Reset" onclick={()=>profile=clone(initial)}><RotateCcw size={16}/></button></div>
    {/if}
    {#if agent}
      <h2>{ws.name(id)}</h2>
      <p>{label(agent.provider)} · {agent.model}</p><small>{number(agent.context)} context · {ws.device(agent.node)}</small>
      {#if agent.profile.personality}<p>{label(agent.profile.personality)}</p>{/if}
      <div class="tags">{#each best.slice(0,2) as item}<code>{item.label}</code>{:else}<small>Learning strengths</small>{/each}</div>
    {:else}<small>Kithrail catalog · v1</small><p>Preview original parts. Each new agent makes its own selection.</p>{/if}
  </div>
  <div class="stack">
    {#if agent&&stats}
      <div class="line"><span>Accepted</span><strong>{stats.personal.accepted} of {stats.personal.attempts}</strong></div>
      <div class="line"><span>Reviewer accuracy</span><strong>{rate(stats.personal.accurate,stats.personal.reviews)}</strong></div>
      <div class="line"><span>Other version / family attempts</span><strong>{stats.version.attempts} / {stats.family.attempts}</strong></div>
      <details>
        <summary>How task matching works</summary>
        <p>Kithrail weighs results, difficulty, available resources and cost for each task. Reopened changes count against earlier results. A strength is a preference. Agents can take other work.</p>
        {#each best as item}
          <div class="line"><span>{item.label} · {item.observations} {item.observations===1?'outcome':'outcomes'}</span><strong>{(item.score/100).toFixed(1)} / 100</strong></div>
        {:else}<small>Strengths appear after the first positive results on this project.</small>{/each}
      </details>
    {/if}
    {#if editable}
      <div class="form-grid">
        {#if agent}
          <label>First and last name<input bind:value={profile.name} maxlength="72" required aria-invalid={!valid} aria-describedby={valid?undefined:'name-help'}/>
            {#if !valid}<small id="name-help">Spell out both names using letters. Initials alone won’t work.</small>{/if}
          </label>
          <label>Presentation<input bind:value={profile.presentation} maxlength="100"/></label>
        {/if}
        {#each slots as k}
          <label>{label(k)}
            <select aria-label={label(k)} bind:value={profile.avatar[k]}>
              {#each catalog[k] as word,i}<option value={i}>{word}</option>{/each}
            </select>
          </label>
        {/each}
      </div>
    {:else if retired}<p>Retired · This agent’s contributions and history are preserved.</p>
    {:else}<p>{profile.presentation} · Only the originating computer can edit this agent.</p>{/if}
    {#if agent&&ws.data?.lifecycle?.[id]}<AgentLifecycle {ws} {id}/>{/if}
  </div>
</div>
<div class="modal-actions">
  <button onclick={()=>ws.close()}>Close</button>
  {#if editable&&agent}
    <button class="primary" disabled={!valid||ws.working} onclick={()=>ws.act('profile',{project:ws.project,agent:id,profile:{...profile,name:profile.name.trim()}},'Profile updated across enrolled projects')}>Save profile</button>
  {/if}
</div>
