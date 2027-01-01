<script lang="ts">
  import { ArrowUpRight } from '@lucide/svelte';
  import { short, type SubscriptionHold } from './client';
  import type { Desk } from './workspace.svelte';
  let {ws,hold}:Desk & {hold:SubscriptionHold}=$props();
</script>
<div>
  <small class="amber">{hold.reason}</small>
  {#each Object.entries(hold.reservations) as [account,id]}
    <div>
      <button class="text-btn" title={id} onclick={()=>ws.open('account',account)}>
        Account history · {account} · reservation {short(id)} <ArrowUpRight size={13}/>
      </button>
    </div>
  {/each}
</div>
