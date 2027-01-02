import type {Agent,Attempt,Snapshot} from './client';

// The desktop only projects its current authorized project. Machine health,
// job progress and agent pauses are available on the originating node alone.
type Job=Snapshot['jobs'][number];
type PeerReport=NonNullable<Snapshot['peer_work']>[number];
type Contact='local'|'online'|'offline'|'stale'|'disconnected'|'syncing'|'unknown';
export type Signal='stale'|'disconnected'|undefined;
export function sampleStale(sampledAt:number,now:number){
  const age=now-sampledAt;
  return age>=15000||age<0;
}
// A deadline gives the earliest retry time, without a cause or guaranteed start.
export function modelRetryLabel(binding:Snapshot['bindings'][number],time:number){
  const retry=binding.retry_at??0,setup=binding.connect_retry_at??0;
  const remaining=Math.max(retry,setup)-time;
  if(remaining>0)return (setup>retry?'Profile setup delay':'Retry delay')+' · '+remaining+' s';
}
export type Activity={
  value:Contact|'running'|'claimed'|'paused'|'retired'|'idle'|'elsewhere'|'detached'|'blocked';
  text?:string;
  task?:string|null;
  objective?:string|null;
  phase?:string|null;
};
type DeviceReport={contact:Contact;sync?:number;count:number;working:number;claimed:number};
type LastAttempt={task:string;at:number;text:string};

export function projectContact(d:Snapshot,node:string,signal:Signal):Pick<DeviceReport,'contact'|'sync'>{
  if(signal)return {contact:signal};
  if(node===d.device.id)return {contact:'local'};
  const project=d.view?.project;
  const grant=d.policy?.grants[node];
  if(!project||!grant||grant.device.id!==node||(grant.expires&&grant.expires<=d.time))return {contact:'unknown'};
  // peers.online can be true because this computer shares a different project.
  const link=d.links[project+'/'+grant.device.endpoint];
  if(!link||link.project!==project||link.endpoint!==grant.device.endpoint)return {contact:'offline'};
  const sync=link.last_sync>0&&link.last_sync<=d.time?link.last_sync:undefined;
  if(!d.network||!link.online)return {contact:'offline',sync};
  if(!sync||d.time-sync>=60)return {contact:'stale',sync};
  return {contact:'online',sync};
}

export function connectedPeers(d:Snapshot|undefined){
  if(!d?.view||!d.network)return 0;
  return Object.keys(d.policy?.grants??{}).filter(id=>projectContact(d,id,undefined).contact==='online').length;
}

function currentTask(d:Snapshot,id:string){
  const t=d.view?.tasks[id];
  return t&&!t.accepted&&!t.cancelled&&t.revision===d.view?.objectives[t.objective]?.revision&&
    !['cancelled','superseded','completed','blocked'].includes(d.states[id]);
}

function currentClaim(d:Snapshot,a:Attempt){
  return d.active_attempts?.[a.task]===a.id&&a.until>d.time&&!a.failure&&!a.result&&!a.suspended&&
    currentTask(d,a.task)&&d.view?.tasks[a.task].round===a.round&&['claimed','running'].includes(d.states[a.task]);
}

function currentProposal(d:Snapshot,id:string,task:string|null,agent:string|null){
  const v=d.view,c=v?.candidates[id];
  return !!v&&!!c&&c.task===task&&c.round===v.tasks[c.task]?.round&&c.epoch===v.epoch&&
    c.spec===d.spec_hash&&!c.reopened&&!c.invalidated_by&&(!agent||!c.reviews[agent]);
}

function currentJob(d:Snapshot,j:Job){
  if(j.project!==d.view?.project||(j.task&&!currentTask(d,j.task)))return false;
  const op=j.operation;
  if(op?.attempt){
    const a=d.view.attempts[op.attempt];
    return !!a&&a.started&&a.agent===j.agent&&a.task===j.task&&currentClaim(d,a);
  }
  if(op?.objective){
    const o=d.view.objectives[op.objective];
    return !!o&&!o.planned&&(op.revision==null||op.revision===o.revision)&&!d.view.dismissed?.includes(o.id);
  }
  if(op?.candidate)return currentProposal(d,op.candidate,j.task,j.agent);
  return true;
}

// Attempt.updated describes a recorded change. Claim renewals only extend
// until, and a reviewer's vote has no timestamp of its own.
function recordedAttempt(d:Snapshot,a:Attempt):LastAttempt|undefined{
  const submission=a.result&&d.view?.candidates[a.result];
  const at=submission?submission.created:a.updated;
  if(!at||at>d.time)return;
  const text=submission?'Submitted':a.failure?'Failed':a.suspended?'Suspended':
    a.checkpoint?'Checkpoint':'Claim recorded';
  return {task:a.task,at,text};
}

export function attemptStatus(d:Snapshot,a:Attempt,current?:Activity):string{
  if(a.result)return 'Submitted';
  if(a.failure)return 'Failed';
  if(a.suspended)return 'Suspended';
  if(!currentClaim(d,a))return a.until<=d.time?'Claim expired':'Earlier attempt';
  if(current?.task===a.task&&current.value==='running'&&a.started)return current.text??'Started';
  if(current?.task===a.task&&current.value==='claimed')return 'Claimed';
  return a.started?'Started · activity unconfirmed':'Claim recorded';
}

// The signed board can still say "running" after a connection drops. Keep
// that attempt in the board's own column without implying a current process.
export function taskSignal(d:Snapshot,id:string,agents:Map<string,Activity>):Activity|undefined{
  if(!['claimed','running'].includes(d.states[id]))return;
  const claim=d.view?.attempts[d.active_attempts?.[id]];
  const status=claim&&agents.get(claim.agent);
  if(status?.task===id&&(status.value==='running'||status.value==='claimed'))return;
  if(status&&['offline','stale','disconnected','paused','syncing'].includes(status.value))return status;
  return {value:'unknown',text:'Activity unconfirmed'};
}

export const categories={
  running:'Working',claimed:'Claimed',blocked:'Blocked',waiting:'Idle here',paused:'Paused',unknown:'No current report',retired:'Retired'
};
function category(value:Activity['value']):keyof typeof categories{
  if(value==='running'||value==='claimed'||value==='paused'||value==='retired'||value==='blocked')return value;
  if(value==='detached')return 'blocked';
  if(value==='idle'||value==='elsewhere')return 'waiting';
  return 'unknown';
}
const order=Object.keys(categories);

export function projectWorkforce(d:Snapshot|undefined,agents:[string,Agent][],signal?:Signal){
  const devices=new Map<string,DeviceReport>();
  const bindings=new Map((d?.bindings??[]).map(b=>[b.agent,b]));
  const claims=new Map<string,Attempt>();
  const last=new Map<string,LastAttempt>();
  const view=d?.view;
  const project=d?.projects.find(p=>p.id===view?.project);
  const syncing=!!project?.pending||project?.spec_ready===false;
  const current=!!d&&!!view&&!signal&&!view.paused&&!syncing;
  function device(node:string){
    let entry=devices.get(node);
    if(!entry){
      entry={...projectContact(d!,node,signal),count:0,working:0,claimed:0};
      devices.set(node,entry);
    }
    return entry;
  }
  for(const a of Object.values(view?.attempts??{})){
    if(current&&currentClaim(d,a))claims.set(a.agent,a);
    const record=recordedAttempt(d!,a);
    if(record&&record.at>(last.get(a.agent)?.at??0))last.set(a.agent,record);
  }
  const jobs=current?d.jobs.filter(j=>currentJob(d,j)):[];
  const reports=current?(d.peer_work??[]).filter(r=>{
    const peer=device(r.node);
    return peer.contact==='online'&&peer.sync!=null&&d.time-peer.sync<35&&
      (!r.agent||view.agents[r.agent]?.node===r.node)&&(!r.task||currentTask(d,r.task))&&
      (!r.candidate||currentProposal(d,r.candidate,r.task,r.agent))&&
      (!r.objective||(view.objectives[r.objective]&&!view.objectives[r.objective].planned&&!view.dismissed?.includes(r.objective)));
  }):[];
  // A task can have concurrent submissions. A task-only hint cannot tell
  // which of them is under review. Validators run without an agent.
  const byCandidate=new Map<string,PeerReport[]>();
  for(const r of reports){
    if(!r.candidate)continue;
    const group=byCandidate.get(r.candidate)??[];
    if(!group.some(p=>p.node===r.node&&p.agent===r.agent))group.push(r);
    byCandidate.set(r.candidate,group);
  }
  function activity(id:string,a:Agent,link:DeviceReport):Activity{
    const local=a.node===d!.device.id;
    const life=local?d!.lifecycle?.[id]?.state:undefined;
    if(view?.retired_agents?.[id]||life==='retired')return {value:'retired'};
    if(signal)return {value:signal};
    if(syncing)return {value:'syncing'};
    if(view?.paused)return {value:'paused',text:'Project paused'};
    if(life==='paused')return {value:'paused'};
    const claim=claims.get(id);
    if(local){
      const job=jobs.find(j=>j.agent===id);
      if(job){
        return {value:'running',text:job.label,task:job.task,objective:job.operation?.objective,
          phase:job.progress?.phase||job.progress?.step};
      }
      if(d!.jobs.some(j=>j.agent===id&&j.project!==view?.project))
        return {value:'elsewhere',text:'Working on another project'};
      if(life==='detached'&&a.capabilities.length)return {value:'detached'};
      if(!a.capabilities.length)return {value:'idle',text:'Profile only'};
      if(!d!.contribution.enabled)return {value:'paused',text:'Node paused'};
      if(claim?.started)return {value:'unknown',text:'No current job'};
      const binding=bindings.get(id);
      if(!claim&&binding){
        if(binding.disabled||d!.contribution.provider_slots?.[binding.provider]===0)return {value:'paused',text:'Provider paused'};
        if(binding.personal_blocked)return {value:'blocked',text:'Project access restricted'};
        if(binding.funding_hold||(binding.directed_budget??binding.budget)===false)return {value:'blocked',text:'Allowance on hold'};
        if(binding.accelerator_hold)return {value:'blocked',text:'Waiting for GPU'};
        if((binding.retry_at??0)>d!.time)return {value:'blocked',text:'Waiting to retry'};
        if(binding.budget===false&&binding.directed_budget)return {value:'idle',text:'Directed work only'};
        // A failed request can outlive its cooldown and an allowance refresh.
        if(binding.available===false)return {value:'idle',text:'Idle · Earlier provider issue'};
      }
    }else{
      if(link.contact!=='online')return {value:link.contact};
      const report=reports.find(r=>r.agent===id);
      if(report)return {value:'running',text:report.label,task:report.task,objective:report.objective};
      if(claim?.started)return {value:'unknown',text:'Started · awaiting report',task:claim.task};
    }
    if(claim)return {value:'claimed',task:claim.task};
    return local?{value:'idle'}:{value:'unknown',text:'No activity reported'};
  }
  // Keep the workspace's name order within a group. Count a registered agent
  // once, even when a job and the signed claim describe the same work.
  const planners=new Map<string,string>();
  const rows=agents.map(([id,agent])=>{
    const link=device(agent.node);
    const status=activity(id,agent,link);
    link.count++;
    if(status.value==='running'){
      link.working++;
      // Use the same live activity as the counts. Prefer local observation
      // when another computer also reports planning the same objective.
      if(status.objective&&(!planners.has(status.objective)||link.contact==='local'))
        planners.set(status.objective,id);
    }
    if(status.value==='claimed')link.claimed++;
    return {id,agent,status,group:category(status.value),last:last.get(id)};
  }).sort((a,b)=>order.indexOf(a.group)-order.indexOf(b.group));
  const byAgent=new Map(rows.map(row=>[row.id,row.status]));
  const working=rows.filter(r=>r.group==='running').length;
  const claimed=rows.filter(r=>r.group==='claimed').length;
  return {rows,devices,byAgent,byCandidate,planners,working,claimed,jobs,reports};
}
