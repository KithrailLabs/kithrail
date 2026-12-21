<script lang="ts">
  import { Download, KeyRound, ShieldCheck } from '@lucide/svelte';
  import { verifyBackup, short, size, type BackupCheck } from './client';
  import type {Desk} from './workspace.svelte';
  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let keyWarning=$state(false);
  let checked=$state<BackupCheck|null>(null);
  let verifying=$state(false);
  async function checkBackup(){
    if(ws.saving) return;
    checked=null;
    ws.issue='';
    verifying=true;
    ws.saving=true;
    try { checked=await verifyBackup(); }
    catch(e){ws.issue=String(e);}
    finally{verifying=false;ws.saving=false;}
  }
</script>
{#if d.upgrade_backup}
  {@const copy=d.upgrade_backup}
  <details class="item">
    <summary>Encrypted copy from before the update · {size(copy.bytes)}</summary>
    <p>Saved {new Date(copy.created*1000).toLocaleString()} in this node’s profile. It preserves the earlier database format and excludes later work.</p>
    <code>{copy.name}</code>
    <small>Keep a separate backup of your current work and a recovery key away from this computer.</small>
  </details>
{/if}
<p>Save an encrypted copy of this node’s records, checkpoints and cached artifacts. Keep a separate copy of the device key to restore it.</p>
<div class="row">
  <button disabled={ws.saving} onclick={()=>ws.save({kind:'backup'})}><Download size={15}/>Save backup…</button>
  <button class="text-btn" onclick={()=>keyWarning=!keyWarning} aria-expanded={keyWarning}>Recovery key</button>
</div>
{#if keyWarning}
  <p class="amber">Anyone with this key can impersonate this device and open its backup. Choose separate, private offline storage. Never share the key.</p>
  <button disabled={ws.saving} onclick={async()=>{await ws.save({kind:'recovery'});keyWarning=false;}}><KeyRound size={15}/>Export private key…</button>
{/if}
<div class="foot">
  <button disabled={ws.saving} onclick={checkBackup}><ShieldCheck size={15}/>{verifying?'Checking recovery files…':'Verify backup and key…'}</button>
</div>
{#if checked}
  <div class="hint" role="status"><ShieldCheck size={16}/>
    <span>Verified {checked.name} · {size(checked.bytes)} · {checked.projects} {checked.projects===1?'project':'projects'} · {checked.device===d.device.id?'This device':'Device '+short(checked.device)}. No data was restored.</span>
  </div>
{:else}<p>Choose both files to test a recovery copy on this computer. Your active projects stay unchanged.</p>{/if}
