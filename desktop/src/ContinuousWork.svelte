<script lang="ts">
  import { untrack } from 'svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { ChevronRight, ClipboardList, GitPullRequest, Plus, RefreshCw } from '@lucide/svelte';
  import type { Desk } from './workspace.svelte';
  import { elapsed, projectSyncing, type IntakePreview, type IssueHold, type IssueSelection, type SkippedIssue } from './client';
  import Badge from './Badge.svelte';
  import {coverageSummary} from './team';

  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let current=$derived(d.intake!);
  let sources=$derived(ws.view!.spec.repos.filter(r=>r.writable.length));
  const initial=untrack(()=>current.settings);
  let editing=$state(false);
  let repository=$state(untrack(()=>sources.find(r=>r.remote===initial?.issues?.remote)?.name??''));
  // Local imports can use local/<folder> as a placeholder. The same
  // spelling can also identify a real repository selected by its owner.
  let selected=$derived(sources.find(r=>r.name===repository));
  let selection=$state<IssueSelection>(initial?.issues?.selection??'labelled');
  let issueHold=$state<''|IssueHold>(untrack(()=>current.cursor?.issue_hold??''));
  let terms=$derived(repository&&issueHold?issueHold:undefined);
  let holdBlocked=$derived(!!terms&&(!ws.execute||!ws.current||projectSyncing(ws.current)
    ||!d.assigned||!d.enrolled||!d.farm||!!d.farm.clock_hold||!!ws.connectionError||ws.saving||ws.switching));
  let follow=$state(initial?.follow_ups??true);
  let limit=$state(initial?.limit??3);
  let parameters=$derived({repository:repository||null,selection,follow_ups:follow,limit,...(terms?{issue_hold:terms}:{})});
  let stamp=$derived(JSON.stringify([ws.project,d.spec_hash,current.revision,parameters]));
  let result=$state.raw<{stamp:string;data:IntakePreview}>();
  let preview=$derived(result?.stamp===stamp ? result.data : undefined);
  let journal=$derived(current.cursor);
  let delay=$derived((current.capacity?.retry_at??0)>d.time);
  let localRoles=$derived(ws.current ? coverageSummary(ws.current,d.project_focus?.policy.projects) : '');
  let full=$derived(!!current.settings && (!current.settings.issues||current.issues>=current.settings.limit)
    && (!current.settings.follow_ups||current.follow_ups>=current.settings.limit));
  let ready=$derived(!!(repository||follow)&&Number.isInteger(limit)&&limit>=1&&limit<=8&&!holdBlocked);
  const payment:Record<IssueHold,string>={reward:'KITH reward eligibility',funded:'external funding'};
  const modes:Record<IssueSelection,string>={
    labelled:'Only issues labelled kithrail',
    collaborators:'Owners, members and collaborators',
    open:'All eligible public issues',
  };
  const reasons:Record<SkippedIssue['reason'],string>={
    unavailable:'Pull request, locked report or closed issue',
    unverified:'Could not verify the issue details or repository link',
    filtered:'Outside this source selection',
    duplicate:'Already known or repeated on this page',
    too_long:'Shorten the title to at most 512 bytes and the body to at most 8,192 bytes.',
    invalid_text:'Use a clear, single-line title and plain text for the report.',
    reserved:'Reserved work needs a direct instruction from an authorized person.',
  };
  function grouped(rows:SkippedIssue[]){
    const groups=new Map<SkippedIssue['reason'],{count:number;numbers:number[]}>();
    for(const row of rows){
      const group=groups.get(row.reason)??{count:0,numbers:[] as number[]};
      group.count++;
      if('number' in row)group.numbers.push(row.number);
      groups.set(row.reason,group);
    }
    return [...groups];
  }
  function inspect(){
    if(!ready||ws.working)return;
    const token=stamp;
    result=undefined;
    void ws.act<IntakePreview>('inspect_intake',{project:ws.project,request:parameters},'',
      data=>{
        if(stamp!==token)return;
        if(data.project!==ws.project||data.spec!==d.spec_hash||data.issue_hold!==terms
          ||(terms&&(data.device!==d.device.id||data.revision!==current.revision
            ||!data.scope.issues||data.scope.issues.remote!==selected?.remote
            ||data.scope.issues.selection!==selection||data.scope.limit!==limit||data.scope.follow_ups!==follow))){
          ws.issue='Could not verify the issue source or local terms. Check the running daemon and preview again.';
          return;
        }
        result={stamp:token,data};
      });
  }
  async function enable(){
    if(!preview||!ready||ws.working||preview.spec!==d.spec_hash||preview.project!==ws.project||preview.issue_hold!==terms)return;
    if(terms){
      const choice={...parameters,project:ws.project,spec:d.spec_hash,device:d.device.id,
        revision:current.revision,expected:preview.approval};
      ws.working=true;
      ws.issue='';
      try{
        const saved=await invoke<boolean>('enable_held_issues',{selection:choice});
        if(saved){
          editing=false;
          result=undefined;
          ws.notify('New issues will wait for a matching permit on this publisher.');
          await ws.refresh();
        }
      }catch(e){
        result=undefined;
        await ws.refresh();
        ws.issue='Check Continuous work and local holds before retrying. '+String(e);
      }finally{ws.working=false;}
      return;
    }
    void ws.act('enable_intake',{project:ws.project,request:parameters,approval:preview.approval},
      'Continuous work settings saved',()=>{result=undefined;editing=false;});
  }
</script>
{#snippet skipped(rows:SkippedIssue[]|undefined)}
  {#if rows?.length}
    <div class="skipped">
      <small><strong>{rows.length} skipped</strong> · Details on this publisher only</small>
      {#each grouped(rows) as [reason,group]}
        <small class:amber={!!group.numbers.length}>
          {group.numbers.length?group.numbers.map(n=>'#'+n).join(', '):group.count} · {reasons[reason]}
        </small>
      {/each}
    </div>
  {/if}
{/snippet}
<section class="panel continuous">
  <div class="panel-title">
    <h2>Continuous work</h2>
    <Badge value={current.hold?'blocked':current.active?'enabled':'draft'}
      text={current.hold?'On hold':current.active?'Enabled':'Direct requests'}/>
  </div>
  <p>Give the team a request here, or let it pick up work from the repository and accepted reviews. Direct requests have higher priority.</p>
  <div class="row">
    <button class="small-btn" onclick={()=>ws.open('objective')}><Plus size={14}/>New request</button>
    <button class="text-btn" onclick={()=>ws.navigate('Task board')}>Task board<ChevronRight size={14}/></button>
    <button class="text-btn" onclick={()=>ws.open('guide')}>Check setup<ChevronRight size={14}/></button>
  </div>
  {#if current.settings}
    {@const scope=current.settings}
    {#if ws.execute&&localRoles}
      <small>On this computer · {localRoles}. Eligible peers can help with uncovered work.</small>
    {/if}
    {#if d.publication?.route}
      {@const route=d.publication.route}
      <small class:amber={['grant','scope','reconcile','policy'].includes(route.mode)}>{route.detail}</small>
    {/if}
    {#if scope.issues}
      <div class="source">
        <div class="row"><ClipboardList size={16} class="lilac"/><strong>{scope.issues.remote}</strong>
          <small>{current.issues} / {scope.limit} open</small></div>
        <small>{modes[scope.issues.selection]}</small>
        {#if journal}
          {#if journal.issue_hold}
            <small class="amber">New issues require {payment[journal.issue_hold]} on this publisher.</small>
            <small>Open Control center → Local scheduler to plan held work and check permits. Stopping intake leaves existing holds in place.</small>
          {/if}
          {#if journal.last}
            <small>Last scan {elapsed(journal.last,d.time)} · {journal.scanned} checked · {journal.admitted} added</small>
            {@render skipped(journal.skipped)}
          {/if}
          {#if current.issues>=scope.limit}
            <small>Issue intake resumes when a slot opens.</small>
          {:else if !journal.last}
            <small>Waiting for the first scan.</small>
          {:else if !current.hold&&!delay&&journal.next>d.time}
            <small>Next check {new Date(journal.next*1000).toLocaleTimeString()} · Page {journal.page}</small>
          {/if}
          {#if journal.problem}<p class="amber">{journal.problem}</p>{/if}
          {#if current.capacity}
            <small>Public GitHub checks share this computer’s allowance. {current.capacity.available} requests available · 2 per scan.</small>
            {#if delay}
              <small class="amber">Public checks can resume after {new Date(current.capacity.retry_at*1000).toLocaleString()}. Direct requests and review follow-ups continue.</small>
            {/if}
          {/if}
        {/if}
      </div>
    {/if}
    {#if scope.follow_ups}
      <div class="source">
        <div class="row"><GitPullRequest size={16} class="lilac"/><strong>Review follow-ups</strong>
          <small>{current.follow_ups} / {scope.limit} open</small></div>
        <small>One optional improvement per accepted change. Each goes through its own checks and reviews.</small>
      </div>
    {/if}
  {/if}
  {#if current.hold}<p class="hint amber">{current.hold}</p>{/if}
  {#if !current.publisher}
    <small>The project publisher controls incoming work.</small>
  {:else}
    {#if !d.enrolled}<p>Connect the checkout on this computer to configure incoming work.</p>{/if}
    <div class="row">
      {#if d.enrolled}
        <button class="small-btn" disabled={ws.working} onclick={()=>{editing=!editing;result=undefined;}}>
          {editing?'Cancel':current.active?'Edit sources':'Choose sources'}
        </button>
      {/if}
      {#if !editing&&current.active&&current.settings}
        <button class="small-btn" disabled={ws.working||!!current.hold||full||delay}
          onclick={()=>void ws.act('check_intake',{project:ws.project},'Checked continuous work')}>
          <RefreshCw size={13}/>Check now
        </button>
      {/if}
      {#if !editing && current.revision && (current.active||current.hold)}
        <button class="small-btn danger" disabled={ws.working}
          onclick={()=>void ws.act('disable_intake',{project:ws.project,revision:current.revision},'Intake stopped. Existing objectives stay in the queue.')}>
          Stop intake
        </button>
      {/if}
    </div>
    {#if editing && d.enrolled}
      <div class="stack editor">
        <label>Public GitHub issues
          <select bind:value={repository} disabled={ws.working}>
            <option value="">Off</option>
            {#each sources as repo}<option value={repo.name}>{repo.remote}</option>{/each}
          </select>
        </label>
        {#if repository}
          {#if selected?.remote.startsWith('local/')}
            <p class="hint amber">Check the GitHub path before previewing. Kithrail uses <strong>{selected.remote}</strong> as a local name when it can’t identify a GitHub origin. Preview sends this path to GitHub. Choose Off to keep the name private.</p>
          {/if}
          <label>Admit open issues from
            <select bind:value={selection} disabled={ws.working}>
              {#each Object.entries(modes) as [key,label]}<option value={key}>{label}</option>{/each}
            </select>
          </label>
          {#if selection==='open'}<p class="hint amber">Any GitHub user can submit work that uses your authorized compute and model allowances.</p>{/if}
          <label>New issue work on this publisher
            <select bind:value={issueHold} disabled={ws.working}>
              <option value="">Use ordinary project permissions</option>
              <option value="reward">Wait for a KITH reward permit</option>
              <option value="funded">Wait for external funding</option>
            </select>
          </label>
          {#if terms}
            <small>Only this publisher waits for a paid permit. Other authorized devices can start. Existing work, direct requests and review follow-ups keep their terms. No payment is guaranteed.</small>
            {#if holdBlocked}
              <small role="alert" class="amber">{d.farm?.clock_hold||'Check the connection, project sync and local execution access. Your payment choice stays selected.'}</small>
            {/if}
          {:else if journal?.issue_hold}
            <small class="amber">New issues may run unpaid on this publisher. Existing holds stay in place.</small>
          {/if}
          <small>Preview contacts GitHub anonymously. The publisher reads one page every 15 minutes. Reports become snapshots. Later edits and closures leave queued objectives unchanged.</small>
        {:else}
          <small>Direct requests and review follow-ups work without GitHub. With issues off, preview makes no GitHub request.</small>
        {/if}
        <label class="check"><input type="checkbox" bind:checked={follow} disabled={ws.working}/>
          Queue optional improvements after acceptance
        </label>
        <label>Open objectives per source
          <input type="number" min="1" max="8" step="1" bind:value={limit} disabled={ws.working}/>
        </label>
        {#if !ready}<small>Choose one or both sources and a limit from 1 to 8.</small>{/if}
        {#if preview}
          <div class="hint">
            <strong>Confirm incoming work</strong>
            {#if preview.scope.issues}
              <p>{preview.scope.issues.remote} · GitHub ID {preview.scope.issues.repository_id}</p>
              <small>{preview.scanned} checked · {preview.eligible?.length} eligible on this page{preview.more?' · More pages possible':''}</small>
              {@render skipped(preview.skipped)}
              {#each preview.eligible?.slice(0,limit)??[] as report}
                <p>#{report.number} · {report.title}</p>
              {/each}
            {/if}
            {#if terms}
              <p>Require {payment[terms]} for each new issue here. The native confirmation checks GitHub again. Publication settings and spending limits stay the same.</p>
            {:else}
              <p>The team can start eligible work using existing permissions. Publication settings and spending limits stay the same.</p>
            {/if}
            <button class="primary" disabled={ws.working||!ready} onclick={enable}>{terms?'Review issue holds…':'Enable continuous work'}</button>
          </div>
        {:else}
          <button disabled={!ready||ws.working} onclick={inspect}>Preview sources</button>
        {/if}
      </div>
    {/if}
  {/if}
</section>
<style>
  .continuous{display:flex;flex-direction:column;gap:12px;overflow-wrap:anywhere}
  .continuous :is(.panel-title,p){margin:0}
  .source,.editor{border-top:1px solid var(--line);padding-top:12px}
  .source,.editor label:not(.check),.hint{display:grid;gap:7px}
  .skipped{display:grid;gap:5px;padding-inline-start:10px;border-left:2px solid var(--line)}
  .editor :is(input:not([type=checkbox]),select){min-width:0;width:100%}
  .hint button{justify-self:start}
</style>
