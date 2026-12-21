<script lang="ts">
  import {onMount} from 'svelte';
  import {Send, RefreshCw} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import {request, short, type Audience} from './client';
  let {ws}:Desk=$props();
  let audience=$state.raw<Audience>();
  let text=$state('');
  let confirmed=$state(false);
  let loading=$state(false);
  let issue=$state('');
  let count=$derived(new Set(audience?.projects.flatMap(p=>p.members)).size);
  const bytes=$derived(new TextEncoder().encode(text.trim()).length);
  async function review(){
    issue='';
    loading=true;
    audience=undefined;
    confirmed=false;
    try{ audience=await request<Audience>('audience'); }
    catch(e){issue=String(e);}
    finally{loading=false;}
  }
  onMount(()=>{void review();});
  async function submit(e:SubmitEvent){
    e.preventDefault();
    if(!confirmed||!audience||!bytes||bytes>12000||ws.working)return;
    const expected=audience.expected;
    confirmed=false;
    await ws.act('announce',{expected,text:text.trim()},'Announcement signed for all owned projects');
  }
</script>
<form onsubmit={submit}>
  <p>Publish the same signed message in the Organization channel of every project you own. Future members can read it in project history. Replies stay in their project.</p>
  <label>Announcement<textarea rows="4" maxlength="12000" placeholder="Share an update across your projects…" required bind:value={text} oninput={()=>confirmed=false}></textarea></label>
  {#if bytes>12000}<small class="amber">Shorten this message to 12,000 bytes.</small>{/if}
  <div class="panel-title">
    <h4>{loading?'Checking recipients…':count+' enrolled '+(count===1?'device':'devices')}</h4>
    <button class="text-btn" type="button" disabled={loading||ws.working} onclick={review}><RefreshCw size={14}/>Review again</button>
  </div>
  {#if issue}<p class="amber" role="alert">{issue}</p>{/if}
  {#each audience?.projects??[] as p}
    <details class="item">
      <summary>{p.name} · {short(p.id)} · {p.members.length} {p.members.length===1?'device':'devices'}</summary>
      <small>Project</small><code>{p.id}</code>
      <small>Devices</small>
      {#each p.members as id}<code>{id===ws.data?.device.id?'This device · ':''}{id}</code>{/each}
    </details>
  {/each}
  <label class="check"><input type="checkbox" disabled={loading||!audience||!bytes} required bind:checked={confirmed}/>I reviewed the message and all recipient projects</label>
  <div class="modal-actions">
    <button type="button" disabled={ws.working} onclick={()=>ws.close()}>Cancel</button>
    <button class="primary" disabled={!confirmed||!audience||!bytes||bytes>12000||ws.working}><Send size={14}/>Send announcement</button>
  </div>
</form>
<style>
  summary{cursor:pointer;overflow-wrap:anywhere}
  small,code{display:block;margin-top:6px;overflow-wrap:anywhere}
  .item{display:block}
</style>
