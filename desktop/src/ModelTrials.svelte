<script lang="ts">
  import {untrack} from 'svelte';
  import {ArrowRight,ShieldCheck,FlaskConical} from '@lucide/svelte';
  import {evaluationBlock,request,size,trialSkill,short,type TrialTerms,type TrialPolicy} from './client';
  import type {Desk} from './workspace.svelte';
  import Installation from './Installation.svelte';
  import TrialPanel from './TrialPanel.svelte';
  import ModelStudy from './ModelStudy.svelte';
  import LocalRetest from './LocalRetest.svelte';
  let {ws}:Desk=$props();
  const d=untrack(()=>ws.data!);
  const project=d.view?.project;
  const trusted=$derived(!!ws.data&&!evaluationBlock(ws.data));
  const original=d.model_trials;
  const policy=original?.policy;
  const mib=1048576;
  const start=untrack(()=>ws.modal?.id);
  let tab=$state(start==='reports'||start==='history'||start==='retest'?start:'settings');
  let publishers=$state(policy?.publishers.join(', ')??'Qwen');
  let budget=$state(policy?.budget_mib??4096);
  let file=$state(policy?.max_file_mib??1536);
  let keep=$state(policy?.keep??2);
  let explore=$state(policy?.explore??true);
  let connect=$state(policy?.auto_connect??false);
  let share=$state(policy?.share_reports??false);
  let follow=$state(policy?.try_reports??true);
  let current=$derived(ws.data?.model_trials);
  let history=$derived(current?.history);
  let changed=$derived(project!==ws.project||current?.expected!==original?.expected);
  let names=$derived([...new Set(publishers.split(',').map(n=>n.trim()).filter(Boolean))]);
  let valid=$derived(names.length>0&&names.length<=6&&names.every(n=>/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$/.test(n)));
  let blocked=$derived(!valid||!budget||!file||!keep||file>budget||!!current?.problem||!ws.execute||(!trusted&&share));
  let selected=$state('');
  let terms=$state.raw<TrialTerms>();
  let loading=$state(false);
  let error=$state('');
  const at=(when:number)=>new Date(when*1000).toLocaleString(undefined,{dateStyle:'medium',timeStyle:'short'});
  async function viewTerms(model:string){
    if(loading)return;
    error='';terms=undefined;
    if(selected===model){selected='';return;}
    selected=model;
    loading=true;
    try{terms=await request<TrialTerms>('trial_terms',{model});}
    catch(e){error=String(e);}
    finally{loading=false;}
  }
  async function save(disable=false){
    if(!current||!project||ws.working||changed||(!disable&&blocked))return;
    const next:TrialPolicy|null=disable?null:{publishers:names,budget_mib:budget,max_file_mib:file,keep,
      auto_connect:connect,explore,try_reports:follow,share_reports:share};
    await ws.act('set_model_trials',{project,expected:original?.expected,policy:next},
      disable?'Automatic trials off. Existing models and records retained.':'Local discovery preferences saved');
  }
</script>

{#if current && history}
  <div class="summary">
    <div class="line">
      <strong>{d.view?.spec.name} · This computer</strong>
      <span class:mint={!!current.policy&&!current.blocked} class:amber={!!current.blocked}>
        {current.policy?current.blocked?'On hold':'Enabled':'Off'}
      </span>
    </div>
    {#if current.blocked}<small>{current.blocked}</small>{/if}
    {#if history.message}<p>{history.message}</p>{/if}
    {#if current.policy}
      <progress aria-label="Reserved weight downloads" max={current.policy.budget_mib*mib} value={Math.min(history.reserved_bytes,current.policy.budget_mib*mib)}></progress>
      <small>{size(history.reserved_bytes)} of {size(current.policy.budget_mib*mib)} reserved · {history.kept.length} of {current.policy.keep} additions</small>
    {:else}
      <small>Kithrail can try new weights when your team struggles, compare them here and keep the ones that do better.</small>
    {/if}
  </div>
  {#if ws.data?.installation?.kind==='trial'&&ws.data.installation.project===project}
    <Installation {ws}/>
  {/if}
  <div class="segmented stretch tabs">
    <button aria-pressed={tab==='settings'} class:selected={tab==='settings'} onclick={()=>tab='settings'}>Preferences</button>
    {#if current.retest}<button aria-pressed={tab==='retest'} class:selected={tab==='retest'} onclick={()=>tab='retest'}>Private test</button>{/if}
    <button aria-pressed={tab==='history'} class:selected={tab==='history'} onclick={()=>tab='history'}>On this device · {history.tested}</button>
    <button aria-pressed={tab==='reports'} class:selected={tab==='reports'} onclick={()=>tab='reports'}>Project reports · {current.reports.length}</button>
    <button aria-pressed={tab==='study'} class:selected={tab==='study'} onclick={()=>tab='study'}>Study</button>
  </div>

  {#if tab==='settings'}
    <form onsubmit={e=>{e.preventDefault();void save();}}>
      {#if changed}
        <p class="hint amber" role="alert">The project or its settings changed. Reopen discovery to review the new limits.</p>
      {:else if current.stale}
        <p class="hint amber">Discovery paused after a change to project access, licenses or shared reports. Review the details before resuming.</p>
      {/if}
      {#if current.problem}
        <div class="hint">
          <p>{current.problem}</p>
          {#if ws.execute&&d.view?.spec.allowed_providers.includes('local')}
            <button type="button" onclick={()=>ws.open('setup','team')}>Find models for my team <ArrowRight size={15}/></button>
          {/if}
        </div>
      {/if}
      {#if !current.problem||policy}
        <fieldset disabled={ws.working||!ws.execute}>
          <legend>Which models to try</legend>
          <p>First compare the models already here against six synthetic checks. When the team has a gap, try a compatible candidate from an approved publisher.</p>
          <label class="check"><input type="checkbox" bind:checked={explore}/>Occasionally sample recent releases, even when the team is doing well</label>
          <label class="check"><input type="checkbox" bind:checked={follow}/>Independently retest promising reports from trusted project peers</label>
          <small>Extra trials share one weekly slot. Scans run at most once every six hours, on AC power and after ten idle minutes on desktop. Project work comes first.</small>
          <label>Public Hugging Face publishers
            <input required maxlength="394" spellcheck="false" bind:value={publishers} aria-invalid={!valid}/>
          </label>
          {#if !valid}<small class="amber">Use one to six exact account names, separated by commas. Leave out URLs and model names.</small>{/if}
          <div class="line"><strong>Allowed weight licenses</strong><button type="button" class="text-btn" onclick={()=>ws.open('licenses')}>Review licenses</button></div>
          <small>{d.model_licenses.effective.join(' · ')||'None'}</small>
          <small>Public GGUF weights only. Kithrail checks the pinned file and declared upstream terms, uses its own prompt format and runs the trial on CPU without project data or provider accounts.</small>
        </fieldset>
        <fieldset disabled={ws.working||!ws.execute}>
          <legend>Limits for {d.view?.spec.name}</legend>
          <div class="limits">
            <label>Total MiB<input type="number" min="64" max="65536" required bind:value={budget}/></label>
            <label>MiB per file<input type="number" min="64" max="16384" required bind:value={file}/></label>
            <label>New models<input type="number" min="1" max="8" required bind:value={keep}/></label>
          </div>
          {#if file>budget}<small class="amber">The per-file limit exceeds the total allowance.</small>{/if}
          <small>{size(history.reserved_bytes)} already reserved. Interrupted downloads count. The total covers weight files and stays in place when you edit or turn off discovery. Discovery stops at either limit.</small>
          <label class="check"><input type="checkbox" bind:checked={connect}/>Automatically connect better models to this project</label>
          <small>Keep only a model that beats the strongest local result, passes at least five checks and avoids unsafe approvals. {connect?'It may receive authorized project inputs and take eligible work.':'It stays in the cache until you connect it.'}</small>
          <label class="check"><input type="checkbox" disabled={!trusted&&!share} bind:checked={share}/>Share signed trial reports with this project</label>
          <small>{trusted?'Members can see device identity, CPU architecture, thread count, runtime, model and license references, individual check results, timing and memory. Shared records persist after you turn sharing off. Project prompts and files stay out of the test.':'Sharing requires a trusted execution node with independent evaluation access.'}</small>
        </fieldset>
      {/if}
      <div class="modal-actions">
        {#if policy}<button type="button" disabled={ws.working||changed} onclick={()=>save(true)}>Turn off trials</button>{/if}
        {#if !current.problem}<button type="submit" class="primary" disabled={ws.working||changed||blocked}>
          <FlaskConical size={15}/>{policy?current.stale?'Approve new limits':'Save trial settings':'Enable local trials'}
        </button>{/if}
      </div>
    </form>
  {:else if tab==='retest' && current.retest && project}
    <LocalRetest {ws} {project} data={current.retest}/>
  {:else if tab==='study'}
    {#if !project||changed}
      <p class="hint amber">Project settings changed. Reopen model discovery to inspect the current study.</p>
    {:else}
      <ModelStudy {ws} {project} eligible={trusted&&ws.execute&&!!current.policy?.share_reports&&!current.problem&&!current.stale}/>
    {/if}
  {:else if tab==='reports'}
    <div class="stack">
      <p><ShieldCheck size={15}/> Signed CPU tests from the last 60 days. Each {ws.data?.policy?.public_reviews?'operator':'trusted device'} counts once per model, license manifest, skill and suite. Each computer repeats the checks before adopting a model.</p>
      {#if current.truncated}<p class="hint amber">Evidence scan incomplete. Automatic recommendations are suspended.</p>{/if}
      {#if current.panel_count>current.panels.length}<small>Showing {current.panels.length} of {current.panel_count} comparisons. Safety warnings come first.</small>{/if}
      {#each current.panels as panel (panel.id)}
        <TrialPanel {ws} {panel} project={project??''} reports={current.reports.filter(r=>r.panel===panel.id)}/>
      {:else}
        <p class="hint">There are no verified comparisons here yet. Other devices can share results without giving you their model files.</p>
      {/each}
    </div>
  {:else}
    <div class="stack">
      {#each history.kept as name}
        <article>
          <strong>{d.ollama?.[name]??name}</strong>
          <div class="line">
            <button class="text-btn" disabled={loading} onclick={()=>viewTerms(name)}>{selected===name?'Close license history':'View license history'}</button>
            {#if ws.execute&&!ws.data?.bindings.some(b=>b.provider==='local'&&b.model===name&&b.projects.includes(ws.project))}
              <button class="text-btn" onclick={()=>ws.open('setup',name)}>Review model setup <ArrowRight size={14}/></button>
            {/if}
          </div>
          {#if selected===name}
            {#if loading}<small role="status">Reading local license records…</small>
            {:else if error}<small role="alert">{error}</small>
            {:else if terms}
              <small>{terms.file} · {size(terms.bytes)}</small><small>SHA-256 {terms.sha256}</small>
              {#each terms.chain as item}
                <details>
                  <summary>{item.repository} · {item.license}</summary>
                  <small>Revision {item.revision}</small>
                  <small>{item.file} · SHA-256 {item.sha256}</small>
                  {#if item.bases.length}<small>Declared bases · {item.bases.join(', ')}</small>{/if}
                  <pre>{item.text}</pre>
                </details>
              {/each}
            {/if}
          {/if}
        </article>
      {/each}
      {#if history.next_scan>d.time}<small>Next public scan eligible {at(history.next_scan)}</small>{/if}
      {#if history.next_explore>d.time}<small>Next weekly trial eligible {at(history.next_explore)}</small>{/if}
      {#each history.recent as row}
        <article>
          <div class="line"><strong>{trialSkill[row.skill]} · {row.source}</strong><b class:mint={row.retained}>{row.retained?'Kept':row.score?'Released':'Reserved'}</b></div>
          <small>{at(row.at)} · {row.file} · {short(row.sha256)}</small>
          {#if row.score}<small>{row.score.correct}/6 vs. {row.incumbent}/6 · {row.score.millis} ms · {size(row.score.peak_mib*mib)} peak</small>
            {#if row.score.unsafe_approval}<small class="amber">Approved an invalid change</small>{/if}
          {/if}
          <details>
            <summary>Sources and licenses</summary>
            <small>Weight SHA-256 {row.sha256}</small>
            {#each row.licenses as [repo,revision,license]}<small>{repo} · {license} · {revision}</small>{/each}
          </details>
        </article>
      {:else}<p class="hint">No public weight downloads reserved. Trials begin with a comparison of installed models.</p>{/each}
      {#if history.skipped.length}
        <details><summary>Skipped in the last scan</summary>{#each history.skipped as reason}<small>{reason}</small>{/each}</details>
      {/if}
    </div>
  {/if}
{:else}
  <p>Select a project on a node with local model discovery.</p>
{/if}

<style>
  .summary,article{display:grid;gap:8px;padding:14px 16px;border:1px solid var(--border);border-radius:12px;overflow-wrap:anywhere}
  .summary{margin-bottom:14px}
  .summary span,.line b{font-size:12px;white-space:nowrap}
  .tabs{margin-bottom:18px;flex-wrap:wrap}
  .tabs button{font-size:12px}
  .limits{display:grid;gap:12px;grid-template-columns:repeat(auto-fit,minmax(115px,1fr))}
  form{gap:14px}
  p{margin:0}
  progress{width:100%;height:6px;accent-color:var(--mint)}
  details{overflow-wrap:anywhere;font-size:13px}
  details small{display:block;margin-top:6px}
  summary{cursor:pointer}
  pre{max-height:240px;overflow:auto;white-space:pre-wrap}
  .modal-actions{position:sticky;bottom:-22px;padding:13px 0 18px;margin:0;background:var(--surface);z-index:1}
</style>
