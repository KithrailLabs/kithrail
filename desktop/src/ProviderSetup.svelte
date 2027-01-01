<script lang="ts">
  import { untrack } from 'svelte';
  import { ShieldCheck, KeyRound, ArrowRight, CheckCircle2, LoaderCircle } from '@lucide/svelte';
  import { request, addProviderKey, type Exposure, type MeteredBatch } from './client';
  import type { Desk } from './workspace.svelte';
  import { hosted, services } from './ProviderOptions.svelte';
  import MeteredSetup from './MeteredSetup.svelte';
  import ClaudeConnection from './ClaudeConnection.svelte';
  import CursorConnection from './CursorConnection.svelte';
  import type { SubscriptionLimits } from './client';
  import {budgetNotice,type BudgetWindow} from './allowance';
  let {ws}:Desk=$props();
  const d=untrack(()=>ws.data!);
  const view=d.view!;
  type Result={
    authorized:boolean; payment_revision:string;
    payment:{kind:string;expires:number;ceiling_micros?:number;calls_per_statement?:number}|null;
    renewal?:{revision:string;assignments:{project:string;name:string;binding:string;model:string;permissions:string[];disabled:boolean}[]}|null;
    allowance:BudgetWindow & {capacity:number;spent:number;cap_micros:number;billed_micros:number;
      outstanding:Record<string,Exposure>;batch?:MeteredBatch};
    routine_calls:number;
    catalog:{provider:string;models:{id:string;images:boolean;context:number}[];limits:null|SubscriptionLimits;
      cursor?:null|{personal:boolean;expires_at:number|null}};
    offer:{eligible:string[];blocked:Record<string,string>;fingerprint:string;additions:number;remaining:number};
    introductions:string[]
  };
  const chosen=untrack(()=>ws.modal?.id);
  let provider=$state(chosen&&hosted(chosen)&&view.spec.allowed_providers.includes(chosen)
    ?chosen:view.spec.allowed_providers.find(hosted)??'codex');
  function preferredAlias(service:string){
    const accounts=[...new Set(d.bindings.filter(b=>b.provider===service&&b.account&&b.account!=='claude-included').map(b=>b.account!))];
    return accounts.length===1?accounts[0]:service+'-personal';
  }
  let alias=$state(untrack(()=>preferredAlias(provider)));
  let claudeApi=$state(false);
  let personalClaude=$derived(provider==='claude'&&!claudeApi);
  const supportsClaude=d.personal_providers?.includes('claude')===true;
  const personalProject=d.policy?.owner===d.device.id&&Object.keys(d.policy.grants).length===1&&!!d.policy.grants[d.device.id];
  let account=$derived(provider==='codex'?'codex-included':personalClaude?'claude-included':alias);
  let permitted=$derived(view.spec.allowed_providers.includes(provider));
  let validAlias=$derived(personalClaude?supportsClaude&&personalProject:
    provider==='codex'||(/^[A-Za-z0-9_.-]{1,64}$/.test(alias)&&!['.','..','codex-included','claude-included'].includes(alias)));
  const trusted=d.policy?.grants[d.device.id]?.trusted;
  const planningOnly=!!d.guest_gaps?.length||!!(d.replicated_input&&view.spec.git_metadata?.length);
  const approvedAccess=['assist','classify','plan',...(!planningOnly?['implement',...(trusted?['review']:[])]:[])];
  let stale=$derived(ws.project!==view.project||ws.data?.spec_hash!==d.spec_hash||ws.view?.epoch!==view.epoch
    ||ws.data?.replicated_input!==d.replicated_input||!!ws.data?.guest_gaps?.length!==!!d.guest_gaps?.length);
  let list=$state.raw<Result|null>(null);
  let screenshots=$state(false);
  let discover=$state(false);
  let confirmedRenewal=$state('');
  let model=$state('');
  let checked=$state(false);
  let limited=$state(false);
  let budget=$state(12);
  let hours=$state(24);
  let includedCursor=$state(false);
  let cursor=$derived(provider==='cursor'?list?.catalog.cursor:null);
  let mayInclude=$derived(cursor?.personal===true&&list&&!list.authorized&&list.payment?.kind!=='hard_cap'&&list.allowance.cap_micros===0);
  let included=$derived(list?.authorized?list.payment?.kind==='included':provider==='codex'||personalClaude||!!(mayInclude&&includedCursor));
  let renewal=$derived(list&&!list.authorized?list.renewal:null);
  let legacy=$derived(!!list&&!list.authorized&&!!list.payment&&list.renewal===undefined);
  let renewalReady=$derived(!legacy&&(!renewal||!!renewal.assignments.length&&!!renewal.revision&&confirmedRenewal===renewal.revision));
  let tooLong=$derived(!!cursor?.expires_at&&!list?.authorized&&(ws.data?.time??d.time)+hours*3600>cursor.expires_at);
  let addingKey=$state(false);
  let signingIn=$state(false);
  let confirmExit=$state(false);
  let eligible=$derived(list?.catalog.models.filter(m=>list!.offer.eligible.includes(m.id))??[]);
  let selection=$derived(model?eligible.filter(m=>m.id===model):eligible);
  let visual=$derived(!planningOnly&&!!trusted&&provider!=='cursor'&&selection.some(m=>m.images));
  let introductions=$derived(selection.filter(m=>list?.introductions.includes(m.id)).length);
  let full=$derived(!model&&!!list&&list.offer.additions>list.offer.remaining);
  let count=$derived(selection.length);
  // Match the initial whole-call floor in Allowance::default. Existing
  // authorizations use the daemon's calculation including unsettled calls.
  let reserved=$derived(Math.floor(budget*20/100));
  let statement=$derived(list?.payment?.calls_per_statement??1);
  let notice=$derived(list?.authorized?budgetNotice(list.allowance,list.payment?.expires,ws.data?.time):null);
  let expired=$derived(list?.authorized&&list.payment&&(ws.data?.time??0)>=list.payment.expires);
  let calls=$derived.by(()=>{
    if(!list?.authorized)return budget-reserved;
    if(notice)return 0;
    if(list.payment?.kind!=='hard_cap')return list.routine_calls;
    const {batch,outstanding,billed_micros}=list.allowance;
    if(billed_micros>=(list.payment.ceiling_micros??0))return 0;
    const held=Object.values(outstanding);
    if(!held.length)return Math.min(list.routine_calls,statement);
    if(!batch||batch.completed!==held[0].units)return 0;
    return Math.min(list.routine_calls,Math.max(0,statement-batch.completed));
  });
  let limits=$derived(list?.catalog.limits);
  let ceiling=$derived(ws.data?.contribution.provider_slots?.[provider]);
  function changeAccess(){
    confirmedRenewal='';
    checked=false;
  }
  function reset(){
    list=null;
    includedCursor=false;
    budget=12;
    hours=24;
    confirmExit=false;
    model='';
    screenshots=false;
    discover=false;
    changeAccess();
    limited=false;
    ws.issue='';
  }
  async function storeKey(){
    if(ws.working||!validAlias||personalClaude||(provider!=='claude'&&provider!=='cursor'))return;
    reset();
    addingKey=true;
    ws.working=true;
    try{
      if(await addProviderKey(provider,account))ws.notify('Key saved on this computer. Check the connection to list models.');
    }catch(error){ws.issue=String(error);}
    finally{addingKey=false;ws.working=false;}
  }
  async function inspect(){
    if(ws.working||!validAlias)return;
    reset();
    await ws.act<Result>('provider_models',{source:{provider,account}},'',response=>{
      list=response;
      model='';
    });
  }
  async function login(){
    if(ws.working)return;
    signingIn=true;
    const ok=await ws.act('codex_login',{},'Signed in with Codex',()=>{});
    signingIn=false;
    if(ok)await inspect();
  }
  async function assign(e:SubmitEvent){
    e.preventDefault();
    if(!checked || !list || !count || full || tooLong || expired || !validAlias || ws.working || stale || !renewalReady)return;
    if(personalClaude&&(list.payment?.kind==='hard_cap'||list.allowance.cap_micros!==0))return;
    if(!list.authorized&&(!limited||!included))return;
    if(discover&&(!included||list.renewal===undefined))return;
    const options={source:{provider,account},screenshots:visual&&screenshots,model,approved_catalog:model&&provider!=='cursor'?null:list.offer.fingerprint,approved_spec:d.spec_hash,
      ...(renewal?{approved_renewal:confirmedRenewal}:{}),...(discover?{discover:true}:{}),
      ...(list.renewal!==undefined?{approved_access:approvedAccess}:{}),
      approved_payment:list.payment_revision, included_limit:!list.authorized?budget:0,
      included_hours:!list.authorized?hours:null,overages_disabled:!list.authorized&&limited};
    confirmedRenewal='';
    await ws.act('setup_provider',{project:view.project,options},count+(count===1?' model':' models')+' assigned to '+view.spec.name,
      ()=>ws.navigate('Workforce'));
  }
</script>
<form onsubmit={assign}>
  <div class="segmented stretch">
    {#each services as [value,label]}
      <button type="button" disabled={ws.working} class:selected={provider===value} onclick={()=>{provider=value;claudeApi=false;alias=preferredAlias(value);reset();}}>{label}</button>
    {/each}
  </div>
  {#if provider==='claude'&&permitted&&(!view.spec.repos.length||d.enrolled)}
    <div class="segmented stretch">
      <button type="button" disabled={ws.working} class:selected={!claudeApi} aria-pressed={!claudeApi} onclick={()=>{claudeApi=false;reset();}}>Subscription</button>
      <button type="button" disabled={ws.working} class:selected={claudeApi} aria-pressed={claudeApi} onclick={()=>{claudeApi=true;reset();}}>Messages API</button>
    </div>
  {/if}
  {#if !permitted}
    {#if d.sealed_example||d.example}
      <p>This example keeps its original provider permissions. Create a separate example and select the services you want to try.</p>
      <button type="button" onclick={()=>ws.open('create','example')}>Create another example<ArrowRight size={15}/></button>
    {:else}
      <div class="hint"><ShieldCheck size={17}/>{view.spec.name} does not allow this provider. Only local models are enabled by default.</div>
      <p>The project owner or publisher can change provider permissions. Each device must then review local access.</p>
      {#if ws.owner||d.policy?.publisher===d.device.id}
        <button type="button" onclick={()=>ws.open('providers')}>Review provider permissions<ArrowRight size={15}/></button>
      {/if}
    {/if}
  {:else if view.spec.repos.length&&!d.enrolled}
    <p>Review the pinned checkouts and approve local access before connecting a provider.</p>
    <button type="button" onclick={()=>ws.open('setup','environment')}>Review local setup</button>
  {:else if personalClaude&&(!supportsClaude||!personalProject)}
    <ClaudeConnection {ws}/>
    {#if !personalProject}
      <p>Personal Claude Code access requires the owner’s device to be the only member of this project.</p>
    {:else}
      <p>Update the running node before listing Claude Code models.</p>
    {/if}
  {:else}
    {#if provider==='codex'}
      <p>Use your own Codex App Server sign-in on this device. Kithrail uses a dedicated login and requests included usage only.</p>
    {:else if personalClaude}
      <ClaudeConnection {ws} onChange={reset}/>
      <small>Only this owner’s device may use the subscription. Adding another member stops personal Claude Code work on this project.</small>
    {:else}
      <label>Account alias<input required maxlength="64" pattern="[A-Za-z0-9_.\-]+" bind:value={alias} oninput={reset} disabled={ws.working} autocomplete="off"/></label>
      <small>Use the same alias for every model and project sharing this account. Enter only a label here.</small>
      {#if !validAlias}<p class="warning">Choose a short label made of letters, digits, periods, dashes and underscores.</p>{/if}
      {#if provider==='cursor'&&validAlias&&!addingKey}
        {#key account}<CursorConnection {ws} {account} onChange={reset}/>{/key}
      {/if}
      <div class="item">
        <strong>{provider==='claude'?'Claude Messages API':'Manual Cursor SDK'} key</strong>
        <p>{provider==='claude'?'Use an Anthropic API key for metered calls. Your Claude Code subscription stays separate.':'Use an API key with SDK access. Install the versioned Cursor adapter on this computer first.'}</p>
        <button type="button" disabled={ws.working||!validAlias} onclick={storeKey}><KeyRound size={15}/>{addingKey?'Waiting for secure entry…':'Add a new API key'}</button>
        <small>Enter the key in the system dialog. Already saved one under this alias? Check the connection below.</small>
      </div>
    {/if}
    <button type="button" disabled={ws.working||!validAlias} onclick={inspect}><KeyRound size={15}/>{list?'Refresh models':'Check connection and list models'}</button>
    <small>Requests model and account information without sending your project or generating a response.</small>
    {#if limits?.authenticated}
      {#if confirmExit}
        <p>This signs out of the dedicated Kithrail account on this computer. Outstanding reservations stay in your local ledger.</p>
        <div class="modal-actions">
          <button type="button" disabled={ws.working} onclick={()=>confirmExit=false}>Keep signed in</button>
          <button type="button" disabled={ws.working} onclick={()=>ws.act('codex_logout',{},'Signed out of Codex',reset)}>Confirm sign out</button>
        </div>
      {:else}
        <button type="button" disabled={ws.working} onclick={()=>confirmExit=true}>Sign out of Codex</button>
      {/if}
    {/if}
    {#if limits && !limits.authenticated}
      {#if signingIn}
        <div class="hint"><LoaderCircle size={16} class="spinner"/>Finish sign-in in your browser.</div>
        <button type="button" onclick={()=>request('cancel_login').catch(e=>ws.issue=String(e))}>Cancel sign-in</button>
      {:else}
        <button type="button" disabled={ws.working} onclick={login}>Sign in with Codex in your browser<ArrowRight size={14}/></button>
      {/if}
    {:else if limits?.credit_fallback}
      <p class="warning">Signed in to Codex. Automatic work is paused because this account can fall back to credits. Kithrail needs a subscription-only limit before assigning work. Saved profiles stay on this device.</p>
    {:else if limits && !limits.included}
      <p class="warning">Included usage could not be confirmed. Check your Codex limits and credit settings. Local models remain available.</p>
    {:else if personalClaude&&list&&(list.payment?.kind==='hard_cap'||list.allowance.cap_micros!==0)}
      <p class="warning">This account has a monetary budget. Review the account before connecting a subscription.</p>
    {:else if list && !list.authorized && provider!=='codex' && !personalClaude && !(mayInclude&&includedCursor)}
      <p>This account has no active authorization.</p>
      {#if mayInclude}
        <p>If your plan includes these SDK requests and cannot charge for overages, set a shared call limit for Cursor. The included list is limited to supported first-party models. Third-party models and automatic routing stay disabled.</p>
        <button type="button" disabled={ws.working} onclick={()=>includedCursor=true}>Use included Cursor calls<ArrowRight size={14}/></button>
      {/if}
      {#if provider==='cursor'&&!cursor?.personal}
        <p class="warning">The Cursor adapter could not verify an individual account. Update the adapter and choose a personal SDK key before using subscription calls.</p>
      {/if}
      {#if cursor?.expires_at}
        <small>Browser keys can only use included calls. This key expires {new Date(cursor.expires_at*1000).toLocaleString()}.</small>
      {:else if !list.payment && !list.allowance.capacity && (provider==='cursor'||provider==='claude')}
        <p>Metered access requires a separate owner grant and a non-reloading provider limit. New spending starts disabled.</p>
        <MeteredSetup {ws} service={provider} {account} onReady={inspect}/>
      {:else}
        <small>Review an existing or expired grant with the owner CLI.</small>
        <code>kithraild account metered --help</code>
      {/if}
    {:else if stale}
      <p class="warning">Project access or the guest environment changed. Reopen Connect provider to review the current permissions.</p>
    {:else if legacy}
      <p class="warning">This version of the node cannot show which assignments would resume. Update Kithrail and refresh the model list before renewing.</p>
    {:else if list && list.catalog.models.length}
      {#if limits}<div class="hint"><CheckCircle2 size={16}/>Included usage reported · Primary window {limits.primary??'—'}% used{limits.secondary===null?'':' · Secondary '+limits.secondary+'% used'}</div>{/if}
      {#if Object.keys(list.offer.blocked).length}
        <details>
          <summary>{Object.keys(list.offer.blocked).length} unavailable on this device</summary>
          {#each Object.entries(list.offer.blocked) as [id,reason]}
            <div class="item"><strong>{id}</strong><small>{reason}</small></div>
          {/each}
        </details>
      {/if}
      {#if eligible.length}
      <label>Models<select bind:value={model} onchange={()=>{screenshots=false;discover=false;changeAccess();}}>
        <option value="">All compatible models ({eligible.length})</option>
        {#each eligible as m}<option value={m.id}>{m.id}</option>{/each}
      </select></label>
      {#if !model}
        <details>
          <summary>Review {count} {count===1?'agent':'agents'}</summary>
          {#each eligible as entry}
            <div class="item">
              <strong>{entry.id}</strong>
              <small>{list.introductions.includes(entry.id)?'New introduction':'Reuses this device’s profile'} · {entry.context.toLocaleString()} context{entry.images&&provider!=='cursor'?' · Images':''}</small>
            </div>
          {/each}
        </details>
      {/if}
      {#if full}
        <p class="warning">This list needs {list.offer.additions} new model slots. This device has {list.offer.remaining} free. Choose one model or free capacity first.</p>
      {/if}
      <div class="hint"><ShieldCheck size={17}/><span><strong>One shared allowance</strong><br/>
        {#if introductions}
          {introductions} new {introductions===1?'agent needs':'agents need'} an introduction. Each introduction uses one call.
          {#if Number.isFinite(calls)&&introductions>calls}
            <strong class="amber">At most {calls} can start within this call budget. The rest wait for capacity.</strong>
          {:else}
            Agents wait when the account reaches its limit.
          {/if}
        {:else}
          Each selected model already has an identity on this computer.
        {/if}
        {#if ceiling===0}
          <strong class="amber">New jobs and introductions are paused for this provider. Check Agent limits in Workforce.</strong>
        {:else if ceiling}
          Up to {Math.min(ceiling,d.contribution.slots)} active {Math.min(ceiling,d.contribution.slots)===1?'agent':'agents'} for this provider across all projects on this computer. Adjust in Control center.
        {/if}
        Review the list again to add future models.
      </span></div>
      <fieldset>
        <strong>Automatic task matching</strong>
        {#if planningOnly}
          <p class="amber">This assignment covers planning, classification and assistance only. Check the guest requirements and local inputs in Projects. Once the guest is compatible, assign these models again to enable {view.spec.repos.length?'implementation':'drafting'}{trusted?' and independent review':''}.</p>
        {:else}
          <p>Agents can plan, classify tasks, {ws.readOnlySources?'inspect read-only inputs':view.spec.repos.length?'propose changes':'draft documents'} and help each other.{trusted?' They can also review independent work.':''} Kithrail weighs results, availability and cost for each task. A specialty never locks an agent into one job.</p>
        {/if}
        {#if !trusted}<small>Only trusted devices can review changes.</small>{/if}
        {#if visual}
          <label class="check"><input type="checkbox" bind:checked={screenshots} onchange={changeAccess}/>Inspect screenshots with image-capable reviewers</label>
        {/if}
        {#if included&&list.renewal!==undefined}
          <label class="check"><input type="checkbox" bind:checked={discover} onchange={changeAccess}/>Allow selected models to propose improvements when this project is idle</label>
          <small>Suggestions use this account’s included calls. Other agents can pick up the work under their own permissions. Assigning with this box unchecked removes any earlier idle permission for these models on this project.</small>
        {:else if list.payment?.kind==='hard_cap'}
          <small>Metered accounts cannot propose idle improvements.</small>
        {/if}
      </fieldset>
      {#if list.authorized && list.payment}
        <p>{list.allowance.spent} of {list.allowance.capacity} invocations used · {Object.keys(list.allowance.outstanding).length} pending. Authorization expires {new Date(list.payment.expires*1000).toLocaleString()}.</p>
        {#if notice}
          <p class="warning" role="status">{notice} {expired?'Check the connection again to review the grant.':'New calls wait for an active device allowance.'}</p>
        {/if}
        {#if list.payment.kind==='hard_cap'}
          <p class="warning">This uses an existing metered account. Its provider ceiling is {((list.payment.ceiling_micros??0)/1000000).toLocaleString(undefined,{style:'currency',currency:'USD',maximumFractionDigits:6})}.</p>
          <small>Up to {statement} {statement===1?'call':'sequential calls'} per confirmed statement across all models. The remaining provider cap stays reserved until the owner reconciles final charges.</small>
        {:else if !notice&&list.routine_calls===0}
          <small class="amber">The shared device grant has no routine calls available. A subscription reset cannot refill it. Check directed calls and reservations in Resources → Account history.</small>
        {/if}
      {:else}
        <label>Included invocations<input required type="number" min="1" max="10000" step="1" bind:value={budget} oninput={()=>confirmedRenewal=''}/></label>
        <label>Authorization length<select bind:value={hours} onchange={()=>{limited=false;confirmedRenewal='';}}>
          {#each [1,4,8,24,72,168] as length}
            <option value={length}>{length>=24?length/24+' '+(length===24?'day':'days'):length+' '+(length===1?'hour':'hours')}</option>
          {/each}
        </select></label>
        {#if tooLong}<p class="warning">This authorization would outlast the Cursor key. Choose a shorter duration or renew the login.</p>{/if}
        {#if Number.isInteger(budget)&&budget>0&&budget<=10000}
          <small>Up to {calls} routine {calls===1?'call':'calls'} · {reserved} held for priority work. Earlier usage and pending calls can reduce this allowance.</small>
        {/if}
        <small>All {provider==='codex'?'Codex':personalClaude?'Claude Code':'Cursor'} models on this account share one limit for {hours} {hours===1?'hour':'hours'}. A subscription reset cannot refill these calls or extend the grant. Kithrail never redeems reset credits.</small>
        {#if personalClaude}
          <small>Check Settings → Usage in Claude before approving. The CLI cannot confirm your spending settings.</small>
          <label class="check"><input type="checkbox" required bind:checked={limited}/>I disabled usage credits, paid overages and automatic purchases. My own plan includes these Claude Code calls.</label>
        {:else}
          <label class="check"><input type="checkbox" required bind:checked={limited}/>I disabled paid overages and automatic purchases for this account. {provider==='cursor'?'My plan includes these SDK requests at no extra charge.':''}</label>
        {/if}
        {#if renewal}
          <fieldset aria-label="Existing assignments">
            <strong>Renew access across projects</strong>
            <p>Renewing <bdi>{account}</bdi> lets every eligible assignment below use the shared allowance again, even if you select just one model above. Disabled models stay disabled.</p>
            <small>{list.allowance.spent} previous calls · {Object.keys(list.allowance.outstanding).length} pending. Pending calls remain reserved.</small>
            {#each renewal.assignments as prior}
              <div class="item">
                <strong><bdi>{prior.name}</bdi> · <bdi>{prior.model}</bdi></strong>
                <small>Project <code>{prior.project}</code></small>
                <small>Binding <code>{prior.binding}</code></small>
                <small>{prior.disabled?'Disabled':'Enabled'} · Current permissions · {prior.permissions.join(', ')||'None'}</small>
              </div>
            {/each}
            <label class="check"><input type="checkbox" required checked={confirmedRenewal===renewal.revision}
              onchange={e=>confirmedRenewal=e.currentTarget.checked?renewal?.revision??'':''}/>Renew the shared allowance for all listed assignments on this computer.</label>
          </fieldset>
        {/if}
      {/if}
      <label class="check"><input type="checkbox" required bind:checked={checked}/>Allow {count} {count===1?'model':'models'} to receive selected context and take any eligible task on {view.spec.name}. This replaces previous work restrictions for this selection.</label>
      <small>{ceiling===0?'Assigning models keeps new jobs paused.':d.contribution.enabled?'Work can start immediately under this node’s contribution limits.':'Contributions are paused. Enable them separately in Control center when ready.'}</small>
      <div class="modal-actions">
        <button type="button" disabled={ws.working} onclick={()=>ws.close()}>Cancel</button>
        <button type="submit" class="primary" disabled={ws.working||!checked||!renewalReady||full||tooLong||!!expired||!list.authorized&&!limited}>
          {count===1?'Assign model':'Assign '+count+' models'}
        </button>
      </div>
      {:else}
        <p>No compatible model is available for this account on this device.</p>
      {/if}
    {:else if list}
      <p>The provider returned no supported models. You can use an eligible local worker.</p>
    {/if}
  {/if}
</form>
