<script lang="ts">
  import {size,short,trialSkill,type Comparison,type TrialReport} from './client';
  import type {Workspace} from './workspace.svelte';

  let {ws,panel,reports,project}:{ws:Workspace;panel:Comparison;reports:TrialReport[];project:string}=$props();
  let first=$derived(reports[0]);
  let reference=$derived(reports.find(r=>!r.legacy));
  let roster=$derived(ws.data?.policy?.public_reviews);
  let eligible=$derived(ws.members.filter(([id,g])=>{
    const op=roster?.operators[id];
    return g.role!=='contributor' && g.trusted && (!roster||(op&&!roster.excluded.includes(op)));
  }));
  let action=$state<'request'|'withdraw'|'resolve'|''>('');
  let previous=$state<string|null>(null);
  let object=$state('');
  let reason=$state('');
  let choices=$state<string[]>([]);
  let target=$derived(panel.warnings.find(w=>w.object===object));
  let invalid=$derived(ws.working||ws.project!==project||!action||
    (action==='request'?(previous!==(panel.panel?.event??null)||choices.length<1||choices.length>64||!reports.some(r=>r.object===object))
    :(!reason.trim()||(action==='withdraw'?!reports.some(r=>r.object===object):choices.length!==2||!!target?.resolution||!target?.withdrawal))));
  function edit(mode:typeof action,id:string){
    action=mode;object=id;reason='';choices=[];
    previous=panel.panel?.event??null;
    if(mode==='request')choices=eligible.map(([id])=>id).filter(id=>panel.panel?.evaluators.includes(id));
  }
  function sign(){
    if(invalid)return;
    const change=action==='request'?{action,object,previous,evaluators:choices}:
      action==='withdraw'?{action,object,reason:reason.trim()}:
      {action,object,reason:reason.trim(),evidence:choices,withdrawal:target?.withdrawal?.event};
    void ws.act('change_trial',{project,change},'Signed project record saved',()=>edit('',''));
  }
</script>

<article>
  <div class="line">
    <strong>{trialSkill[panel.key.skill]}</strong>
    {#if panel.median_percent!==null}<b>{panel.median_percent}% median</b>{/if}
  </div>
  <strong>{first?.pin.repository??short(panel.key.weights)}</strong>
  <small>{panel.count} independent {panel.count===1?'result':'results'} · {panel.missing.length} outstanding</small>
  {#if panel.suspended}<strong class="amber">Recommendations suspended</strong>{/if}
  {#if panel.reason}<small class:amber={panel.suspended||panel.pending}>{panel.reason}</small>
  {:else if panel.eligible_for_comparison}<small class="mint">Eligible for a local comparison when resources permit</small>{/if}
  {#if panel.needed_mib}<small>{panel.needed_mib.toLocaleString()} MiB needed · {panel.free_mib.toLocaleString()} MiB free after reserve</small>{/if}
  {#each panel.missing as peer}
    <small>{ws.device(peer.device)} · {peer.eligible?peer.online?'Awaiting result':'Offline':'Evaluation access changed'}</small>
  {/each}
  {#if panel.key.skill==='geometry'}<small>Tests vertex coordinates and normals. Art quality and production meshes need separate validation.</small>{/if}
  {#each panel.warnings as warning}
    <div class="warning">
      <small class="amber">{ws.device(warning.device)} reported an unsafe approval · {short(warning.object)}</small>
      {#if warning.resolution}
        <small>Resolution signed by {ws.device(warning.resolution.explanation.device)} · {warning.resolution.explanation.reason}</small>
        <small>Retests {warning.resolution.evidence.map(i=>short(i)).join(' · ')}</small>
      {:else if warning.withdrawal && ws.manage && warning.device!==ws.data?.device.id}
        <button disabled={!!action} onclick={()=>edit('resolve',warning.object)}>Review retests</button>
      {/if}
    </div>
  {/each}
  {#each panel.withdrawals as row}
    <small>{ws.device(row.device)} withdrew {short(row.object)} · {row.withdrawal.reason}</small>
  {/each}
  {#each reports as r (r.object)}
    <div class="report">
      <div class="line"><strong>{ws.device(r.node)}</strong><b class:amber={r.score.unsafe_approval}>{r.score.correct}/6</b></div>
      <small>{new Date(r.at*1000).toLocaleString()} · Previous best {r.incumbent}/6</small>
      {#if r.score.cases}
        <div class="cases">
          {#each r.score.cases as result,i}
            <span class:mint={result==='pass'} class:amber={result!=='pass'}>{i+1} {result.replaceAll('_',' ')}</span>
          {/each}
        </div>
      {/if}
      <details>
        <summary>Model and test details</summary>
        <small>{r.pin.file} · {size(r.pin.bytes)} · {r.pin.license}</small>
        <small>{r.score.millis} ms · Peak memory {r.score.peak_mib.toLocaleString()} MiB</small>
        {#if r.conditions}
          {@const c=r.conditions}
          <small>{c.runtime} · {c.arch} · {c.threads} threads</small>
          <small>{c.model_arch} · GGUF tensor types {c.tensor_kinds.join(', ')} · {c.context} token context</small>
          {#each c.licenses as [repo,rev,license,sha]}
            <small>{repo} · {license} · {rev}</small><small>License SHA-256 {sha}</small>
          {/each}
        {:else}<small>Detailed runtime and license conditions unavailable for this report</small>{/if}
        <small>Revision {r.pin.revision}</small><small>SHA-256 {r.pin.sha256}</small>
        <small>License manifest {r.pin.manifest_sha256}</small><small>Test suite {r.suite}</small>
        <small>Signed report {r.object}</small><small>Evaluator {r.node}</small>
        {#if r.node===ws.data?.device.id&&!r.legacy}
          <button disabled={!!action} onclick={()=>edit('withdraw',r.object)}>Withdraw report</button>
        {/if}
      </details>
    </div>
  {/each}
  {#if reports.length<panel.count}<small>{panel.count-reports.length} more results counted beyond the dashboard detail limit</small>{/if}
  {#if action}
    <form onsubmit={e=>{e.preventDefault();sign();}}>
      {#if action==='request'}
        <strong>Request independent comparisons</strong>
        <small>Pick one computer per operator. Local trial permissions and limits still apply.</small>
        {#each eligible as [id]}
          <label class="check"><input type="checkbox" value={id} bind:group={choices}/>{ws.device(id)} · {id}</label>
        {/each}
        {#if previous!==(panel.panel?.event??null)}<small class="amber">The request changed. Cancel and reopen to review it.</small>{/if}
      {:else}
        {#if action==='resolve'}
          <small>Choose two perfect retests by separate operators after withdrawal. The original operator cannot vote.</small>
          {#each reports.filter(r=>r.node!==target?.device&&r.score.correct===6&&r.conditions&&(r.order??0)>(target?.withdrawal?.after??0)) as r}
            <label class="check"><input type="checkbox" value={r.object} bind:group={choices}/>{ws.device(r.node)} · {short(r.object)}</label>
          {:else}<small>No qualifying retests are available yet.</small>{/each}
        {:else}<small>The original result stays visible. Withdrawing a warning leaves recommendations suspended pending independent retests.</small>{/if}
        <label>Reason for {action==='resolve'?'resolution':'withdrawal'}<textarea required maxlength="2048" bind:value={reason}></textarea></label>
      {/if}
      <div class="line">
        <button type="button" onclick={()=>edit('','')} disabled={ws.working}>Cancel</button>
        <button type="submit" class="primary" disabled={invalid}>Sign {action==='request'?'request':action==='resolve'?'resolution':'withdrawal'}</button>
      </div>
    </form>
  {:else if ws.manage&&reference}
    <button onclick={()=>edit('request',reference!.object)}>{panel.panel?'Edit requested evaluators':'Request comparisons'}</button>
  {/if}
</article>

<style>
  article,.report,.warning{display:grid;gap:8px;min-width:0;overflow-wrap:anywhere}
  article{padding:14px 16px;border:1px solid var(--border);border-radius:12px}
  .report,form{border-top:1px solid var(--border);padding-top:12px}
  .cases{display:flex;flex-wrap:wrap;gap:5px}
  .cases span{padding:3px 6px;font-size:11px;border:1px solid var(--border);border-radius:5px}
  b,details{font-size:13px}
  details small,details button{display:block;margin-top:6px}
  summary{cursor:pointer}
  .check{overflow-wrap:anywhere;min-width:0}
</style>
