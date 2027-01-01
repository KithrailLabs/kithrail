<script lang="ts">
  import { Copy, GitPullRequest, Lightbulb } from '@lucide/svelte';
  import type { Desk } from './workspace.svelte';
  let {ws,objective,report=false}:Desk & {objective:string;report?:boolean}=$props();
  let confirming=$state('');
  let origin=$derived(ws.view?.origins?.[objective]);
  let maintenance=$derived(ws.view?.maintenance?.[objective]);
  let item=$derived(ws.view?.objectives[objective]);
  let key=$derived([ws.project,objective,item?.revision].join('/'));
  let body=$derived(item?.title.split('\n').slice(1).join('\n').trim());
</script>
{#if origin && item}
  <div class="source">
    <div class="row">
      {#if origin.kind==='github'}
        {@const issue=origin.issue}
        <button class="text-btn" title="Copy public issue URL" onclick={()=>ws.copy('https://github.com/'+issue.remote+'/issues/'+issue.number)}>
          <Copy size={13}/> {issue.remote}#{issue.number}
        </button>
      {:else}
        {@const parent=origin.candidate}
        <button class="text-btn" onclick={()=>ws.open('review',parent)}>
          <GitPullRequest size={14}/>Follow-up from {ws.name(origin.reviewer)}
        </button>
      {/if}
      {#if item.revision>1}<small>Revised by the team</small>{/if}
      {#if ws.data?.intake?.dismissible?.includes(objective)}
        {#if confirming===key}
          <small>Stop this request and its unfinished tasks. Its history stays available. Future scans skip this request.</small>
          <button class="text-btn" disabled={ws.working} onclick={()=>confirming=''}>Keep working</button>
          <button class="small-btn danger" disabled={ws.working}
            onclick={()=>void ws.act('dismiss_intake',{project:ws.project,objective,revision:item!.revision},
              'Request dismissed. Revise it to bring it back.',()=>confirming='')}>Confirm dismissal</button>
        {:else}
          <button class="text-btn" disabled={ws.working} onclick={()=>confirming=key}>Dismiss request</button>
        {/if}
      {/if}
    </div>
    {#if report&&body}
      <details><summary>{item.revision>1?'Current request':origin.kind==='github'?'Imported report':'Verification criterion'}</summary>
        <p class="prose">{body}</p>
      </details>
    {/if}
  </div>
{:else if maintenance && item}
  <div class="source">
    <button class="text-btn" onclick={()=>ws.open('memory',maintenance!.note)}>
      <Lightbulb size={14}/> {item.revision>1?'Originally suggested':'Suggested'} by {ws.name(maintenance.agent)} · Why this work?
    </button>
    {#if item.revision>1}<small>Revised by the team</small>{/if}
    {#if maintenance.renewal}
      {@const previous=ws.view?.objectives[maintenance.renewal.predecessor]}
      {#if previous}
        <button class="text-btn" disabled={ws.working} onclick={()=>void ws.reveal({
          project:ws.project,objective:previous.id,revision:previous.revision,task:null,candidate:null
        })}>After adoption of {previous.title}</button>
      {/if}
    {/if}
  </div>
{/if}
<style>
  .source{min-width:0;overflow-wrap:anywhere}
  summary{cursor:pointer;font-size:12px;margin-block:4px}
  .prose{white-space:pre-wrap;max-height:220px;overflow:auto}
</style>
