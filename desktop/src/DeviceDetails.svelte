<script lang="ts">
  import { ShieldCheck } from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import {short} from './client';

  let {ws}:Desk=$props();
  let m=$derived(ws.data!.machine!);
  let confirmation=$state('');
  let busy=$derived(ws.saving || ws.working);
  const memory=(n:number)=>n>0?(n/1024).toLocaleString(undefined,{maximumFractionDigits:1})+' GiB':'Unavailable';
</script>

<section class:review={m.review_required} aria-label="Device identity">
  {#if m.review_required}
    <ShieldCheck size={30}/>
    <h1>Confirm this replacement computer</h1>
    <p>Kithrail detected a different host. Work and network access are paused. Confirm the details below, then restart the daemon to reconnect peers.</p>
    <p>Pair any rewards wallet again and grant project, account and resource access on this machine. Previous work and evidence remain available.</p>
  {/if}
  <div class="identity"><b>{m.name}</b><code title={m.id}>{short(m.id)}</code></div>
  <dl>
    <dt>Processor</dt><dd>{m.cpu || m.vendor || 'Unavailable'} · {m.architecture}</dd>
    <dt>Cores</dt><dd>{m.physical??'Unknown'} physical · {m.logical||'Unknown'} logical</dd>
    <dt>Memory</dt><dd>{memory(m.memory_mib)}</dd>
    {#each m.graphics??[] as gpu}
      <dt>GPU</dt><dd>{gpu.model || gpu.vendor || 'Unknown'}{gpu.memory_mib?' · '+memory(gpu.memory_mib):''}</dd>
    {/each}
    <dt>Private signals</dt><dd>{[m.device_signal?'Device':'',m.adapter_signal?'Network':'',m.storage_signal?'Storage':''].filter(Boolean).join(' · ')||'Unavailable'}</dd>
  </dl>
  {#if m.changes.length}
    <p>Last change on {new Date(m.changed_at*1000).toLocaleDateString()} affected {m.changes.join(', ')}. Benchmarks need a fresh sample.</p>
  {/if}
  {#if m.review_required}
    <label><input type="checkbox" checked={confirmation===m.expected} onchange={e=>confirmation=e.currentTarget.checked?m.expected:''}/>I recognize this computer.</label>
    <button class="primary" disabled={busy||confirmation!==m.expected}
      onclick={()=>ws.act('confirm_machine',{expected:m.expected},'Computer confirmed. Restart the daemon to reconnect.')}>Confirm this computer</button>
    {#if ws.issue}<p role="alert">{ws.issue}</p>{/if}
  {:else}
    <details>
      <summary>Hardware privacy</summary>
      <p>Private comparisons help identify hardware changes at startup. Raw identifiers stay off the network. Storage tracking checks this computer’s system volume.</p>
      <button disabled={busy} onclick={()=>ws.act('track_volume',{expected:m.expected,enabled:!m.track_volume},
        m.track_volume?'Storage tracking disabled':'Storage tracking enabled')}>
        {m.track_volume?'Stop tracking storage changes':'Track storage changes'}
      </button>
    </details>
  {/if}
</section>

<style>
  section{margin-bottom:1rem}
  .review{max-width:34rem;max-height:90vh;overflow:auto;text-align:left;padding:1.5rem}
  .identity{display:flex;align-items:center;justify-content:space-between;gap:.5rem;margin:.5rem 0}
  dl{display:grid;grid-template-columns:auto minmax(0,1fr);gap:.32rem 1rem;font-size:.8rem}
  dd{margin:0;text-align:right;overflow-wrap:anywhere}
  code,dt,summary{color:var(--muted);font-size:.78rem}
  summary{cursor:pointer}
  label{display:flex;align-items:center;gap:.5rem;margin:1rem 0}
  input{width:1rem}
</style>
