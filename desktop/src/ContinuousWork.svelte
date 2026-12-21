<script lang="ts">
  import { untrack } from 'svelte';
  import { ChevronRight, ClipboardList, GitPullRequest, Plus, RefreshCw } from '@lucide/svelte';
  import type { Desk } from './workspace.svelte';
  import { elapsed, type IntakePreview, type IssueSelection } from './client';
  import Badge from './Badge.svelte';
  import {coverageSummary} from './team';

  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let current=$derived(d.intake!);
  let sources=$derived(ws.view!.spec.repos.filter(r=>r.writable.length));
  const initial=untrack(()=>current.settings);
  let editing=$state(false);
  let repository=$state(untrack(()=>sources.find(r=>r.remote===initial?.issues?.remote)?.name??''));
  let selection=$state<IssueSelection>(initial?.issues?.selection??'labelled');
  let follow=$state(initial?.follow_ups??true);
  let limit=$state(initial?.limit??3);
  let parameters=$derived({repository:repository||null,selection,follow_ups:follow,limit});
  let stamp=$derived(JSON.stringify([ws.project,d.spec_hash,current.revision,parameters]));
  let result=$state.raw<{stamp:string;data:IntakePreview}>();
  let preview=$derived(result?.stamp===stamp ? result.data : undefined);
  let journal=$derived(current.cursor);
  let localRoles=$derived(ws.current ? coverageSummary(ws.current,d.project_focus?.policy.projects) : '');
  let full=$derived(!!current.settings && (!current.settings.issues||current.issues>=current.settings.limit)
    && (!current.settings.follow_ups||current.follow_ups>=current.settings.limit));
  let ready=$derived(!!(repository||follow)&&Number.isInteger(limit)&&limit>=1&&limit<=8);
  const modes:Record<IssueSelection,string>={
    labelled:'Only issues labelled kithrail',
    collaborators:'Owners, members and collaborators',
    open:'All eligible public issues',
  };
  function inspect(){
    const token=stamp;
    result=undefined;
    void ws.act<IntakePreview>('inspect_intake',{project:ws.project,request:parameters},'',
      data=>{if(stamp===token)result={stamp:token,data};});
  }
  function enable(){
    if(!preview||preview.spec!==d.spec_hash||preview.project!==ws.project)return;
    void ws.act('enable_intake',{project:ws.project,request:parameters,approval:preview.approval},
      'Continuous work settings saved',()=>{result=undefined;editing=false;});
  }
</script>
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
          {#if current.issues>=scope.limit}
            <small>Issue intake resumes when a slot opens.</small>
          {:else if journal.last}
            <small>Last scan {elapsed(journal.last,d.time)} · {journal.scanned} checked · {journal.admitted} added</small>
            {#if !current.hold&&journal.next>d.time}
              <small>Next check {new Date(journal.next*1000).toLocaleTimeString()} · Page {journal.page}</small>
            {/if}
          {:else}<small>Waiting for the first scan.</small>{/if}
          {#if journal.problem}<p class="amber">{journal.problem}</p>{/if}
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
        <button class="small-btn" disabled={ws.working||!!current.hold||full}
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
          <label>Admit open issues from
            <select bind:value={selection} disabled={ws.working}>
              {#each Object.entries(modes) as [key,label]}<option value={key}>{label}</option>{/each}
            </select>
          </label>
          {#if selection==='open'}<p class="hint amber">Any GitHub user can submit work that uses your authorized compute and model allowances.</p>{/if}
          <small>Preview contacts GitHub anonymously. The publisher reads one page every 15 minutes. Reports become snapshots. Later edits and closures leave queued objectives unchanged.</small>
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
              {#each preview.eligible?.slice(0,limit)??[] as report}
                <p>#{report.number} · {report.title}</p>
              {/each}
            {/if}
            <p>The team can start eligible work using existing permissions. Publication settings and spending limits stay the same.</p>
            <button class="primary" disabled={ws.working||!ready} onclick={enable}>Enable continuous work</button>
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
  .editor :is(input:not([type=checkbox]),select){min-width:0;width:100%}
  .hint button{justify-self:start}
</style>
