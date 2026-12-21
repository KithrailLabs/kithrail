<script lang="ts">
  import { label } from './client';
  let { value, text, dot=true }:{value:string;text?:string;dot?:boolean}=$props();
  const colors:Record<string,string> = {
    running:'mint',completed:'mint',published:'mint',adopted:'mint',approved:'mint',online:'mint',passed:'mint',enabled:'mint',
    claimed:'lilac',review:'lilac',validation:'lilac',integration:'lilac',tests:'lilac',ready:'blue',directed:'blue',syncing:'blue',
    critical:'red',failed:'red',rejected:'red',reserved:'amber',blocked:'amber',visual:'amber',permission:'amber',high:'amber',
    reopened:'amber',suspended:'amber',disabled:'dim',stale:'dim'
  };
</script>
<span class={'badge '+(colors[value]??'dim')}>{#if dot}<i></i>{/if}{text??label(value)}</span>
