<script lang="ts">
  import {Clock3, HandHeart} from '@lucide/svelte';
  import {evaluationBlock, idleDuration, size, short, type ComputePreview} from './client';
  import type {Desk} from './workspace.svelte';
  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let offer=$derived(d.volunteer);
  let blocked=$derived(ws.connectionError?'Reconnect to this computer before offering idle compute.':evaluationBlock(d));
  let history=$derived(offer?.summary);
  let minutes=$state(60);
  let cores=$state(1);
  let review=$state(false);
  let preview=$state.raw<ComputePreview>();
  let local=$derived(d.bindings.some(b=>b.provider==='local'&&!b.gpu&&!b.account&&b.registered
    &&b.projects.includes(ws.project)&&b.skills.includes('review')&&!b.disabled));
  let current=$derived(preview?.request.minutes===minutes&&preview?.request.cores===cores
    &&preview?.request.review===(local&&review)&&preview?.request.project===ws.project
    &&preview?.epoch===ws.view?.epoch&&preview?.spec===d.spec_hash);
  const mib=1048576;
  function inspect(e:SubmitEvent) {
    e.preventDefault();
    if(blocked)return;
    preview=undefined;
    void ws.act<ComputePreview>('preview_compute',{request:{project:ws.project,minutes,cores,review:local&&review}},'',r=>preview=r);
  }
  function start() {
    if(blocked||!current||!preview)return;
    void ws.act('offer_compute',{request:preview.request,approval:preview.approval},'Idle compute offered',()=>preview=undefined);
  }
</script>
{#if offer && (history || ws.execute)}
  <section class="panel volunteer">
    <div class="panel-title"><h2>Offer idle compute</h2><HandHeart size={18}/></div>
    {#if history}
      <div class="record" aria-live="polite">
        <strong>{d.projects.find(p=>p.id===history?.project)?.name??short(history.project)}</strong>
        {#if offer.active}
          <p><Clock3 size={14}/> Until {new Date(history.until*1000).toLocaleString()} · {offer.blocked??'Available for eligible checks'}</p>
          <small>One guest · {offer.scope?.guest.cores} CPU cores · AC only · {offer.scope?.request.review?'Checks and local reviews':'Checks only'}</small>
        {:else}
          <small>{history.reason??'Offer closed'} · {new Date((history.ended??history.until)*1000).toLocaleString()}</small>
        {/if}
        <dl>
          <dt>Signed validations / reviews</dt><dd>{history.checks} / {history.reviews}</dd>
          <dt>Interrupted jobs</dt><dd>{history.interrupted}</dd>
          <dt>Worker time · guest transfers</dt><dd>{history.worker_seconds}s · {size(history.transfer_bytes)}</dd>
        </dl>
        {#if history.last_candidate&&ws.view?.candidates[history.last_candidate]}
          <button class="text-btn" onclick={()=>ws.open('review',history?.last_candidate??'')}>Inspect last result</button>
        {/if}
        {#if offer.active}
          <button class="danger" onclick={()=>ws.act('end_offer',{},'Offer ended')}>End offer now</button>
        {/if}
      </div>
    {/if}
    {#if !offer.active && ws.execute}
      <p>Lend a private guest to <strong>{ws.current?.name}</strong> for a fixed time. The guest can run required checks on the shared project. No wallet, subscription, publishing or host checkout access.</p>
      {#if ws.view?.paused}
        <small>Resume this project before offering compute.</small>
      {:else if blocked}
        <small>{blocked}</small>
      {:else if d.contribution.enabled}
        <small>Stop regular work on this computer before offering a single guest.</small>
      {:else if !d.enrolled || !d.replicated_input}
        <small>Use a trusted execution invitation and the owner’s shared snapshot. Save the environment with replicated inputs first.</small>
        <button onclick={()=>ws.open('setup','environment')}>Set up the environment</button>
      {:else if !d.shared_sources}
        <small>Waiting for the current signed project snapshot. Ask the owner to share inputs.</small>
      {:else}
        <form onsubmit={inspect}>
          <div class="terms">
            <label>Minutes<input type="number" min="1" max="1440" required bind:value={minutes}/></label>
            <label>CPU limit (cores)<input type="number" min="1" max={d.resource_limits.guest.cores} required bind:value={cores}/></label>
          </div>
          {#if local}
            <label class="row"><input type="checkbox" bind:checked={review}/> Include authorized local CPU reviewers</label>
          {/if}
          {#if current && preview}
            <dl>
              <dt>Snapshot already synced</dt><dd>{size(preview.bytes)}</dd>
              <dt>Guest memory / disk</dt><dd>{size(preview.guest.memory_mib*mib)} / {size(preview.guest.disk_mib*mib)}</dd>
              <dt>Guest transfer per job</dt><dd>{size(preview.guest.transfer_mib*mib)}</dd>
              <dt>Peer transfers per sync</dt><dd>{size(preview.sync_mib*mib)}</dd>
              <dt>Device cache limit</dt><dd>{size(preview.cache_mib*mib)}</dd>
              <dt>Required checks</dt><dd>{preview.checks.join(', ')||'Scope'}</dd>
              {#if preview.model_mib}
                <dt>Local reviewers</dt><dd>{Object.values(preview.reviewers).join(', ')}</dd>
                <dt>Review compute</dt><dd>Up to {preview.request.cores} CPU {preview.request.cores===1?`thread`:`threads`} · GPU off</dd>
                <dt>Estimated model memory</dt><dd>{size(preview.model_mib*mib)}</dd>
              {/if}
            </dl>
            {#each Object.entries(preview.inputs) as [repo,inputs]}
              <p><b>{repo}</b> · {inputs.join(', ')||'Project inputs'}</p>
            {/each}
            <p>One worker, on AC after {idleDuration(preview.idle_seconds)} of inactivity. Work stops when you return. This offer ends if the daemon restarts or the approved snapshot changes.</p>
            {#if preview.utc_hours.length!==24}<small>Active UTC hours · {preview.utc_hours.join(', ')||'None'}</small>{/if}
            {#if preview.expires}<small>Access ends by {new Date(1000*preview.expires).toLocaleString()}.</small>{/if}
            <small>Membership still synchronizes project data after an offer ends. Your existing cache and transfer limits apply.</small>
            <div class="row"><button class="primary" type="button" disabled={ws.working} onclick={start}>Offer for {minutes} min</button><button type="button" onclick={()=>preview=undefined}>Cancel</button></div>
          {:else}
            <button type="submit" disabled={ws.working}>Preview access and limits</button>
          {/if}
        </form>
      {/if}
    {/if}
  </section>
{/if}
<style>
  .volunteer{overflow-wrap:anywhere}
  form,.record{display:grid;gap:12px}
  .terms{display:grid;grid-template-columns:1fr 1fr;gap:12px}
  .terms label{display:grid;gap:6px;min-width:0}
  .terms input{min-width:0;width:100%}
  .record p{display:flex;gap:6px;align-items:center}
  .row{flex-wrap:wrap}
</style>
