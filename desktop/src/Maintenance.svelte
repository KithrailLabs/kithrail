<script lang="ts">
  import { CalendarClock, Lightbulb } from '@lucide/svelte';
  import type { Desk } from './workspace.svelte';
  import type { RenewalPhase, RenewalPreview } from './client';
  import Badge from './Badge.svelte';
  import HeldCall from './HeldCall.svelte';

  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let m=$derived(d.maintenance!);
  let current=$derived(m.window);
  let progress=$derived(m.progress);
  let inspecting=$derived(d.jobs.some(job=>job.project===ws.project&&job.operation?.kind==='discover'));
  let held=$derived(m.project===ws.project && m.local_enabled && !m.attempted && !inspecting
    ?m.subscription_hold:null);
  let pendingHere=$derived(m.local_enabled && (!m.attempted||m.alternate)
    && (progress.phase==='ready'||progress.phase==='waiting_for_first'));
  let open=$state(false);
  let count=$state(2);
  let hours=$state(48);
  let cooldown=$state(6);
  let terms=$derived({count,hours,cooldown_hours:cooldown});
  let stamp=$derived(JSON.stringify([ws.project,m.scope,terms]));
  let checked=$state.raw<{stamp:string;preview:RenewalPreview}>();
  let review=$derived(checked?.stamp===stamp && checked.preview.scope===m.scope
    && checked.preview.project===ws.project?checked.preview:undefined);
  let canStart=$derived(['disabled','changed','expired','exhausted'].includes(progress.phase));
  let valid=$derived([count,hours,cooldown].every(Number.isInteger) && count>=1 && count<=8
    && hours>=1 && hours<=168 && cooldown>=1 && cooldown<=24 && (count-1)*cooldown<hours);
  const labels:Record<RenewalPhase,string>={
    disabled:'Standard limit', changed:'Scope changed', expired:'Expired', exhausted:'Limit reached',
    paused:'Paused', waiting_for_first:'First suggestion pending', awaiting_delivery:'Awaiting adoption',
    cooling_down:'Cooling down', busy:'Existing work first', ready:'Eligible when idle',
  };
  function date(at:number) {
    return new Date(at*1000).toLocaleString(undefined,{month:'short',day:'numeric',hour:'numeric',minute:'2-digit'});
  }
  function inspect(){
    if(!valid || !canStart)return;
    const token=stamp;
    checked=undefined;
    void ws.act<RenewalPreview>('renewal_window',{project:ws.project,terms},'',preview=>{
      if(stamp===token)checked={stamp:token,preview};
    });
  }
  function enable(){
    if(!valid || !review || !canStart)return;
    void ws.act('renewal_window',{project:ws.project,terms,approval:review.approval},
      'Maintenance limits signed',()=>{open=false;checked=undefined;});
  }
</script>

<section class="panel maintenance" aria-label="Idle maintenance">
  <div class="panel-title">
    <h2>Idle maintenance</h2>
    <Badge value={inspecting?'running':held?'reserved':canStart?'draft':'enabled'}
      text={inspecting?'Inspecting project':held?'Check subscription call':labels[progress.phase]}/>
  </div>
  <p>Agents allowed to suggest improvements can propose one useful fix per project direction. New requests always take priority.</p>
  {#if current?.terms}
    {@const limit=current.terms}
    <div class="limits">
      <strong>{current.used} of {limit.count} extra suggestions used</strong>
      <small>At least {limit.cooldown_hours}h between adoption and the next suggestion</small>
      {#if progress.expires}
        <small>{progress.phase==='expired'?'Expired':'Ends'} {date(progress.expires)} · {progress.remaining} remaining</small>
      {/if}
      {#if progress.phase==='cooling_down' && progress.earliest}
        <small>{progress.expires && progress.earliest>=progress.expires
          ?'This window will close before another suggestion is due.'
          :'Next eligible time · '+date(progress.earliest)}</small>
      {:else if progress.phase==='awaiting_delivery'}
        <small>All tasks from the last suggestion need independent review and adoption. A cancelled task cannot unlock another suggestion.</small>
      {:else if progress.phase==='changed'}
        <small>The direction or project permissions changed. The old approval has stopped.</small>
      {/if}
      {#if m.can_manage && !canStart}
        <button class="text-btn" disabled={ws.working}
          onclick={()=>ws.act('stop_renewals',{project:ws.project,revision:current!.revision},
            'Extra suggestions stopped. Existing objectives remain in the queue.')}>Stop extra suggestions</button>
      {/if}
    </div>
  {/if}
  {#if pendingHere && !inspecting && d.blocked}
    <small>Local model status · {d.blocked}</small>
  {/if}
  {#if inspecting}
    <small>An agent is looking for an improvement. The allowance changes only when the project accepts a new suggestion.</small>
  {:else if held}
    <HeldCall {ws} hold={held}/>
  {:else if m.alternate}
    <small>{m.outcome?.message} A different approved local model can try once when this computer is eligible. The suggestion limit stays the same.</small>
  {:else if m.attempted}
    <small>{m.outcome?.message??'This computer checked this opportunity already.'} It will wait for new direction or a new opportunity.</small>
  {:else if !m.local_enabled}
    <small>This computer has no permission to suggest maintenance. Other authorized computers can still contribute.</small>
    {#if ws.execute}<button class="text-btn" onclick={()=>ws.open('setup')}>Review local setup</button>{/if}
  {/if}

  {#if m.can_manage && canStart}
    {#if !open}
      <button class="small-btn" onclick={()=>open=true}><Lightbulb size={14}/>Allow more suggestions</button>
    {:else}
      <p>Choose a finite window. Each extra suggestion waits for the previous improvement to pass review and land. The window includes paused and offline time.</p>
      <div class="fields">
        <label>Extra suggestions<input type="number" min="1" max="8" bind:value={count}/></label>
        <label>Window in hours<input type="number" min="1" max="168" bind:value={hours}/></label>
        <label>Cooldown in hours<input type="number" min="1" max="24" bind:value={cooldown}/></label>
      </div>
      {#if !valid}
        <small>Choose 1–8 suggestions, a 1–168 hour window and 1–24 hours between improvements. Leave time for the cooldowns.</small>
      {:else if review}
        <div class="limits" aria-live="polite">
          <strong><CalendarClock size={15}/> Up to {count} extra {count===1?'suggestion':'suggestions'} in {hours}h for {ws.view?.spec.name}</strong>
          <small>Only local models or included usage can make extra suggestions. Other agents may begin work automatically under existing permissions, budgets and publication rules.</small>
          <small>A new direction or a change to project permissions ends this grant. Stopping extra suggestions leaves existing objectives in the queue.</small>
        </div>
      {/if}
      <div class="row">
        {#if review}
          <button class="small-btn" disabled={ws.working} onclick={enable}>Sign these limits</button>
        {:else}
          <button class="small-btn" disabled={ws.working||!valid} onclick={inspect}>Review limits</button>
        {/if}
        <button class="text-btn" disabled={ws.working} onclick={()=>{open=false;checked=undefined}}>Cancel</button>
      </div>
    {/if}
  {:else if !m.can_manage}
    <small>The project owner controls extra suggestions.</small>
  {/if}
</section>

<style>
  .maintenance{display:grid;gap:12px;min-width:0;overflow-wrap:anywhere}
  .maintenance :is(p,.panel-title){margin:0}
  .maintenance button{justify-self:start}
  .limits{display:grid;gap:7px;border-left:2px solid currentColor;padding-left:12px;min-width:0}
  .fields{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(140px,100%),1fr));gap:10px}
  label{display:grid;gap:5px;font-size:12px;min-width:0}
  input{min-width:0;width:100%}
</style>
