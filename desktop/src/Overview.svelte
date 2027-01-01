<script lang="ts">
  import {ArrowRight, CircleAlert, LockKeyhole, WalletCards} from '@lucide/svelte';
  import type {Desk} from './workspace.svelte';
  import {projectSyncing} from './client';
  import Rewards from './Rewards.svelte';
  import Epoch from './Epoch.svelte';

  let {ws}:Desk=$props();
  let setup=$state(false);
  let wallet=$derived(ws.data?.rewards);
  let disabled=$derived(wallet?.state==='disabled'||wallet?.state==='unanswered');
  let unknown=$derived(!wallet||wallet.state==='unavailable');
  // Immediately retire the reader and its in-flight response after changing
  // accounts or losing access. Never reuse counts across project roles.
  let scope=$derived(JSON.stringify([ws.data?.device.id,wallet?.chain_id,wallet?.address,
    wallet?.since,wallet?.statement?.network,ws.data?.projects.map(p=>[p.id,p.role,projectSyncing(p)])]));
</script>

{#if ws.connectionError}
  <p class="hint">Reconnect to this computer to check your wallet and network access.</p>
{:else if wallet?.state==='paired'}
  {#key scope}<Epoch {ws}/>{/key}
{:else}
  <section class="lock" aria-labelledby="gate-heading">
    <div class="gate-copy">
      <span class="tag"><LockKeyhole size={14}/>Network overview locked</span>
      <h2 id="gate-heading">{unknown?'Check your wallet connection':disabled?'KITH rewards are off':wallet?.state==='pending'?'Pairing is unfinished':'No wallet connected'}</h2>
      {#if unknown}
        <p>This computer couldn’t verify your rewards settings. Check them in Control center before opening this overview.</p>
        <button onclick={()=>ws.navigate('Control center')}>Open Control center <ArrowRight size={16}/></button>
      {:else}
        <p>{disabled?'You’re excluded from this dashboard because wallet rewards are off.':'You’re excluded from this dashboard until you finish pairing your wallet.'}
          {disabled?'Enable KITH rewards and pair a test wallet':'Complete setup'} to see the last epoch across your projects and the network.</p>
        {#if !setup}
          <button onclick={()=>setup=true}><WalletCards size={18}/>{disabled?'Set up KITH rewards':wallet?.state==='pending'?'Continue pairing':'Pair a wallet'}<ArrowRight size={16}/></button>
        {/if}
      {/if}
    </div>
    <svg class="diagram" viewBox="0 0 346 230" fill="none" aria-hidden="true">
      <g stroke="currentColor" stroke-width="1.2">
        <circle cx="173" cy="115" r="104" stroke-dasharray="2 6" opacity=".45"/>
        <circle cx="173" cy="115" r="81" opacity=".25"/>
        <path d="M4 115H342M82 24L264 206M82 206L264 24M173 4V226" opacity=".25"/>
        <path d="M34 57H115L173 115L231 57H312M34 173H115L173 115L231 173H312" opacity=".65"/>
        {#each [[34,57],[34,173],[312,57],[312,173],[92,115],[254,115],[173,34],[173,196]] as p}
          <circle cx={p[0]} cy={p[1]} r="4" fill="#30261b"/>
        {/each}
        <path d="M173 53L227 84V146L173 177L119 146V84Z" fill="#2c241d" stroke-width="2"/>
        <path d="M173 61L220 88V142L173 169L126 142V88Z" opacity=".22"/>
        <g stroke-width="4" stroke-linecap="round">
          <rect x="152" y="108" width="42" height="32" rx="7"/>
          <path d="M160 108V99a13 13 0 0 1 26 0V108M173 122V128"/>
        </g>
      </g>
    </svg>
  </section>
  <p class="footnote"><CircleAlert size={15}/>Your projects and agents still work in Core. Earlier contributions won’t earn KITH retroactively.</p>
  {#if setup && wallet && !unknown}<Rewards {ws}/>{/if}
{/if}

<style>
  .lock{display:grid;grid-template-columns:minmax(0,1.4fr) minmax(220px,1fr);align-items:center;gap:24px;border:1px solid #816037;
    border-left:5px solid var(--amber);border-radius:var(--radius);padding:clamp(26px,3.5vw,54px);
    background:radial-gradient(ellipse at 83% 60%,#e7943520,transparent 54%),linear-gradient(115deg,#28231f,#1c1b20)}
  .tag,.footnote{display:flex;align-items:center;gap:8px}
  .tag{color:var(--amber);font:600 12px var(--mono);letter-spacing:.06em;text-transform:uppercase}
  h2{margin:14px 0 10px;font-size:clamp(30px,3.1vw,48px);letter-spacing:-.05em;line-height:1.09}
  .gate-copy p{font-size:15px;max-width:33em;color:#e4dace;margin:0}
  .lock button{margin-top:23px;padding:12px 17px;background:var(--amber);border-color:var(--amber);color:#261b0e;font-weight:655}
  .lock button:hover{background:#ffda92;color:#191209}
  .diagram{width:100%;max-width:390px;justify-self:center;color:var(--amber);stroke-width:1}
  .footnote{color:var(--muted);margin-top:15px}
  @media(max-width:1060px){.lock{grid-template-columns:1.65fr 1fr;gap:10px}.gate-copy p{font-size:14px}}
  @media(max-width:780px){.lock{grid-template-columns:1fr}.diagram{display:none}}
</style>
