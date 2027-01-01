<script lang="ts">
  import {short,trialSkill,type LocalRetest,type SkillTrial} from './client';
  import type {Desk} from './workspace.svelte';

  let {ws,project,data}:Desk & {project:string;data:LocalRetest}=$props();
  let selected=$state('');
  let skill=$state<SkillTrial>('review');
  let revision=$state('');
  let reviewChange=$state<{expected:string;required:boolean;code?:boolean}|null>(null);
  const skills=Object.keys(trialSkill) as SkillTrial[];
  const sameProject=$derived(project===ws.project);
  const model=$derived(data.models.find(m=>m.binding===selected)??data.models[0]);
  const last=$derived(data.last);
  const active=$derived(last?.stage==='pending'||last?.stage==='running');
  const score=$derived(model?.scores[skill]);
  const frozen=$derived(!!revision&&revision!==data.expected);
  const unavailable=$derived(!sameProject||ws.working||data.busy||!!data.blocked||!model);
  const granted=$derived(data.models.filter(m=>m.review_granted));
  const passing=$derived(granted.filter(m=>m.review?.qualified));
  const canReview=$derived(granted.filter(m=>m.review_permitted));

  function changeReviews(){
    if(!reviewChange||!sameProject||ws.working||reviewChange.expected!==data.expected)return;
    const {expected,required,code}=reviewChange;
    const test=code?{action:'require_both_review_tests'}:{action:'require_review_test',required};
    void ws.act('retest_local',{project,expected,test},
      code?'Both review tests required':required?'Passing review test required':'Existing review grants restored',()=>{
        reviewChange=null;revision='';
      });
  }

  function send(stop:boolean){
    if(!sameProject||ws.working)return;
    if(stop ? !active : unavailable||frozen||revision!==data.expected||active)return;
    const test=stop?{action:'cancel'}:{action:'queue',binding:model.binding,skill};
    void ws.act('retest_local',{project,expected:data.expected,test},
      stop?'Private test cancelled':'One private test queued',()=>{revision='';});
  }
</script>

<section>
  <div>
    <strong>Test an installed model</strong>
    <p>Run six sample questions on this computer. The scores help Kithrail recommend local models. This test uses no project files, provider accounts or downloads. It never shares results or enables a model.</p>
  </div>
  {#if !sameProject}
    <small role="alert" class="amber">The selected project changed. Reopen this panel to continue.</small>
  {:else}
    {#if data.require_review_test!==undefined}
      <article>
        <div class="line">
          <strong>Local reviews on this project</strong>
          <b>{data.require_code_review?'Both tests required':data.require_review_test?'Passing test required':'Existing grants'}</b>
        </div>
        <p>{canReview.length} of {granted.length} local review grants pass the current rule. {passing.length} have a passing test.</p>
        <small>Each reviewer still needs independent authority, resources and permission. This setting leaves implementation, validation and other computers unchanged.</small>
        {#if !granted.length}
          <small class="amber">Connect a local reviewer on a trusted device or use other authorized reviewers.</small>
        {:else if !canReview.length}
          <small class="amber">No local reviewer passes. Test an eligible model below or ask an independent peer to review.</small>
        {/if}
        {#if reviewChange}
          {#if reviewChange.expected!==data.expected}
            <small role="alert" class="amber">Review evidence or permissions changed. Reopen the setting.</small>
          {:else if reviewChange.required}
            <small>Require a current private CPU review test with at least five of six correct and no unsafe approvals. Unqualified reviews in progress will stop. Unresolved shared warnings also block reviews.</small>
            {#if reviewChange.code}
              <small>Also require six correct decisions on seven code changes, including a clear rejection of all four defects. Open Intelligence → Local benchmarks and choose Test review accuracy or Retest reviewer. Enabling this rule starts no tests.</small>
            {:else if data.require_code_review}
              <small>The seven-change code exercise will only affect ranking.</small>
            {/if}
          {:else}
            <small>Existing review grants can run even when a model failed a private test. This leaves warnings and automatic selection restrictions in place.</small>
          {/if}
          <div class="line">
            <button onclick={()=>reviewChange=null}>Cancel change</button>
            <button class="primary" disabled={ws.working||reviewChange.expected!==data.expected} onclick={changeReviews}>Apply review rule</button>
          </div>
        {:else}
          <div class="review-rules">
            {#if data.require_code_review!==undefined}
              <button disabled={ws.working} onclick={()=>reviewChange={expected:data.expected,required:true,code:!data.require_code_review}}>
                {data.require_code_review?'Require the private test only':'Require both review tests'}
              </button>
            {/if}
            <button disabled={ws.working} onclick={()=>reviewChange={expected:data.expected,required:!data.require_review_test}}>
              {data.require_review_test?'Use existing review grants':'Require a passing review test'}
            </button>
          </div>
        {/if}
      </article>
    {/if}
    {#if last}
      <article role="status">
        <div class="line">
          <strong>{last.model}</strong>
          <b class:mint={last.stage==='done'}>{last.stage}</b>
        </div>
        <small>{trialSkill[last.skill]} · {short(last.weights)} · {new Date(last.updated*1000).toLocaleString()}</small>
        <p>{last.message}</p>
        {#if last.score}
          <small>{last.score.correct}/6 correct · {last.score.millis.toLocaleString()} ms · {last.score.peak_mib.toLocaleString()} MiB peak</small>
        {/if}
        {#if active}
          {#if last.stage==='pending'}
            <small class="amber">{data.blocked??data.waiting_for??'Waiting for the next idle scan'}</small>
          {/if}
          <small>Expires {new Date(last.expires*1000).toLocaleString()}</small>
          <button disabled={ws.working} onclick={()=>send(true)}>Cancel private test</button>
        {/if}
      </article>
    {/if}
    <small>
      {#if data.idle_seconds===null}
        Headless Linux has no inactivity requirement.
      {:else}
        This computer must be idle for {data.idle_seconds.toLocaleString()} seconds.
      {/if}
      AC power and free capacity are required. Project work takes priority. Interrupted tests need a fresh request.
    </small>
    {#if data.busy}
      <small class="amber">Another project already has a private test on this computer.</small>
    {:else if !active}
      {#if data.blocked}<small class="amber">{data.blocked}</small>
      {:else if data.waiting_for}<small>Current wait · {data.waiting_for}</small>{/if}
      {#if model}
        <label>Installed model
          <select value={model.binding} onchange={event=>{selected=event.currentTarget.value;revision='';}}>
            {#each data.models as item (item.binding)}
              <option value={item.binding}>{item.model} · {item.binding}</option>
            {/each}
          </select>
        </label>
        <small>{model.license} · {short(model.weights)} · {model.threads} CPU {model.threads===1?'thread':'threads'}</small>
        {#if model.review}
          <article>
            <strong class:mint={model.review.qualified} class:amber={!model.review.qualified}>{model.review.reason}</strong>
            <small>{model.review.next}</small>
            {#if model.review.checked_at}<small>Tested {new Date(model.review.checked_at*1000).toLocaleString()}</small>{/if}
            <small>{model.implementation_granted?'Implementation granted':'No implementation grant'} · {model.review_permitted?'Review grant permitted':model.review_granted?'Review held':'No review grant'}</small>
          </article>
        {/if}
        {#if model.held}
          <small class="amber">Automatic recommendations for these weights are suspended. A fresh review test needs five correct answers and no unsafe approvals. Shared project warnings stay in effect.</small>
        {/if}
        {#if model.warning}
          {@const evidence=model.warning}
          <details>
            <summary>Latest unsafe review · {evidence.cleared?'private hold lifted':'private hold active'}</summary>
            <div class="results">
              <strong>{evidence.score.correct}/6 · Suite {short(evidence.suite)}</strong>
              {#each evidence.score.cases??[] as result,index}
                <span class:amber={result!=='pass'}>{index+1} · {result.replaceAll('_',' ')}</span>
              {/each}
            </div>
            {#if evidence.conditions}
              <small>{evidence.conditions.runtime} · {evidence.conditions.arch} · {evidence.conditions.threads} CPU threads · {evidence.conditions.license}</small>
            {/if}
            {#if evidence.observed}<small>Observed {new Date(evidence.observed*1000).toLocaleString()}</small>{/if}
            {#if evidence.cleared}<small>Cleared {new Date(evidence.cleared*1000).toLocaleString()}</small>{/if}
          </details>
        {/if}
        <label>Skill
          <select bind:value={skill} onchange={()=>revision=''}>
            {#each skills as key}<option value={key}>{trialSkill[key]}</option>{/each}
          </select>
        </label>
        {#if score}
          <div class="results">
            <strong>Latest on this computer · {score.correct}/6</strong>
            {#each score.cases??[] as result,index}
              <span class:mint={result==='pass'} class:amber={result!=='pass'}>{index+1} · {result.replaceAll('_',' ')}</span>
            {/each}
          </div>
        {/if}
        {#if frozen}
          <small class="amber" role="alert">The selection or permissions changed. Review the current details before scheduling.</small>
        {/if}
        {#if !revision||frozen}
          <button disabled={unavailable} onclick={()=>revision=data.expected}>Review private test</button>
        {:else}
          <article>
            <p>Authorize one {trialSkill[skill].toLowerCase()} test for {model.model} in the next 24 hours. This request is separate from automatic tests and stays on this computer.</p>
            <div class="line">
              <button onclick={()=>revision=''}>Back</button>
              <button class="primary" disabled={unavailable} onclick={()=>send(false)}>Queue private test</button>
            </div>
          </article>
        {/if}
      {:else if !data.blocked}
        <small>Connect an eligible local model to this project first.</small>
      {/if}
    {/if}
  {/if}
</section>

<style>
  .review-rules { display:flex; flex-wrap:wrap; gap:8px }
  .review-rules button { white-space:normal; min-width:0; height:auto; padding:9px 12px; }
  section, article, label { display:grid; gap:10px; min-width:0 }
  article { padding:14px; border:1px solid var(--line); border-radius:12px }
  p { margin:3px 0; line-height:1.5 }
  .line, .results { display:flex; flex-wrap:wrap; gap:10px; align-items:center }
  .line { justify-content:space-between }
  .results strong { flex-basis:100% }
  .results span { font-size:12px }
  strong,small,p { overflow-wrap:anywhere }
  select { min-width:0; max-width:100% }
  details small { display:block; margin-top:6px }
  details .results { margin-top:10px }
</style>
