<script lang="ts">
  import {onMount,untrack} from 'svelte';
  import {X, TriangleAlert, CheckCircle2, CircleStop, LoaderCircle} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import type {Dialog} from './client';
  import ProjectForms from './ProjectForms.svelte';
  import Recap from './Recap.svelte';
  import Cargo from './Cargo.svelte';
  import Relocation from './Relocation.svelte';
  import ShareInputs from './ShareInputs.svelte';
  import Revisions from './Revisions.svelte';
  import Announcement from './Announcement.svelte';
  import Billing from './Billing.svelte';
  import ProjectProviders from './ProjectProviders.svelte';
  import ProjectFocus from './ProjectFocus.svelte';
  import ModelLicenses from './ModelLicenses.svelte';
  import Ollama from './Ollama.svelte';
  import NodeForms from './NodeForms.svelte';
  import Details from './Details.svelte';
  import Search from './Search.svelte';
  import Guide from './Guide.svelte';
  import Character from './Character.svelte';
  let {ws}:Desk=$props();
  const {kind}=untrack(()=>ws.modal!);
  // NodeForms freezes the requested grants when it opens. Wait for a real
  // hardware sample before freezing the model list. Keep edits on later gaps.
  let setupReady=$state(untrack(()=>!!ws.data?.health.total_mib));
  $effect(()=>{if(ws.data?.health.total_mib)setupReady=true;});
  const titles:Record<Dialog,string>={
    providers:'Project providers',allocation:'Project focus',licenses:'Model licenses',trials:'Local model discovery',ollama:'Ollama models',guide:'Setup guide',relocate:'Review installation change',revisions:'Compare local commits',cargo:'Offline Rust dependencies',
    create:'Create project',join:'Join project',invite:'Invite a device',setup:'Set up this computer',provider:'Connect a provider',objective:'New objective',
    steer:'Revise objective',plan:'Define tasks',task:'Task details',agent:'Agent profile',note:'Record decision',
    search:'Search workspace',attention:'Attention queue',recap:'Catch up across projects',review:'Candidate review',evidence:'Evidence',settings:'Contribution limits',
    identity:'Device identity',edit:'Edit project specification',pair:'Pair a peer',revoke:'Revoke device access',detach:'Withdraw local access',share:'Share project inputs',
    account:'Account history',ticket:'Connection ticket',portrait:'Character creator',memory:'Decision record',permit:'Authorize candidate',pause:'All owned projects',announce:'Announce to all owned projects'
  };
  let box:HTMLDialogElement;
  // showModal makes the application toolbar inert. Keep the daemon stop
  // reachable even when a provider call has locked the editor.
  let stopConfirmed=$state<boolean>();
  $effect(()=>{if(!ws.working)stopConfirmed=undefined;});
  async function stopLocal(){
    stopConfirmed=undefined;
    const result=await ws.stop();
    if(ws.working)stopConfirmed=result;
  }
  onMount(()=>{
    box.showModal();
    const first=box.querySelector<HTMLInputElement>('input:not([type="checkbox"]):not([type="radio"]),textarea');
    const section=box.querySelector<HTMLElement>('[data-dialog-focus]');
    if(section){
      section.focus({preventScroll:true});
      section.scrollIntoView({block:'start'});
    }else if(first&&!first.readOnly)first.focus();
    else box.querySelector<HTMLButtonElement>('.modal-top .icon')?.focus();
    return ()=>box.close();
  });
</script>
<dialog bind:this={box} aria-labelledby="dialog-title" class:allocating={kind==='allocation'} class:roomy={['review','portrait','agent','plan','edit','evidence','guide','setup','trials','ollama','licenses','allocation','create','objective'].includes(kind)}
  oncancel={e=>{e.preventDefault();if(!ws.working)ws.close();}}
  onclick={e=>{if(e.target===box&&!ws.working)ws.close();}}>
  <div class="modal">
    <div class="modal-top">
      <h2 id="dialog-title">{titles[kind]}</h2>
      <div class="row">
        {#if ws.working||ws.stopping||ws.data?.installation||ws.data?.jobs.length||ws.data?.contribution.enabled}
          <button type="button" class="small-btn danger" title="Cancel jobs and disable local contributions" disabled={ws.stopping} onclick={stopLocal}><CircleStop size={15}/>Stop local</button>
        {/if}
        <button class="icon" aria-label="Close" disabled={ws.working} onclick={()=>ws.close()}><X size={18}/></button>
      </div>
    </div>
    <div class="modal-body">
      {#if ['create','edit','objective','steer','plan','note'].includes(kind)}<ProjectForms {ws}/>
      {:else if kind==='setup'&&!setupReady}
        <p role="status"><LoaderCircle class="spinner" size={16}/> Waiting for the first hardware reading…</p>
        <small>If this continues, close setup and check Resources before choosing local models.</small>
      {:else if ['join','invite','setup','settings','identity','pair','revoke','detach','ticket','pause'].includes(kind)}<NodeForms {ws}/>
      {:else if kind==='relocate'}<Relocation {ws}/>
      {:else if kind==='share'}<ShareInputs {ws}/>
      {:else if kind==='announce'}<Announcement {ws}/>
      {:else if kind==='guide'}<Guide {ws}/>
      {:else if kind==='allocation'}<ProjectFocus {ws}/>
      {:else if kind==='licenses'}<ModelLicenses {ws}/>
      {:else if kind==='trials'}
        {#await import('./ModelTrials.svelte')}
          <p role="status">Opening model discovery…</p>
        {:then discovery}
          <discovery.default {ws}/>
        {:catch}
          <p role="alert">Model discovery could not load. Close this dialog and reopen the dashboard.</p>
        {/await}
      {:else if kind==='ollama'}<Ollama {ws}/>
      {:else if kind==='cargo'}<Cargo {ws}/>
      {:else if kind==='revisions'}<Revisions {ws}/>
      {:else if kind==='account'}<Billing {ws}/>
      {:else if kind==='providers'}<ProjectProviders {ws}/>
      {:else if kind==='provider'}
        {#await import('./ProviderSetup.svelte')}
          <p role="status">Opening provider setup…</p>
        {:then setup}
          <setup.default {ws}/>
        {:catch}
          <p role="alert">Provider setup could not load. Close this dialog and reopen the dashboard.</p>
        {/await}
      {:else if kind==='recap'}<Recap {ws}/>
      {:else if kind==='search'}<Search {ws} compact/>
      {:else if kind==='agent'||kind==='portrait'}<Character {ws}/>
      {:else}<Details {ws}/>{/if}
    </div>
    {#if ws.stopping}<div class="dialog-feedback" role="status"><LoaderCircle class="spinner" size={16}/>Stopping local work…</div>
    {:else if ws.working && stopConfirmed===false}<div class="dialog-feedback error" role="alert"><TriangleAlert size={16}/>Could not confirm the local stop. Retry or check the daemon.</div>
    {:else if ws.working && stopConfirmed}<div class="dialog-feedback mint" role="status"><CheckCircle2 size={16}/>Local work stopped. Waiting for the open request.</div>
    {:else if ws.working && !(['setup','cargo','share','ollama'].includes(kind) && ws.data?.installation)}<div class="dialog-feedback" role="status"><LoaderCircle class="spinner" size={16}/>Applying changes…</div>
    {:else if ws.issue}<div class="dialog-feedback error" role="alert"><TriangleAlert size={16}/>{ws.issue}</div>
    {:else if ws.notice}<div class="dialog-feedback mint" role="status"><CheckCircle2 size={16}/>{ws.notice}</div>{/if}
  </div>
</dialog>
