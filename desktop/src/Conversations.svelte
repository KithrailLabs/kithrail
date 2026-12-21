<script lang="ts">
  import { tick } from 'svelte';
  import {Hash, Megaphone, LockKeyhole, Send, ListTodo, MessagesSquare, LifeBuoy, ShieldCheck, FilePlus2, ArrowUpRight} from '@lucide/svelte';
  import {short, elapsed, request, type HistoryPage, type Channel, type Message} from './client';
  import type {Desk} from './workspace.svelte';
  import Search from './Search.svelte';
  import Portrait from './Portrait.svelte';
  let {ws}:Desk=$props();
  let d=$derived(ws.data!);
  let view=$derived(ws.view!);
  let draft=$state('');
  let target=$state('');
  let reply=$state<Message|null>(null);
  let assistance=$derived(typeof ws.channel==='object' && 'assistance' in ws.channel?ws.channel.assistance:null);
  let review=$derived(typeof ws.channel==='object' && 'review' in ws.channel?ws.channel.review:null);
  let discussion=$derived(typeof ws.channel==='object' && 'task' in ws.channel?ws.channel.task:null);
  let responders=$derived(ws.agents.filter(([,a])=>a.capabilities.includes('assist')));
  let closed=$derived(!!assistance&&['superseded','completed','cancelled'].includes(d.states[assistance]));
  let log=$state<HTMLDivElement>();
  function key(c:Channel){return JSON.stringify(c);}
  function match(m:Message){
    if(typeof m.channel==='object'&&'direct' in m.channel && typeof ws.channel==='object'&&'direct'in ws.channel){
      return (m.author===d.device.id?m.channel.direct:m.author)===ws.channel.direct;
    }
    if(discussion&&typeof m.channel==='object'&&'assistance' in m.channel)return discussion===m.channel.assistance;
    return key(m.channel)===key(ws.channel);
  }
  let section=$derived(ws.project+'/'+view.epoch+'/'+key(ws.channel));
  let archived=$state.raw<Message[]>([]);
  let exhausted=$state(false);
  let loading=$state(false);
  let messages=$derived.by(()=>{
    const entries=new Map(archived.map(m=>[m.id,m]));
    for(const m of view.messages.filter(match))entries.set(m.id,m);
    return Array.from(entries.values());
  });
  let answered=$derived(new Set(messages.filter(m=>!!m.reply_to).map(m=>m.reply_to)));
  let byId=$derived(new Map(messages.map(m=>[m.id,m])));
  let tail=$derived(messages.at(-1)?.id);
  async function more(){
    if(loading)return;
    const selected=section;
    const bottom=log?log.scrollHeight-log.scrollTop:0;
    loading=true;
    try{
      const response=await request<HistoryPage<Message>>('thread',{project:ws.project,channel:ws.channel,before:messages[0]?.id});
      if(selected!==section)return;
      archived=[...response.items,...messages];
      exhausted=!response.more;
      await tick();
      if(log&&selected===section)log.scrollTop=log.scrollHeight-bottom;
    }catch(e){if(selected===section)ws.issue=String(e);}
    finally{if(selected===section)loading=false;}
  }
  let rooms:{group:string;list:{channel:Channel;name:string;icon:typeof Hash}[]}[]=$derived([
    {group:'Channels',list:[
      {channel:'organization' as const,name:'Organization',icon:Hash},
      {channel:'project' as const,name:'Project',icon:Hash}]},
    {group:'Direct messages',list:ws.members.filter(([id])=>id!==d.device.id).map(([id])=>({channel:{direct:id},name:short(id),icon:LockKeyhole}))},
    {group:'Tasks',list:ws.tasks.map(t=>({channel:{task:t.id},name:t.work.title,icon:ListTodo}))},
    {group:'Assistance',list:ws.tasks.map(t=>({channel:{assistance:t.id},name:t.work.title,icon:LifeBuoy}))},
    {group:'Reviews',list:ws.candidates.map(c=>({channel:{review:c.id},name:short(c.id)+' · '+view.tasks[c.task]?.work.title,icon:ShieldCheck}))}
  ]);
  let room=$derived(rooms.flatMap(r=>r.list).find(r=>key(r.channel)===key(ws.channel)));
  let direct=$derived(typeof ws.channel==='object'&&'direct' in ws.channel);
  $effect(()=>{
    const last=tail;
    const channel=key(ws.channel);
    if(last&&channel)void tick().then(()=>{if(log)log.scrollTop=log.scrollHeight;});
  });
  $effect(()=>{if(section){draft='';target='';reply=null;archived=[];exhausted=false;loading=false;}});
  async function send(){
    if(!draft.trim())return;
    const sent=draft;
    const args={project:ws.project,text:sent.trim()};
    const current=key(ws.channel);
    const clear=()=>{if(sent===draft&&current===key(ws.channel)){draft='';reply=null;}};
    if(reply&&assistance)await ws.act('respond',{...args,request:reply.id},'',clear);
    else if(target&&assistance)await ws.act('mention',{...args,task:assistance,round:view.tasks[assistance].round,target},'',clear);
    else await ws.act('message',{...args,channel:ws.channel},'',clear);
  }
</script>
{#if ws.page==='Memory'}
  <div class="split">
    <div class="stack">
      <section class="panel"><Search {ws}/></section>
      <section class="panel"><div class="panel-title"><h2>Signed history</h2><span class="subtle">Most recent events</span></div>
        {#each d.history??[] as item}
          <button class="list-item bare" onclick={()=>ws.copy(item.id)} title="Copy event hash">
            <span class="grow"><strong>{item.summary}</strong><small>{ws.device(item.author)} · Policy {item.epoch} · Sequence {item.sequence}</small></span>
            <code>{short(item.id)}</code>
          </button>
        {:else}<p>Waiting for the project history to synchronize.</p>{/each}
      </section>
    </div>
    <section class="panel">
      <h2>Project standards</h2>
      <h4>Vision</h4><p class="prose">{view.spec.vision||'No vision recorded.'}</p>
      <h4>Protected paths</h4><p>{view.spec.protected_paths.join(', ')||'Default protections'}</p>
      <h4>Policy revision</h4><p>Epoch {view.epoch} · {ws.conflicts.length} conflicts</p>
      <button class="text-btn" onclick={()=>ws.navigate('Projects')}>Project specification<ArrowUpRight size={14}/></button>
      {#each ws.conflicts as reason}<p class="amber">{reason}</p>{/each}
    </section>
  </div>
{:else}
  <section class="chat panel">
    <aside class="rooms">
      {#each rooms as group}
        {#if group.list.length}
          <h4>{group.group}</h4>
          {#each group.list as r}
            {@const Icon=r.icon}
            <button class="bare" title={r.name} class:chosen={key(ws.channel)===key(r.channel)} onclick={()=>ws.channel=r.channel}><Icon size={15}/><span class="clip">{r.name}</span></button>
          {/each}
        {/if}
      {/each}
    </aside>
    <div class="thread">
      <div class="room-title"><strong class="clip grow">{room?.name||'Channel'}</strong>
        {#if ws.channel==='organization'&&ws.owner}<button class="text-btn" onclick={()=>ws.open('announce')}><Megaphone size={15}/>Announce to all</button>{/if}
        {#if discussion}<button class="text-btn" onclick={()=>discussion&&ws.chat({assistance:discussion})}><LifeBuoy size={15}/>Request help</button>{/if}
        {#if assistance}<button class="text-btn" onclick={()=>assistance&&ws.chat({task:assistance})}><ListTodo size={15}/>Discussion</button>{/if}
        {#if direct}<LockKeyhole size={16}/><small>Private</small>
        {:else}<button class="text-btn" onclick={()=>ws.open('note',discussion??assistance??review??'')}><FilePlus2 size={15}/>Record decision</button>{/if}
      </div>
      <div role="log" class="messages" bind:this={log}>
        {#if d.earlier_messages&&!exhausted}
          <button class="small-btn" disabled={loading} onclick={more}>{loading?'Loading…':'Load earlier messages'}</button>
        {/if}
        {#each messages as m (m.id)}
          {@const agent=m.agent?view.agents[m.agent]:null}
          <article class="chat-message">
            {#if agent}<Portrait avatar={agent.profile.avatar} size={34} name={ws.name(m.agent)}/>
            {:else}<span class="monogram">{m.author===d.device.id?'Y':short(m.author).slice(0,2)}</span>{/if}
            <div class="grow"><div class="row"><strong>{agent?ws.name(m.agent):(m.author===d.device.id?'You':short(m.author))}</strong><small>{elapsed(m.time,d.time)}</small></div>
              {#if m.announcement}<small class="lilac">Signed owner announcement</small>{/if}
              {#if m.reply_to}<small class="quote">In reply to “{byId.get(m.reply_to)?.text.slice(0,120)??short(m.reply_to)}”</small>
              {:else if m.target}<small class="lilac">@{ws.name(m.target)}</small>
              {:else if m.handoff}<small class="muted">Saved handoff · {short(m.handoff)}</small>{/if}
              <p class="prose">{m.text}</p>
              {#if assistance&&!m.reply_to&&m.round===view.tasks[assistance].round&&!closed}
                {#if answered.has(m.id)}<small class="mint">Answered</small>
                {:else}<button class="text-btn" onclick={()=>reply=m}>Reply to request</button>{/if}
              {/if}
            </div>
          </article>
        {:else}
          <div class="empty"><MessagesSquare size={26}/><h3>Start a conversation</h3><p>{direct?'Only the sender and recipient can open this thread.':'Visible to devices enrolled in '+view.spec.name+'.'}</p></div>
        {/each}
      </div>
      {#if closed}
        <p class="closed">This task is closed. Its help requests are available for reference.</p>
      {:else}
      <div class="composer">
        <div class="grow">
        {#if assistance}
          {#if reply}
            <div class="row reply"><small class="clip grow">Replying to “{reply.text}”</small><button class="text-btn" onclick={()=>reply=null}>Cancel reply</button></div>
          {:else}
            <select aria-label="Ask for assistance" bind:value={target}>
              <option value="">Ask any available helper</option>
              {#each responders as [id,a]}<option value={id}>@{ws.name(id)} · {a.model} · {short(a.node)}</option>{/each}
            </select>
          {/if}
        {/if}
        <textarea rows="2" maxlength="12000" aria-label="Message" placeholder={ws.channel==='organization'?'Message '+view.spec.name+' only…':'Write a message…'} bind:value={draft}
          onkeydown={e=>{if(e.key==='Enter'&&!e.shiftKey&&!e.isComposing){e.preventDefault();void send();}}}></textarea>
        </div>
        <button class="primary" aria-label="Send message" onclick={send} disabled={ws.working||!draft.trim()}><Send size={16}/></button>
      </div>
      {/if}
    </div>
  </section>
{/if}
<style>
  .composer select{display:block;width:auto;max-width:100%;padding:5px 24px 5px 10px;font-size:12px;margin:0 0 10px}
  .quote{display:block;border-left:2px solid var(--outline);padding-left:10px;margin:6px 0;overflow-wrap:anywhere}
  .closed{padding:12px 20px}
  .reply{margin-bottom:8px}
</style>
