<script lang="ts">
  import { Target, ChevronRight, Repeat2 } from '@lucide/svelte';
  import type { Desk } from './workspace.svelte';
  let {ws,objective}:Desk & {objective:string}=$props();
  let goal=$derived(ws.view?.goals?.[objective]);
  let current=$derived(ws.data?.goal_status?.[objective]);
  let records=$derived(current?.observations??[]);
</script>
{#if goal&&current}
  <div class="goal-line">
    <div class="goal-caption">
      {#if goal.persistent}<Repeat2 size={14} aria-hidden="true"/><b>Persistent</b>{/if}
      <span>{current.phase}</span>
      {#if current.continuations}<span>· {current.continuations} {current.continuations===1?'continuation':'continuations'}</span>{/if}
    </div>
    {#if goal.target}
      <div class="measurement">
        <Target size={14} aria-hidden="true"/>
        <code>{goal.target.check} {goal.target.comparison==='at_most'?'≤':'≥'} {goal.target.value}</code>
        {#if records.length}
          <span>{records.length} recorded {records.length===1?'run':'runs'}</span>
        {:else if !current.problem}
          <span>Checked on the final change</span>
        {/if}
      </div>
      {#if records.length}
        <div class="runs">
          {#each records as record}
            <button class="text-btn" class:amber={!record.passed} disabled={!record.available}
              onclick={()=>ws.open('evidence',record.proof)}>
              {record.reviewer?'Review · '+ws.name(record.reviewer):'Validation'}
              {!record.available?' · Waiting for evidence':record.passed?'':' · Failed'}
              <ChevronRight size={13}/>
            </button>
          {/each}
        </div>
      {/if}
    {/if}
    {#if current.problem}<small class="amber">{current.problem}</small>{/if}
  </div>
{/if}
<style>
  .goal-line {display:grid;gap:6px;margin:9px 0;font-size:12px;color:var(--secondary);overflow-wrap:anywhere}
  .goal-caption,.measurement {display:flex;align-items:center;flex-wrap:wrap;gap:6px}
  .goal-caption b,.goal-caption :global(svg) {color:var(--lilac);font-size:12px}
  .measurement code {font-size:12px;color:var(--text)}
  .measurement :global(svg) {color:var(--blue)}
  .measurement span {color:var(--muted)}
  .runs {display:flex;flex-wrap:wrap;gap:4px 12px}
  .runs button {font-size:12px;padding:2px 0;white-space:normal;text-align:left;min-width:0}
  .runs :global(svg) {flex-shrink:0}
  .goal-line small {white-space:normal}
</style>
