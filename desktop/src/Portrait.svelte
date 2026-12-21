<script lang="ts" module>
  import { request, type Avatar } from './client';
  const cache=new Map<string,Promise<HTMLImageElement>>();
  function picture(avatar:Avatar) {
    const key=JSON.stringify(avatar);
    let result=cache.get(key);
    if(!result){
      result=request<string>('portrait',{avatar}).then(svg=>new Promise<HTMLImageElement>((resolve,reject)=>{
        const img=new Image();
        img.onload=()=>resolve(img);
        img.onerror=()=>reject(new Error('Could not load character'));
        img.src='data:image/svg+xml;charset=utf-8,'+encodeURIComponent(svg);
      }));
      if(cache.size>=160)cache.delete(cache.keys().next().value!);
      cache.set(key,result);
    }
    return result;
  }
</script>
<script lang="ts">
  let { avatar, size=46, name='Catalog preview' }:{avatar:Avatar;size?:number;name?:string}=$props();
  let canvas=$state<HTMLCanvasElement>();
  let failed=$state(false);
  $effect(()=>{
    let stale=false;
    failed=false;
    const dims=size*2;
    const key=JSON.stringify(avatar);
    picture(avatar).then(img=>{
      if(stale)return;
      const ctx=canvas?.getContext('2d');
      ctx?.clearRect(0,0,dims,dims);
      ctx?.drawImage(img,0,0,dims,dims);
    }).catch(()=>{cache.delete(key);if(!stale)failed=true;});
    return ()=>{stale=true;};
  });
</script>
{#if !failed}
  <canvas class="portrait" bind:this={canvas} width={size*2} height={size*2} style:width={size+'px'} style:height={size+'px'} aria-label={name}></canvas>
{:else}
  <span class="portrait placeholder" style:width={size+'px'} style:height={size+'px'}>{name[0]}</span>
{/if}
