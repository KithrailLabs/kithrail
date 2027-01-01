<script lang="ts">
  import {request,label,short} from './client';
  import type {Desk} from './workspace.svelte';
  type Part={agent:string;kind:string;contribution:string;chain_id:number;address:string;started_at:number};
  let {ws}:Desk=$props();
  let candidate=$state('');
  let pending=$state(false);
  let parts=$state<Part[]|null>(null);
  let failure=$state('');
  let selected=$state('');
  let consent=$state(false);
  let part=$derived(parts?.find(row=>row.contribution===selected));
  let available=$derived(ws.candidates.some(c=>c.id===candidate));
  let busy=$derived(pending||ws.working||ws.saving);
  function reset(){
    selected='';
    parts=null;
    failure='';
    consent=false;
  }
  async function review(){
    if(!available||busy)return;
    pending=true;
    reset();
    try{
      const record=await request<{candidate:string;parts:Part[]}>('rewards',
        {request:{action:'parts',project:ws.project,candidate}});
      if(record.candidate===candidate)parts=record.parts;
    }catch(e){failure=String(e);}
    finally{pending=false;}
  }
  async function save(){
    if(!part||!consent||busy||!available)return;
    consent=false;
    await ws.save({kind:'work_handoff',project:ws.project,agent:part.agent,candidate,
      role:part.kind,contribution:part.contribution,acknowledge_private:true});
  }
</script>

<details>
  <summary>Export a private contribution</summary>
  <p>Use a private record to verify work in your local test wallet. Saving a record never moves funds or publishes information.</p>
  <label>Candidate change
    <select disabled={busy} bind:value={candidate} onchange={reset}>
      <option value="">Select a change</option>
      {#each ws.candidates as c}
        <option value={c.id}>{short(c.id)} · {ws.view?.tasks[c.task]?.work.title}</option>
      {/each}
    </select>
  </label>
  <button disabled={busy||!available} onclick={review}>Find contributions</button>
  {#if failure}<p class="amber">{failure}</p>{/if}
  {#if parts&&available}
    {#if parts.length}
      <label>Registered contribution
        <select disabled={busy} bind:value={selected} onchange={()=>consent=false}>
          <option value="">Select a contribution</option>
          {#each parts as p}
            <option value={p.contribution}>{label(p.kind)} · {p.agent==='device'?'This computer':ws.name(p.agent)} · {short(p.contribution)}</option>
          {/each}
        </select>
      </label>
      {#if part}
        <p>Admission at {new Date(part.started_at*1000).toLocaleString()} on private chain {part.chain_id}.</p>
        <code>{part.address}</code>
        <p>Only independently verified work can be exported. Share this unencrypted file only with people allowed to see the project’s operator relationships.</p>
        <label class="agree"><input type="checkbox" bind:checked={consent}/>I authorize saving the wallet and device identifiers, operator groups, times and evidence commitments in one private file.</label>
        <button class="primary" disabled={busy||!consent} onclick={save}>Verify and save privately…</button>
      {/if}
    {:else}
      <p>This computer has no eligible registration from before the work started for this change.</p>
    {/if}
  {/if}
</details>

<style>
  details{border-top:1px solid var(--outline);padding-top:12px}
  summary{cursor:pointer;font-weight:550}
  p{line-height:1.5;color:var(--secondary)}
  code{display:block;overflow-wrap:anywhere;white-space:normal}
  label,button{margin-top:12px}
  .agree{display:flex;align-items:start;flex-direction:row;gap:9px}
  .agree input{width:16px;flex-shrink:0}
</style>
