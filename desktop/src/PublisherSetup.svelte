<script lang="ts">
  import { GitPullRequest, KeyRound, ShieldCheck } from '@lucide/svelte';
  import { reviewPublication, short, type PublisherAction, type PublisherInspection } from './client';
  import type { Desk } from './workspace.svelte';
  let {ws}:Desk=$props();
  let info=$derived(ws.data!.publication!);
  let owner=$derived(info.node===info.owner);
  let app=$state('');
  let installation=$state('');
  let hours=$state(24);
  let saved=$state('');
  let result=$state<{inspection:PublisherInspection;state:string;selected:string}|null>(null);
  let selected=$derived([app,installation,hours].join('/'));
  let active=$derived(result?.state===info.state&&result.selected===selected?result.inspection:null);
  let validIds=$derived([app,installation].every(v=>/^[1-9][0-9]*$/.test(v)&&Number.isSafeInteger(Number(v))));
  let validHours=$derived(Number.isInteger(hours)&&hours>=1&&hours<=168);
  let allow=$derived(info.project_enabled&&info.policy_enabled&&info.enrolled&&!info.paused&&!info.outstanding?.stale);
  let busy=$derived(ws.working);
  $effect(()=>{
    const cached=result;
    if(!cached)return;
    if(cached.state!==info.state||cached.selected!==selected){result=null;return;}
    const expiry=setTimeout(()=>{if(result===cached)result=null;},300000);
    return ()=>clearTimeout(expiry);
  });
  async function review(action:PublisherAction){
    if(busy||ws.data?.example||!info?.designated_here||info.local||ws.project!==info.project)return;
    const project=ws.project;
    const state=info.state;
    const pick=selected;
    ws.working=true;
    ws.issue='';
    result=null;
    try{
      const reply=await reviewPublication(project,state,action);
      if(!reply||project!==ws.project)return;
      if('verified' in reply){
        if(reply.verified&&state===info.state&&pick===selected)
          result={inspection:reply,state,selected:pick};
      }else if('created' in reply){
        saved=app+'/'+installation;
        ws.notify('GitHub App key added to this computer');
      }else if('installed' in reply){
        ws.notify('Local publication grant saved');
      }else if(action.operation==='mode'){
        ws.notify('Project revised. Review local inputs and any issue intake.');
      }else ws.notify('Signed publisher policy updated');
    }catch(e){ws.issue=String(e);}
    finally{ws.working=false;await ws.refresh();}
  }
</script>
{#if !ws.data?.example&&info?.designated_here&&!info.local}
  {#if !ws.view?.spec.checks.length}
    <p>Add mandatory project checks before setting up a publisher.</p>
  {:else if info.outstanding?.stale}
    <p>Resolve the staged publication before authorizing further work.</p>
  {:else}
    <section class="stack">
      <strong>Automatic GitHub publication</strong>
      <p>Use a dedicated GitHub App on protected branches. Kithrail requires strict checks tied to their source Apps. On public repositories, anyone can see branches and pull requests before merge.</p>
      {#if owner&&!info.outstanding}
        {#if !info.policy_enabled}
          {#if !info.project_enabled}
            <p>Inspect a repository below while it stays in proposal mode. Changing the mode revises the shared project, clears shared inputs and issue intake, and requires fresh review of local access.</p>
          {/if}
          <button disabled={busy} onclick={()=>review({operation:'mode',enabled:!info.project_enabled})}>
            {info.project_enabled?'Return to proposals only':'Prepare project for publication'}
          </button>
        {/if}
        {#if info.project_enabled}
          <button disabled={busy} onclick={()=>review({operation:'policy',enabled:!info.policy_enabled})}>
            <ShieldCheck size={15}/>{info.policy_enabled?'Disable publisher policy':'Review publisher policy'}
          </button>
        {/if}
      {:else if !owner&&!info.policy_enabled}
        <p>The owner must authorize this designated publisher in the project policy.</p>
      {/if}
      {#if !info.enrolled}
        <p>Review approved checkouts and the environment on this computer before inspecting GitHub.</p>
        <button disabled={busy} onclick={()=>ws.open('setup','environment')}>Review project access</button>
      {:else}
        <div class="fields">
          <label>GitHub App ID<input inputmode="numeric" placeholder="App ID" bind:value={app} disabled={busy}/></label>
          <label>Installation ID<input inputmode="numeric" placeholder="Installation ID" bind:value={installation} disabled={busy}/></label>
        </div>
        {#if app&&installation&&!validIds}<small class="amber">Use the numeric App and installation IDs from GitHub.</small>{/if}
        {#if validIds&&saved===app+'/'+installation}
          <small>Key stored on this computer.</small>
        {:else}
          <button disabled={busy||!validIds} onclick={()=>review({operation:'key',app_id:Number(app),installation_id:Number(installation)})}>
            <KeyRound size={14}/>Add GitHub App key
          </button>
          <small>Choose the original PEM file in the system dialog. Skip this step if the key is already stored.</small>
        {/if}
        <label>Proposed grant in hours<input type="number" min="1" max="168" step="1" disabled={busy} bind:value={hours}/></label>
        <button disabled={busy||!validIds||!validHours} onclick={()=>review({operation:'inspect',app_id:Number(app),installation_id:Number(installation),hours})}>
          <ShieldCheck size={14}/>Inspect GitHub read-only
        </button>
        {#if active}
          <div class="item stack">
            <strong>Verified GitHub targets</strong>
            <small>App {active.scope.app_id} · Installation {active.scope.installation_id}</small>
            {#each Object.entries(active.scope.repositories) as [id,repo]}
              <div>
                <strong>{repo.remote} · {repo.branch} · {repo.visibility}</strong>
                <p>Repository {repo.repository_id} · Current commit <code title={active.remote_revisions[id]}>{short(active.remote_revisions[id])}</code></p>
                {#each Object.entries(repo.checks) as [label,producer]}
                  <div class="line"><code><bdi>{label}</bdi></code><small>App {producer}</small></div>
                {/each}
              </div>
            {/each}
            {#if active.eligible&&active.approval&&allow}
              {@const approval=active.approval}
              <p>Review within five minutes. A confirmed grant lets this device publish eligible changes until {new Date(active.scope.expires*1000).toLocaleString()}. GitHub targets and checks are verified again.</p>
              <button class="primary" disabled={busy} onclick={()=>review({operation:'enable',approval})}>
                <GitPullRequest size={15}/>Review automatic merges
              </button>
            {:else}
              <p>Inspection completed without enabling publication. Review project mode, policy and pause settings, then inspect again.</p>
            {/if}
          </div>
        {/if}
      {/if}
    </section>
  {/if}
{/if}
<style>
  section{padding-top:14px;border-top:1px solid var(--line)}
  input, .fields, .stack{min-width:0}
  code,strong{white-space:normal;overflow-wrap:anywhere}
  small{line-height:1.5}
  .fields{grid-template-columns:repeat(auto-fit,minmax(min(125px,100%),1fr))}
</style>
