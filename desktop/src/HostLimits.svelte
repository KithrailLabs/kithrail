<script lang="ts">
  import type {HostLimits,GuestLimits} from './client';
  let {caps,guest}:{caps:HostLimits;guest:GuestLimits}=$props();
  let fields: [keyof HostLimits,string,string][]=[
    ['cores','CPU cores',''],['memory_mib','Memory',' MiB'],['disk_mib','Disk',' MiB'],
    ['pids','Processes',''],['seconds','Time',' s']
  ];
</script>

<div class="ceilings" role="group" aria-label="Linux host limits">
  <strong>Linux host limits</strong>
  {#each fields as [key,label,unit]}
    <div class="line" class:amber={guest[key]>caps[key]}>
      <span>{label}</span>
      <span>{guest[key]>caps[key]?guest[key]+unit+' exceeds ':''}{caps[key]}{unit}</span>
    </div>
  {/each}
  <small>The host administrator sets these maximums. Changing your limits here only affects this node.</small>
</div>

<style>
  .ceilings{margin:12px 0;display:grid;gap:6px;border:1px solid var(--border,#363b45);border-radius:10px;padding:12px}
  .line{justify-content:space-between;gap:6px;flex-wrap:wrap;font-size:13px;font-variant-numeric:tabular-nums}
</style>
