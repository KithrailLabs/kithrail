<script lang="ts">
  import type {DecisionLimit} from './client';
  let {limit,expanded=false}:{limit?:DecisionLimit;expanded?:boolean}=$props();
</script>

{#if limit?.status==='historical'}
  {#if expanded}
    <div class="item"><strong class="amber">Historical decision</strong>
      <p>{limit.reason}. Agents exclude this record from current project guidance.</p>
    </div>
  {:else}
    <small class="amber">Historical · {limit.reason}</small>
  {/if}
{:else if limit?.status==='provisional'}
  {#if expanded}
    <div class="item"><strong class="amber">Provisional decision</strong>
      <p>A linked change is awaiting integration. Agents can use this decision as guidance once the project accepts the change.</p>
    </div>
  {:else}
    <small class="amber">Provisional · Awaiting integration</small>
  {/if}
{/if}
