<script lang="ts">
  import { FileCheck2, ShieldCheck } from '@lucide/svelte';
  import type { Desk } from './workspace.svelte';
  import { importPoolStatement, importStatement, short } from './client';

  let {ws}:Desk=$props();
  let statement=$derived(ws.data?.rewards?.statement);
  let shares=$derived(ws.data?.rewards?.pool_statement);
  let wall=$state(Date.now());
  let historical=$derived(!!shares&&(shares.stale||!!ws.connectionError||
    wall<shares.observed_at*1000||wall>=shares.expires_at*1000));
  // Keep the signed preview deadline even between daemon refreshes.
  $effect(()=>{
    if(!shares||shares.stale)return;
    wall=Date.now();
    const tick=window.setInterval(()=>{wall=Date.now();},1000);
    return ()=>window.clearInterval(tick);
  });
  let busy=$derived(ws.working||ws.saving||!!ws.connectionError);
  let source=$state('');
  let confirm=$state(false);
  let valid=$derived(/^[a-f0-9]{64}$/.test(source.trim()));
  // Never round KITH or truncate a wei by coercing a balance to Number.
  function kith(wei:string) {
    const digits=wei.padStart(19,'0');
    const integer=digits.slice(0,-18).replace(/\B(?=(\d{3})+(?!\d))/g,',');
    const fraction=digits.slice(-18).replace(/0+$/,'');
    return fraction ? integer+'.'+fraction : integer;
  }
  async function read(){
    if(busy||(!statement&&!valid))return;
    ws.saving=true;
    ws.issue='';
    try{
      if(await importStatement(statement?null:source.trim())){
        source='';
        confirm=false;
        await ws.refresh();
        ws.notify('Account statement verified');
      }
    }catch(e){await ws.rewardError(e);}
    finally{ws.saving=false;}
  }
  async function readShares(){
    if(busy||!statement)return;
    ws.saving=true;
    ws.issue='';
    try{
      if(await importPoolStatement()){
        await ws.refresh();
        ws.notify('Pool statement verified');
      }
    }catch(e){await ws.rewardError(e);}
    finally{ws.saving=false;}
  }
  async function forget(){
    if(busy||!confirm||!statement)return;
    if(await ws.act('rewards',{request:{action:'forget_statement'}},'Account view cleared')){
      source='';
      confirm=false;
    }
  }
</script>

<div class="account">
  {#if statement}
    <div class="statement-heading">
      <div class="verified"><ShieldCheck size={16}/>Signed account statement</div>
      <span class:stale={statement.stale}>{statement.stale?'Historical':'Read only'}</span>
    </div>
    <dl class="totals">
      <div class="primary-total"><dt>Wallet balance</dt><dd>{kith(statement.balance_wei)} <span>KITH</span></dd></div>
      <div><dt>Network rewards available</dt>
        {#if statement.available_wei===null}
          <dd class="unknown">Undisclosed</dd>
        {:else}
          <dd>{kith(statement.available_wei)} <span>KITH</span></dd>
        {/if}
      </div>
      <div><dt>Network rewards claimed</dt><dd>{kith(statement.claimed_wei)} <span>KITH</span></dd></div>
    </dl>
    <p>Reward totals exclude project-funded pool shares. Verify each ticket and claim your share separately.</p>
    <p>Account block {statement.height.toLocaleString()} · Observed {new Date(statement.observed_at*1000).toLocaleString()}</p>
    {#if statement.stale}
      <p class="stale">This snapshot is over ten minutes old or your clock changed. Import a fresh statement for current values.</p>
    {/if}
    <section class="shares" aria-label="Project-funded pool shares">
      <div class="statement-heading">
        <strong>Project-funded pool shares</strong>
        {#if shares}
          <span class:stale={historical}>{historical?'Historical selection':'Signed snapshot'}</span>
        {/if}
      </div>
      {#if shares}
        <dl class="share-totals">
          <div><dt>Outstanding</dt><dd>{kith(shares.outstanding_wei)} <span>KITH</span></dd></div>
          <div><dt>Already claimed</dt><dd>{kith(shares.claimed_wei)} <span>KITH</span></dd></div>
        </dl>
        <p>{shares.tickets} selected · {shares.excluded} excluded from both totals</p>
        <p title={shares.block}>Pool block {shares.height.toLocaleString()} · Observed {new Date(shares.observed_at*1000).toLocaleString()}</p>
        {#if historical}
          <p class="stale">This selection is historical. Refresh the proofs on your light client before relying on these amounts.</p>
        {:else}
          <p>Preview expires at {new Date(shares.expires_at*1000).toLocaleTimeString()}. Check the ticket again before claiming.</p>
        {/if}
      {:else}
        <p>Import a signed selection from your pinned light client. Only the tickets you select are counted.</p>
      {/if}
      <p>Each import replaces this selection. It cannot claim funds or change your wallet balance.</p>
      <div class="actions">
        <button disabled={busy||confirm} onclick={readShares}><FileCheck2 size={15}/>{shares?'Update pool shares…':'Import pool shares…'}</button>
        {#if shares}
          <button class="text-btn" disabled={busy||confirm}
            onclick={()=>ws.act('rewards',{request:{action:'forget_pool_statement'}},'Pool view cleared')}>Clear pool view</button>
        {/if}
      </div>
    </section>
    {#if statement.credits}
      <details>
        <summary>Authorized agents ({statement.credits.agents.length})</summary>
        <p>Network reward totals cover all agents on this wallet. Only agents included in the signed proof appear below.</p>
        {#each statement.credits.agents as agent (agent.agent)}
          <div class="entry">
            <code title={agent.agent}>{short(agent.agent)}</code>
            <span>{kith(agent.available_wei)} KITH available</span>
            <span>{kith(agent.earned_wei)} KITH earned</span>
          </div>
        {/each}
      </details>
    {:else if ws.data?.rewards?.contract_wallet}
      <p>For private earnings, include a fresh read authorization from the contract wallet when exporting the statement. Verify each claim separately.</p>
    {:else}
      <p>To see unclaimed rewards and agent earnings, include a read authorization when you export the statement.</p>
    {/if}
    <details>
      <summary>Source and block details</summary>
      <dl class="refs">
        <div><dt>Pinned source</dt><dd><code>{statement.source}</code></dd></div>
        <div><dt>Network</dt><dd><code>{statement.network}</code></dd></div>
        <div><dt>Block hash</dt><dd><code>{statement.block}</code></dd></div>
        <div><dt>State root</dt><dd><code>{statement.state_root}</code></dd></div>
      </dl>
      <p>Your light client checks network proofs. This device verifies its signature and pairing. This snapshot gives no spending authority.</p>
    </details>
    {#if confirm}
      <p>Clear both local statements and the trusted source? Your wallet pairing, grants and earnings stay intact.</p>
      <div class="actions">
        <button disabled={busy} onclick={forget}>Confirm clear</button>
        <button disabled={busy} onclick={()=>confirm=false}>Cancel</button>
      </div>
    {:else}
      <div class="actions">
        <button disabled={busy} onclick={read}><FileCheck2 size={15}/>Update statement…</button>
        <button class="text-btn" disabled={busy} onclick={()=>confirm=true}>Forget source</button>
      </div>
    {/if}
  {:else}
    <details>
      <summary>Show wallet balance and earnings</summary>
      <p>Optional. Your light client verifies the wallet balance and network rewards, then signs a snapshot. Check the public source directly on that computer with <code>kithrail-kith light</code> and its <code>observer</code> command.</p>
      {#if ws.data?.rewards?.contract_wallet}
        <p>Export the statement with the independent contract verifier pin. Enter the light client’s own source below.</p>
      {/if}
      <label>Light client source
        <input bind:value={source} autocomplete="off" spellcheck="false" maxlength="64" placeholder="64 lowercase hexadecimal characters"/>
      </label>
      <p>Copy only the public source from your trusted client. Keep keys and recovery words in your wallet. Use a statement issued within ten minutes.</p>
      <button disabled={busy||!valid} onclick={read}><FileCheck2 size={15}/>Verify statement…</button>
    </details>
  {/if}
</div>

<style>
  .account{container-type:inline-size;display:grid;grid-template-columns:minmax(0,1fr);min-width:0;gap:10px;border:1px solid var(--outline);background:var(--surface);border-radius:10px;padding:14px;overflow-wrap:anywhere}
  .statement-heading,.verified,.actions{display:flex;align-items:center;gap:7px;flex-wrap:wrap}
  .statement-heading{justify-content:space-between;font-size:12px;color:var(--secondary)}
  .verified{font-weight:580;color:var(--mint)}
  dl,dt,dd,p{margin:0}
  p,.entry{font-size:12px;line-height:1.55;color:var(--secondary)}
  p.stale,.statement-heading .stale{color:var(--amber,#f3c987)}
  .shares{display:grid;gap:8px;min-width:0;border-block:1px solid var(--outline);padding-block:12px}
  .shares strong{font-size:13px;color:var(--mint);font-weight:580}
  .totals,.share-totals{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:10px}
  .totals>div,.share-totals>div{border-radius:8px;padding:12px;background:var(--bg);min-width:0}
  .primary-total{grid-column:1/-1}
  dt,.unknown{color:var(--secondary);font-size:12px}
  dd{text-align:left;margin-top:5px;font-weight:540;font-variant-numeric:tabular-nums}
  .primary-total dd{font-size:clamp(16px,2vw,21px)}
  dd span{font-size:11px;color:var(--muted)}
  details{min-width:0}
  summary{cursor:pointer;font-weight:550;font-size:13px}
  details>p,.refs,.entry{margin-block:10px}
  .refs{display:grid;grid-template-columns:minmax(0,1fr);gap:10px}
  .refs code{display:block;user-select:text}
  @container (width < 460px){
    .totals,.share-totals{grid-template-columns:minmax(0,1fr)}
    .totals>div,.share-totals>div{padding:10px}
  }
  .entry{display:grid;gap:3px;border-top:1px solid var(--outline);padding-top:8px}
  code{white-space:normal;font-size:12px;overflow-wrap:anywhere}
  input{width:100%;font-family:var(--mono)}
</style>
