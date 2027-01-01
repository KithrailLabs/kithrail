<script lang="ts">
  import { ArrowUpRight, Copy, GitPullRequest } from '@lucide/svelte';
  import type { Desk } from './workspace.svelte';
  import { short } from './client';
  import Badge from './Badge.svelte';
  import PublisherSetup from './PublisherSetup.svelte';
  let {ws}:Desk=$props();
  let info=$derived(ws.data?.publication);
  let confirm=$state(false);
  let project=$derived(ws.project);
  $effect(()=>{if(project)confirm=false;});
</script>
{#if info}
  {#if info.outstanding}
    {@const journal=info.outstanding}
    <div class="hint" class:amber={journal.stale||journal.merged>0}>
      <GitPullRequest size={17}/>
      <div>
        <strong>{journal.stale?'Publication needs reconciliation':journal.merged?'Partial publication':'Publication in progress'}</strong>
        <p>{journal.staged} of {journal.repositories} pull requests staged · {journal.merged} merges recorded</p>
        {#if journal.stale}
          <p>This change no longer qualifies for publication. Check every pull request and branch tip before publishing more work. Canceling a task leaves existing pull requests and merges in place.</p>
          {#if ws.owner||info.designated_here}
            <p>Pause the project and resolve open pull requests. Record any merged revisions in the project specification and run the checks again.</p>
            {#if info.paused}
              <button class="text-btn" onclick={()=>ws.open('edit')}>Review project specification<ArrowUpRight size={14}/></button>
            {/if}
          {:else}
            <p>The owner or designated publisher must reconcile the project specification.</p>
          {/if}
        {/if}
        <button class="text-btn" onclick={()=>ws.open('review',journal.id)}>View publication evidence<ArrowUpRight size={14}/></button>
      </div>
    </div>
  {/if}
  <details class="item">
    <summary>Publication settings</summary>
    <div class="stack">
      {#if info.route}<p>{info.route.detail}</p>{/if}
      <div class="line"><small>Designated publisher</small>
        <button class="text-btn" onclick={()=>ws.copy(info!.publisher)}>
          {info.designated_here?'This computer':ws.device(info.publisher)} · {short(info.publisher)}<Copy size={13}/>
        </button>
      </div>
      <div class="line"><span>Project specification</span><Badge value={info.project_enabled?'enabled':'draft'} text={info.project_enabled?'Enabled':'Proposals only'}/></div>
      <div class="line"><span>Signed owner policy</span><Badge value={info.policy_enabled?'enabled':'draft'} text={info.policy_enabled?'Authorized':'Disabled'}/></div>
      {#if info.designated_here}
        <div class="line"><span>Local GitHub App grant</span><Badge value={info.local_valid?'enabled':info.local?'blocked':'draft'} text={info.local_valid?'Valid':info.local?'Inactive':'None'}/></div>
        {#if !info.dispatch_enabled||info.paused}<small>{info.paused?'Project paused.':'Local work is paused.'}</small>{/if}
      {:else}
        <small>The GitHub App grant and credentials stay on the designated computer.</small>
      {/if}
      {#if info.local}
        <small>App {info.local.app_id} · Installation {info.local.installation_id} · Expires {new Date(info.local.expires*1000).toLocaleString()}</small>
        {#each Object.values(info.local.repositories) as repo}
          <div><strong>{repo.remote} · {repo.branch}</strong>
            <div class="line"><small>Approved visibility</small><Badge value={repo.visibility==='public'?'permission':'draft'} text={repo.visibility??'private'}/></div>
            {#if repo.visibility==='public'}<small>Anyone can read staged changes, even before a merge.</small>{/if}
            {#each Object.entries(repo.checks) as [check,app]}
              <div class="line"><code>{check}</code><small>App {app}</small></div>
            {/each}
          </div>
        {/each}
        <p>Kithrail checks the approved visibility before each write. Each merge requires valid evidence and fresh branch checks. A local grant cannot guarantee that GitHub will accept a merge.</p>
        {#if confirm}
          <div class="hint amber">Stop publication on this device. This leaves the credential, existing pull requests, completed merges and all other grants intact.</div>
        {/if}
        <button class="danger" disabled={ws.working} onclick={()=>{if(confirm)void ws.act('withdraw_publisher',{project},'Local publication withdrawn');else confirm=true;}}>
          {confirm?'Confirm withdrawal':'Withdraw local publication'}
        </button>
      {:else if info.designated_here}
        {#key project}
          <PublisherSetup {ws}/>
        {/key}
      {/if}
    </div>
  </details>
{/if}
<style>
  details{margin-top:12px}
  summary{cursor:pointer;font-weight:550}
  .stack{margin-top:16px}
  code{overflow-wrap:anywhere;white-space:normal}
</style>
