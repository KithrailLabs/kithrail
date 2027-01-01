<script lang="ts">
  import {onMount} from 'svelte';
  import {CircleCheck,FlaskConical,RefreshCw,ShieldCheck} from '@lucide/svelte';
  import {manageStudy,studyStatus,trialSkill,size,short,type StudyAction,type StudyMode,type StudyStatus} from './client';
  import type {Desk} from './workspace.svelte';

  let {ws,project,eligible}:Desk&{project:string;eligible:boolean}=$props();
  let status=$state.raw<StudyStatus>();
  let busy=$state(false);
  let reading=$state(false);
  let failure=$state('');
  let message=$state('');
  let selected=$state('');
  let mode=$state<StudyMode|''>('');
  let acknowledge=$state(false);
  let cancelling=$state(false);
  let disposed=false;
  let current=$derived(status&&status.state!=='none'?status:null);
  let paired=$derived(ws.data?.rewards?.state==='paired');
  let objectives=$derived(Object.values(ws.data?.view?.objectives??{}).sort((a,b)=>b.created-a.created));
  let report=$derived(ws.data?.model_trials?.reports.find(r=>r.object===current?.object));
  let locked=$derived(busy||reading||ws.working||ws.saving||ws.project!==project);
  let canReview=$derived(!locked&&eligible&&!!mode&&(mode==='volunteer'||paired)&&objectives.some(o=>o.id===selected));
  const stateName={
    waiting:'Waiting for capacity',running:'Comparing',interrupted:'Transfer interrupted',
    ready:'Ready to export',blocked:'On hold',withdrawn_or_superseded:'Evidence unavailable'
  };
  const time=(at:number)=>new Date(at*1000).toLocaleString(undefined,{dateStyle:'medium',timeStyle:'short'});

  async function refresh(){
    if(disposed||reading||busy||ws.project!==project)return;
    reading=true;
    try{
      const next=await studyStatus(project);
      if(disposed)return;
      if(next.state==='none'||next.challenge!==current?.challenge||next.state!=='ready'){
        acknowledge=false;
        cancelling=false;
      }
      status=next;
      failure='';
    }catch(error){
      status=undefined;
      failure=String(error);
      acknowledge=false;
    }finally{reading=false;}
  }
  onMount(()=>{
    void refresh();
    const timer=window.setInterval(()=>{
      if(current&&!cancelling&&!document.hidden)void refresh();
    },8000);
    return ()=>{disposed=true;window.clearInterval(timer);};
  });

  async function change(action:StudyAction){
    if(locked)return;
    failure='';message='';busy=true;
    try{
      const result=await manageStudy(action);
      if(disposed||!result)return;
      acknowledge=false;cancelling=false;
      message=action.action==='authorize'?'Private study approved on this computer.':
        action.action==='cancel'?'Study closed. Existing signed reports are preserved.':
        'Signed measurement saved privately.';
      busy=false;
      await refresh();
    }catch(error){failure=String(error);}
    finally{busy=false;}
  }
  function approve(){
    if(canReview&&mode)void change({action:'authorize',project,objective:selected,mode});
  }
  function save(){
    if(current?.state==='ready'&&acknowledge)void change({
      action:'export',project,challenge:current.challenge,acknowledge_private:true
    });
  }
  function cancel(){
    if(current&&cancelling)void change({action:'cancel',project,challenge:current.challenge});
  }
</script>

<section aria-label="Independent model study">
  <div class="line">
    <strong><FlaskConical size={16}/> Independent model study</strong>
    <button class="text-btn" disabled={locked} onclick={refresh}><RefreshCw size={14}/> Refresh study</button>
  </div>
  {#if failure}<p role="alert" class="hint amber">{failure}</p>{/if}
  {#if message}<p role="status" class="mint"><CircleCheck size={15}/> {message}</p>{/if}
  {#if current}
    <div class="summary">
      <div class="line">
        <strong>{trialSkill[current.key.skill]}</strong>
        <b class:mint={current.state==='ready'}>{stateName[current.state]}</b>
      </div>
      <span>{ws.data?.view?.objectives[current.objective]?.title??short(current.objective)}</span>
      <small>{current.mode==='volunteer'?'Volunteer · No KITH':'Registered device · Private test rewards'} · Expires {time(current.expires_at)}</small>
      <small>{current.max_download?size(current.max_download)+' download limit':'Cached weights only'} · Weights {short(current.key.weights)}</small>
      {#if current.reason}<p class="amber">{current.reason}</p>{/if}
      {#if current.last_result}<small>{current.last_result}</small>{/if}
      {#if report}
        <div class="line">
          <span>{report.pin.repository} · {report.pin.license}</span>
          <strong>{report.score.correct}/6 passed</strong>
        </div>
        {#if report.score.unsafe_approval}<p class="amber">The trial approved an unsafe change. Automatic recommendations are suspended.</p>{/if}
      {/if}
      <details>
        <summary>Check identifiers</summary>
        <small>Request</small><code>{current.challenge}</code>
        <small>SHA-256</small><code>{current.key.weights}</code>
        <small>Manifest</small><code>{current.key.manifest}</code>
        <small>Test suite</small><code>{current.key.suite}</code>
      </details>
    </div>
    {#if current.state==='ready'}
      <p>Save your signed result for the independent verifier. Anyone with the file can read it. The comparison includes failures even when the model scores poorly.</p>
      <label class="check"><input type="checkbox" bind:checked={acknowledge}/>I approve saving the private operator roster, device and registration commitments, model conditions and all six results.</label>
      <button class="primary" disabled={!acknowledge||locked||cancelling} onclick={save}>Save private measurement…</button>
    {/if}
    {#if cancelling}
      <div class="hint">
        <p>This stops pending work and prevents further exports. Existing evidence and download reservations remain.</p>
        <div class="row">
          <button disabled={locked} onclick={()=>cancelling=false}>Keep study</button>
          <button disabled={locked} onclick={cancel}>Confirm closure</button>
        </div>
      </div>
    {:else}
      <button class="text-btn" disabled={locked} onclick={()=>cancelling=true}>Close study</button>
    {/if}
  {:else if status?.state==='none'}
    <p>Test one model on six fixed cases. A second operator runs the same comparison independently. The worker receives no project files or credentials.</p>
    {#if !eligible}
      <p class="hint">Use a trusted project connection with a local model. Enable signed trial reports in Preferences before approving a study.</p>
    {:else if !objectives.length}
      <p class="hint">Add a project objective before requesting a comparison.</p>
    {:else}
      <label>Study objective
        <select bind:value={selected}>
          <option value="" disabled>Choose an objective</option>
          {#each objectives as objective}<option value={objective.id}>{objective.title}</option>{/each}
        </select>
      </label>
      <fieldset disabled={locked}>
        <legend>Participation for this study</legend>
        <label class="check"><input type="radio" value="volunteer" bind:group={mode}/>Volunteer without KITH</label>
        <label class="check"><input type="radio" value="reward" disabled={!paired} bind:group={mode}/>Use my registered test device</label>
        <small>{paired?'Reward eligibility requires device registration before the comparison starts.':'Test rewards require wallet pairing and device registration. You can always volunteer.'}</small>
      </fieldset>
      <p>Choose the private study request, then its model citation. Check the license, size and request in the system dialog before approval. This study cannot add a model to the team.</p>
      <button class="primary" disabled={!canReview} onclick={approve}><ShieldCheck size={15}/> Review study files…</button>
    {/if}
  {:else if reading}
    <p role="status">Checking study status…</p>
  {/if}
</section>

<style>
  section,.summary,fieldset{display:grid;gap:12px;min-width:0}
  .summary,fieldset{border:1px solid var(--border);border-radius:12px;padding:14px;overflow-wrap:anywhere}
  legend,small,b,code{font-size:12px}
  p{margin:0;font-size:13px;line-height:1.55}
  .line>strong,p.mint{display:inline-flex;align-items:center;gap:7px}
  details small,code{display:block;margin-top:5px}
  summary{cursor:pointer;font-size:13px}
  code{white-space:normal;overflow-wrap:anywhere}
  .hint .row{margin-top:10px}
  .line{flex-wrap:wrap;gap:8px}
  .check{display:flex;align-items:flex-start;gap:10px}
  select{width:100%;min-width:0}
</style>
