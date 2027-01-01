<script lang="ts">
  import { ArrowRight, Check, FileKey2, HandHeart, KeyRound, Link2, LockKeyhole, Monitor, ShieldCheck } from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import {contractChallenge, pairWallet, projectRewardGrants, short} from './client';
  import mark from './mark.svg';
  import kith from './kith.svg';
  import PrivateContribution from './PrivateContribution.svelte';
  import PrivateWorkforce from './PrivateWorkforce.svelte';
  import WalletStatement from './WalletStatement.svelte';

  let {ws, welcome=false}:Desk & {welcome?:boolean}=$props();
  let status=$derived(ws.data!.rewards!);
  let pending=$derived(status.state==='pending');
  let active=$derived(status.state==='paired');
  let busy=$derived(ws.saving||ws.working);
  let blocked=$derived(busy||!!ws.connectionError);
  let chain=$state('');
  let address=$state('');
  let valid=$derived(/^\d{14}$/.test(chain)&&Math.floor(Number(chain)/16777216)===0x4b4954&&Number(chain)%16777216!==0&&/^0x[0-9a-fA-F]{40}$/.test(address)&&!/^0x0+$/.test(address));
  let grants=$derived(projectRewardGrants(ws.data));
  let agents=$derived(ws.agents.filter(([id,a])=>a.node===ws.data?.device.id&&a.capabilities.length
    &&!ws.view?.retired_agents?.[id]&&ws.data?.lifecycle?.[id]?.state!=='retired'));
  let agent=$state('');
  let local=$derived(agent==='device'||agents.some(([k])=>agent===k));
  let granted=$derived(agent==='device'?grants?.device:grants?.agents.includes(agent));
  let grantScope=$derived(JSON.stringify([grants?.project,status.address,status.chain_id,status.since]));
  $effect(()=>{if(grantScope)agent='';});
  let confirm=$state<'disable'|'revoke'|null>(null);
  let workforceOpen=$state(false);
  let workforceScope=$derived(JSON.stringify([ws.data?.device.id,status.state,status.chain_id,
    status.address,status.since,status.contract_wallet,status.expires_at,!!ws.connectionError]));
  $effect(()=>{if(workforceScope)workforceOpen=false;});
  // A status refresh can recover the wallet or replace a pending request.
  // Never carry a destructive confirmation across that change.
  let session=$derived(JSON.stringify([ws.data?.device.id,status.state,status.chain_id,
    status.address,status.since,status.expires_at,status.assignments,!!ws.connectionError]));
  $effect(()=>{if(session)confirm=null;});
  // Another client can replace the pairing or source for the same address.
  // Preserve open details through ordinary balance and height updates only.
  let statementScope=$derived(JSON.stringify([ws.data?.device.id,status.chain_id,status.address,
    status.since,status.statement?.network,status.statement?.source,!!ws.connectionError]));
  let method=$state<'create'|'connect'|'restore'|'contract'>('create');
  let verifier=$state('');
  let pinReady=$derived(/^[a-f0-9]{64}$/.test(verifier.trim()));
  async function contract(){
    if(blocked||!pinReady)return;
    ws.saving=true;
    ws.issue='';
    try{
      if(await contractChallenge(verifier.trim())){
        verifier='';
        await ws.refresh();
        ws.notify('Saved this device’s contract wallet request');
      }
    }catch(e){await ws.rewardError(e);}
    finally{ws.saving=false;}
  }
  async function choose(action:'enable'|'disable'|'revoke'){
    const ok=await ws.act('rewards',{request:{action}},
      action==='enable'?'Ready to pair a private testnet wallet':action==='disable'?'KITH rewards disabled':'Local wallet pairing revoked');
    if(ok&&welcome&&action==='enable')ws.navigate('Control center');
    confirm=null;
  }
  async function pair(){
    if(blocked)return;
    ws.saving=true;
    ws.issue='';
    try{
      if(await pairWallet()){
        address='';
        chain='';
        await ws.refresh();
        ws.notify('Paired with this computer');
      }
    }catch(e){await ws.rewardError(e);}
    finally{ws.saving=false;}
  }
</script>

{#if welcome}
  <main class="welcome" aria-labelledby="choose-rewards">
    <section>
      <div class="row"><img src={mark} alt="" width="37" height="37"/><b>Kithrail</b><span class="pill">Private testnet</span></div>
      <h1 id="choose-rewards">Would you like to enable KITH rewards?</h1>
      <p>Build, review and share work with your team either way. You can change this choice in Control center.</p>
      <div class="choices">
        <button disabled={blocked} onclick={()=>choose('enable')} aria-label="Yes, enable KITH rewards">
          <img src={kith} alt="" width="24" height="24"/><strong>Yes, enable KITH rewards</strong>
          <span>Pair a test wallet and register agents to earn simulated KITH for verified work. Test units have no monetary value.</span>
          <small>Choose a wallet <ArrowRight size={14}/></small>
        </button>
        <button disabled={blocked} onclick={()=>choose('disable')} aria-label="No, continue without rewards">
          <HandHeart size={24}/><strong>No, continue without rewards</strong>
          <span>Keep all project history and technical reputation. Work without a wallet, staking or blockchain sync. No KITH or on-chain agent assets will be issued.</span>
          <small>Open workspace <ArrowRight size={14}/></small>
        </button>
      </div>
      <p class="fine"><ShieldCheck size={17}/>Only future eligible work can earn rewards. Enabling them later never pays for past contributions.</p>
      {#if ws.data?.jobs.length || ws.data?.contribution.enabled}<button class="danger" onclick={()=>ws.stop()}>Stop local work</button>{/if}
      {#if ws.issue}<p role="alert" class="error">{ws.issue}</p>{/if}
      {#if ws.connectionError}<button onclick={()=>ws.start()}>Reconnect to node</button>{/if}
    </section>
  </main>
{:else}
  <section class="panel reward-panel" aria-labelledby="reward-heading">
    <div class="panel-title"><h2 id="reward-heading">KITH rewards</h2><span class="pill">Private testnet</span></div>
    {#if status.state==='unavailable'}
      <p class="amber">Wallet settings could not be verified. Ordinary work is available. You can leave these settings untouched or disable rewards and pair again later.</p>
    {:else if status.state==='disabled'}
      <p>You keep your history and reputation without a wallet, stake or blockchain sync. No KITH or on-chain agent assets are issued. Enabling later applies to future work only.</p>
      <button disabled={blocked} onclick={()=>choose('enable')}><img src={kith} alt="" width="16" height="16"/>Enable KITH rewards</button>
    {:else}
      <p class="fine"><LockKeyhole size={16}/>Test units have no monetary value. Keep all recovery words and keys in your own wallet.</p>
      {#if active}
        <div class="record"><strong><Check size={15}/>Paired with this computer</strong><code>{status.address}</code>
          <small>{status.contract_wallet?'Contract wallet · ':''}Chain {status.chain_id}</small></div>
        {#key statementScope}
          <WalletStatement {ws}/>
        {/key}
        {#if ws.execute&&grants}
          <strong>Local grants for {ws.current?.name}</strong>
          <small>{grants.device?'Device checks authorized':'Device checks off'} · {grants.agents.length} {grants.agents.length===1?'agent':'agents'} authorized</small>
          <label>Local worker for {ws.current?.name}
            <select id="reward-worker" aria-label="Local reward worker" bind:value={agent} disabled={blocked}>
              <option value="">Choose a worker</option>
              <option value="device">This computer · independent checks{grants.device?' · Authorized':''}</option>
              {#each agents as [id,a]}<option value={id}>{ws.name(id)} · {a.model} · {short(id)}{grants.agents.includes(id)?' · Authorized':''}</option>{/each}
            </select>
          </label>
          <p>These grants cover future work on this computer in this project. On-chain registration and agent NFTs require separate wallet approval.</p>
          {#if local}
            <div class="buttons">
              <button disabled={blocked} onclick={()=>ws.save({kind:'agent_registration',project:ws.project,agent})}>{granted?'Authorize and save again…':'Authorize and save…'}</button>
              {#if granted}
                <button disabled={blocked} onclick={()=>ws.act('rewards',{request:{action:'withdraw',project:ws.project,agent}},'Local reward grant removed')}>End grant</button>
              {/if}
            </div>
          {/if}
        {:else if ws.execute}
          <p>Waiting for current local grants. Check project synchronization and the running daemon version.</p>
        {:else}
          <p>Choose a project where this computer can contribute to authorize rewards.</p>
        {/if}
      {:else}
        {#if !pending}
        <h3>Choose your wallet</h3>
        <div class="buttons">
          <button aria-pressed={method==='create'} onclick={()=>method='create'}><KeyRound size={14}/>Create</button>
          <button aria-pressed={method==='connect'} onclick={()=>method='connect'}><Link2 size={14}/>Connect</button>
          <button aria-pressed={method==='restore'} onclick={()=>method='restore'}><FileKey2 size={14}/>Restore</button>
          <button aria-pressed={method==='contract'} onclick={()=>method='contract'}><ShieldCheck size={14}/>Contract wallet</button>
        </div>
        {#if method==='create'}
          <p>Create a disposable wallet in the local Kithrail wallet tool. Keep its 24 recovery words offline. Use its public address below.</p>
        {:else if method==='connect'}
          <p>Use the public address of a compatible test wallet. Approve only a reward pairing for the correct chain, device and beneficiary. A transfer request is never required.</p>
        {:else if method==='contract'}
          <p>For a deployed contract wallet, create a verifier profile with <code>contract-wallet profile</code> on your trusted light or full node. Compare its public pin there. Keep the verifier key on that node.</p>
        {:else}
          <p>Restore a disposable test account on your trusted wallet device. Use its public Ethereum address here. Pair each additional computer without entering recovery words.</p>
        {/if}
        {/if}
        {#if pending}
          <div class="record"><strong>Awaiting wallet approval</strong>
            <code>{status.address}</code><small>Chain {status.chain_id} · Expires {new Date((status.expires_at??0)*1000).toLocaleTimeString()}</small></div>
          {#if status.contract_wallet}
            <p>Check the contract address and chain above. Use <code>contract-wallet message</code> on your trusted light or full node. Approve the device with your wallet, then use <code>contract-wallet confirm</code>. Bring back only the verifier’s public response.</p>
          {:else}
            <p>On your wallet device, review the saved request with <code>kithrail-kith wallet pair</code>. Return only its signed public response.</p>
          {/if}
          <button class="primary" disabled={blocked} onclick={pair}><ShieldCheck size={16}/>Verify response…</button>
        {:else}
          {#if method==='contract'}
          <label>Contract verifier pin<input bind:value={verifier} autocomplete="off" spellcheck="false" maxlength="64" placeholder="64 lowercase hexadecimal characters"/></label>
          <small><Monitor size={14}/>This device · {short(ws.data?.device.id)}</small>
          <button class="primary" disabled={blocked||!pinReady} onclick={contract}>Select profile and save request…</button>
          {:else}
          <label>Private chain ID<input inputmode="numeric" autocomplete="off" bind:value={chain} placeholder="From your testnet operator"/></label>
          <label>Public test wallet address<input autocomplete="off" spellcheck="false" bind:value={address} placeholder="0x…" /></label>
          <small><Monitor size={14}/>This device · {short(ws.data?.device.id)}</small>
          <button class="primary" disabled={blocked||!valid} onclick={()=>ws.save({kind:'pair_challenge',chain_id:Number(chain),address})}>Save pairing request…</button>
          {/if}
          <small>Requests expire in ten minutes. Pairing never authorizes transfers or provider spending.</small>
        {/if}
      {/if}
    {/if}
    {#if active||pending||status.state==='enabled'}
      <details bind:open={workforceOpen}>
        <summary>Private workforce</summary>
        {#if workforceOpen}
          {#key workforceScope}<PrivateWorkforce {ws}/>{/key}
        {/if}
      </details>
    {/if}
    {#if status.state!=='disabled'}
      {#if confirm}
        <p class="amber">This clears the wallet link, local reward grants and private workforce sharing on this computer. Paid assignments stop. Your projects, technical history and past earnings stay intact. Revoke any published permissions separately in the wallet.</p>
        <div class="buttons">
          <button class="danger" disabled={blocked} onclick={()=>confirm&&choose(confirm)}>Confirm {confirm==='disable'?'disable':'unpair'}</button>
          <button disabled={busy} onclick={()=>confirm=null}>Cancel</button>
        </div>
      {:else}
        <div class="buttons">
          {#if active||pending}<button class="text-btn" disabled={busy} onclick={()=>confirm='revoke'}>{pending?'Cancel request':'Unpair wallet'}</button>{/if}
          <button class="text-btn" disabled={blocked} onclick={()=>active||pending||status.state==='unavailable'?confirm='disable':choose('disable')}>Disable rewards</button>
        </div>
      {/if}
    {/if}
    {#if ws.project&&ws.candidates.length}
      {#key ws.project}<PrivateContribution {ws}/>{/key}
    {/if}
  </section>
{/if}

<style>
  .welcome{display:flex;align-items:safe center;justify-content:center;height:100dvh;overflow:auto;padding:clamp(20px,5vw,72px);background:radial-gradient(ellipse at 17% -14%,#16312f 0%,transparent 56%),var(--bg)}
  .welcome section{width:min(760px,100%);padding-block:16px}
  .welcome b{font-size:19px;letter-spacing:-.04em}
  .pill{font-size:11px;letter-spacing:.04em;border-radius:100px;font-weight:550;padding:4px 9px;color:var(--mint);background:#163530}
  .welcome h1{font-size:clamp(27px,4.6vw,45px);max-width:660px;letter-spacing:-.045em;line-height:1.12;margin:34px 0 13px}
  .welcome p{max-width:650px;color:var(--secondary);font-size:16px;line-height:1.55}
  .choices{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(240px,100%),1fr));gap:15px;margin:28px 0 22px}
  .choices button{display:grid;grid-template-rows:auto auto 1fr auto;align-content:start;justify-content:start;align-items:start;gap:12px;height:auto;white-space:normal;text-align:left;padding:24px;border:1px solid var(--outline);background:var(--surface);border-radius:var(--radius);color:var(--mint)}
  .choices button:hover,.choices button:focus-visible{border-color:var(--mint);background:var(--raised)}
  .choices strong{font-size:17px;color:var(--text);letter-spacing:-.02em}
  .choices span{color:var(--secondary);font-size:14px;line-height:1.6;font-weight:440}
  .choices small,.fine,.reward-panel strong{display:flex;align-items:center;gap:8px}
  .choices small{color:var(--mint);font-size:13px;margin-top:9px}
  .welcome .fine,.fine{font-size:13px;color:var(--muted);line-height:1.55}
  .buttons{display:flex;gap:7px;align-items:center;flex-wrap:wrap}
  .reward-panel{display:flex;flex-direction:column;gap:13px;align-items:stretch}
  .reward-panel :is(h3,p){margin:0}
  .reward-panel button[aria-pressed=true]{color:var(--mint);background:#17342f;border-color:#325951}
  .record{display:grid;gap:6px;background:var(--bg);padding:13px;border-radius:9px}
  code{font-family:var(--mono);font-size:12px;white-space:normal;overflow-wrap:anywhere}
  .record strong{color:var(--mint)}
</style>
