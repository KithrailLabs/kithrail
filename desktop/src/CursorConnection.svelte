<script lang="ts">
  import {invoke} from '@tauri-apps/api/core';
  import {ArrowUpRight, LoaderCircle, RefreshCw} from '@lucide/svelte';
  import {request} from './client';
  import type {Desk} from './workspace.svelte';

  type Action='status'|'login'|'renew'|'forget';
  type Connection={
    editable:boolean;
    renewable?:boolean;
    login:{state:'browser';expires_at:number;expired:boolean}|{state:'manual'|'missing'};
  };
  let {ws,account,onChange}:Desk&{account:string;onChange:()=>void}=$props();
  let days=$state(90);
  let connection=$state<Connection>();
  let pending=$state<Action>();
  let message=$state('');
  let problem=$state('');
  async function update(action:Action){
    if(ws.working)return;
    const current=connection?.login;
    if((action==='forget'||action==='renew')&&current?.state!=='browser')return;
    onChange();
    ws.working=true;
    pending=action;
    problem='';
    message='';
    const scope={
      ...(action==='login'||action==='renew'?{days}:{}),
      ...((action==='renew'||action==='forget')&&current?.state==='browser'?{expires_at:current.expires_at}:{})
    };
    try{
      const result=await invoke<Connection|null>('cursor_login',{action:{action,account,...scope}});
      if(result){
        connection=result;
        if(action==='forget')message='Removed locally. Revoke the Kithrail key separately in the provider dashboard.';
        if(action==='login')message='Saved on this computer. Check the connection below to review eligible models.';
        if(action==='renew')message='Renewed. Revoke the old key in the provider dashboard. Project access and limits are unchanged.';
      }else message='No changes made.';
    }catch(e){
      connection=undefined;
      problem=String(e);
    }finally{
      ws.working=false;
      pending=undefined;
    }
  }
</script>

<fieldset>
  <strong>Cursor browser sign-in</strong>
  <small>Install the Cursor adapter first. The official SDK creates a separate Kithrail key for the selected account. It stays in this computer’s credential store. Signing in grants no project access or spending.</small>
  {#if pending==='login'||pending==='renew'}
    <small><LoaderCircle size={14} class="spinner"/> Review the system prompt and confirm the correct account in your browser.</small>
    <button type="button" onclick={()=>request('cancel_login').catch(e=>problem=String(e))}>Cancel Cursor sign-in</button>
  {:else}
    {#if connection?.login.state==='browser'}
      <p>Browser key {connection.login.expired?'expired':'expires'} {new Date(connection.login.expires_at*1000).toLocaleString()}.</p>
      {#if connection.renewable}
        <small>Renew with the same personal account to keep your agents and call limits. Choose a lifetime that extends the current expiry.</small>
        <label>Renewed key lifetime<select bind:value={days} disabled={ws.working}>
          {#each [30,90,365] as duration}<option value={duration}>{duration} days</option>{/each}
        </select></label>
        <button type="button" disabled={ws.working} onclick={()=>update('renew')}>Renew Cursor login<ArrowUpRight size={14}/></button>
      {:else if connection.editable}
        <small>Revoke the Kithrail key in the provider dashboard before removing this computer’s copy.</small>
        <button type="button" disabled={ws.working} onclick={()=>update('forget')}>Remove local Cursor login</button>
      {:else}
        <small>To renew an enrolled login, pause contributions, settle pending calls and check the login again.</small>
      {/if}
    {:else if connection?.login.state==='manual'}
      <small>A manually added SDK key is saved for this alias. Check the connection below to list models.</small>
    {:else}
      <label>Browser key lifetime<select bind:value={days} disabled={ws.working}>
        {#each [30,90,365] as duration}<option value={duration}>{duration} days</option>{/each}
      </select></label>
      <small>No automatic renewal. To revoke a key, remove it in the provider dashboard.</small>
      <button type="button" disabled={ws.working||connection?.editable===false} onclick={()=>update('login')}>Sign in with Cursor<ArrowUpRight size={14}/></button>
    {/if}
    {#if connection&&!connection.editable}
      <small>To switch owners, withdraw the account and reconcile pending calls. Withdrawal permanently retires that account’s agents.</small>
    {/if}
    <button type="button" disabled={ws.working} onclick={()=>update('status')}><RefreshCw size={14}/>Check saved Cursor login</button>
  {/if}
  {#if message}<small role="status">{message}</small>{/if}
  {#if problem}<p class="warning" role="alert">{problem}</p>{/if}
</fieldset>
