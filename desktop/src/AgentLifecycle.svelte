<script lang="ts">
  import type {Desk} from './workspace.svelte';
  import {short, label} from './client';
  import {Archive, Pause, Play} from '@lucide/svelte';

  let {ws,id}:Desk & {id:string}=$props();
  let info=$derived(ws.data!.lifecycle![id]);
  let pending=$state('');
  let busy=$derived(ws.saving||ws.working);
  async function change(action:'pause'|'resume'|'retire'){
    if(busy||(action==='retire'&&pending!==info.expected))return;
    await ws.act('agent',{project:ws.project,agent:id,action,expected:info.expected},
      action==='pause'?'Agent paused across projects':action==='resume'?'Agent resumed within current limits':'Agent permanently retired');
  }
</script>

<section aria-label="Agent identity" class="stack">
  <div class="line"><strong>{label(info.state)}</strong><code title={id}>{short(id)}</code></div>
  {#if info.since}<small>Registered on this computer on {new Date(info.since*1000).toLocaleDateString()}</small>{/if}
  {#if info.weights}
    <small>Weights <code title={info.weights}>{short(info.weights)}</code> · {info.license}
      {info.quantization?' · '+info.quantization:''} · {info.backend==='cpu'?'CPU':'Accelerated'}</small>
  {/if}
  {#if info.state==='retired'}
    {#if info.retirement}<small>Retired on {new Date(info.retirement.at*1000).toLocaleDateString()} · {label(info.retirement.cause)}</small>{/if}
  {:else if pending===info.expected}
    <strong>Permanently retire this agent?</strong>
    <p>All assignments on this computer will stop. A new connection creates a fresh profile with its own scores. Past work and earned claims stay available.</p>
    <small>Local retirement cannot burn a wallet asset. That requires a separate owner signature.</small>
    <div class="row">
      <button disabled={busy} onclick={()=>pending=''}>Keep agent</button>
      <button class="danger" disabled={busy} onclick={()=>change('retire')}>Permanently retire</button>
    </div>
  {:else}
    <small>Changes affect all {info.projects} assigned projects on this computer.</small>
    <div class="row">
      {#if info.state==='connected'}
        <button disabled={busy} onclick={()=>change('pause')}><Pause size={14}/>Pause agent</button>
      {:else if info.state==='paused'}
        <button disabled={busy} onclick={()=>change('resume')}><Play size={14}/>Resume agent</button>
      {/if}
      <button disabled={busy} onclick={()=>pending=info.expected}><Archive size={14}/>Retire agent</button>
    </div>
  {/if}
</section>
