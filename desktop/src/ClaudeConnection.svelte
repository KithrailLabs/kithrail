<script lang="ts">
  import {ArrowUpRight, LoaderCircle, RefreshCw} from '@lucide/svelte';
  import {claudeCodeAuth, cancelClaudeCodeLogin, label, type ClaudeCodeAction, type ClaudeCodeStatus} from './client';
  import type {Desk} from './workspace.svelte';
  import Badge from './Badge.svelte';

  let {ws,onChange}:Desk&{onChange?:()=>void}=$props();
  let connection=$state<ClaudeCodeStatus>();
  let pending=$state<ClaudeCodeAction>();
  let confirmExit=$state(false);
  let problem=$state('');
  let canEnter=$derived(!connection||connection.state==='signed_out'||connection.state==='expired');
  async function update(action:ClaudeCodeAction){
    if(ws.working)return;
    onChange?.();
    ws.working=true;
    ws.issue='';
    problem='';
    pending=action;
    confirmExit=false;
    try{connection=await claudeCodeAuth(action);}
    catch(e){connection=undefined;problem=String(e);}
    finally{pending=undefined;ws.working=false;}
  }
  async function cancel(){
    try{await cancelClaudeCodeLogin();}
    catch(e){problem=String(e);}
  }
</script>

<fieldset class="connection">
  <div class="line">
    <strong>Claude Code subscription</strong>
    {#if connection?.state==='connected'}
      <Badge value="passed" text={'Connected · '+label(connection.plan)}/>
    {:else if connection}
      <Badge value={connection.state==='signed_out'?'disabled':'blocked'} text={label(connection.state)}/>
    {/if}
  </div>
  {#if pending==='login'}
    <small role="status"><LoaderCircle class="spinner" size={14}/> Finish sign-in in your browser. Review the permissions requested by Claude Code.</small>
    <button type="button" onclick={cancel}>Cancel sign-in</button>
  {:else if confirmExit}
    <p>Sign out of this Kithrail profile on this computer? Your regular Claude sessions and separate API accounts stay as they are.</p>
    <div class="row">
      <button type="button" onclick={()=>confirmExit=false}>Keep signed in</button>
      <button type="button" class="danger" onclick={()=>update('logout')}>Confirm sign out</button>
    </div>
  {:else}
    {#if connection?.state==='connected'}
      <small>Claude Code confirmed this plan on this computer. Signing in grants no project access or API spending.</small>
      {#if !ws.data?.personal_providers?.includes('claude')}
        <small>Update the running node to connect subscription models.</small>
      {:else if connection.plan==='pro'}
        <small>Pro uses the included Sonnet, Opus and Haiku models. Fable requires credits and stays out of this list.</small>
      {:else if connection.plan==='team'||connection.plan==='enterprise'}
        <small>This subscription connection supports personal plans only.</small>
      {/if}
      {#if connection.expires_at}
        <small>Latest expected sign-in expiry · {new Date(connection.expires_at*1000).toLocaleString()}</small>
      {/if}
    {:else if connection?.state==='missing'}
      <small>Install the official Claude Code CLI for this user, then check again.</small>
    {:else if connection?.state==='unverified'}
      <small>Claude Code did not confirm a supported subscription. Sign out here and choose your Claude subscription in the browser.</small>
    {:else if connection?.state==='storage_warning'}
      <small>Claude Code used its file fallback. Sign out here, unlock your Mac login Keychain and sign in again.</small>
    {:else}
      <small>Claude Code opens Anthropic’s sign-in page and keeps a separate profile for Kithrail. No project data, work permissions or paid API access are granted.</small>
    {/if}
    {#if canEnter}
      <details>
        <summary>What can Claude Code access?</summary>
        <small>Anthropic may ask to let Claude Code use your subscription, read your profile and sessions, upload files, manage plugins and connectors, and change privacy settings you control. Review the exact permissions in your browser. Enter verification codes only on Anthropic’s site.</small>
      </details>
    {/if}
    <div class="row">
      {#if canEnter}
        <button type="button" disabled={ws.working} onclick={()=>update('login')}>Sign in with Claude Code<ArrowUpRight size={14}/></button>
      {:else if connection?.state!=='missing'}
        <button type="button" disabled={ws.working} onclick={()=>confirmExit=true}>Sign out of Claude Code</button>
      {/if}
      <button type="button" disabled={ws.working} onclick={()=>update('status')}><RefreshCw size={14}/>Check subscription</button>
    </div>
  {/if}
  {#if problem}<small class="amber" role="alert">{problem}</small>{/if}
</fieldset>
<style>
  .connection{display:grid;gap:11px;min-width:0}
  .line,.row{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
  .line{justify-content:space-between}
  summary{cursor:pointer;font-size:13px;color:var(--secondary)}
  details small{display:block;margin-top:6px}
  p{margin:0}
  small{line-height:1.5}
</style>
