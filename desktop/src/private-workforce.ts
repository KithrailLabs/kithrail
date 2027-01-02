export type Stage='idle'|'claimed'|'working'|'validating'|'reviewing'|'blocked'|'paused'|'waiting'|'completed'|'unknown';
interface Agent {
  id:string;name:string;state:Stage;project?:string;updated_at?:number;done?:number;total?:number;
}
interface Device {
  id:string;name:string;kind:'computer'|'phone';at:number;expires_at:number;agents:Agent[];
}
export interface Workforce {
  enabled:boolean;direct:boolean;local_id:string;pending:boolean;expires_at:number|null;nodes:Device[];
}
interface Owner { device:string;chain_id:number;address:string;since:number }
export type Action=
  |{action:'status'|'disable'}
  |{action:'prepare';owner:Owner}
  |{action:'enable';owner:Owner;expires_at:number}
  |{action:'block';device:string;id:string;expires_at:number};

const active=(agent:Agent)=>['working','validating','reviewing'].includes(agent.state);

// Match the phone's labels. Resolve collisions across the complete roster
// before sorting or expiring reports so activity cannot change an ID.
function tags(rows:{id:string}[]){
  const groups=new Map<string,string[]>(),labels=new Map<string,string>();
  for(const {id} of rows){
    const head=id.slice(0,8);
    const group=groups.get(head);
    if(group)group.push(id);
    else groups.set(head,[id]);
  }
  for(const [head,ids] of groups){
    if(ids.length===1){labels.set(ids[0],head);continue;}
    let width=4;
    while(width<56&&new Set(ids.map(id=>id.slice(-width))).size<ids.length)width+=4;
    for(const id of ids)labels.set(id,8+width<id.length?head+'…'+id.slice(-width):id);
  }
  return labels;
}

// Expire reports between reads, including while the owner has a native
// dialog open. A device can stay enrolled after its last report goes stale.
export function currentWorkforce(view:Workforce,now:number){
  const expires=view.expires_at??0;
  const enabled=view.enabled&&now<expires;
  const pending=view.pending&&now<expires;
  const roster=enabled?view.nodes:[];
  const devices=tags(roster);
  const nodes=roster.map(node=>{
    const type=node.kind==='phone'?'Phone':'Computer';
    const ordinary=node.name===type||node.name===type+' '+node.id.slice(0,8);
    const displayName=node.id===view.local_id?'This computer':
      (ordinary?type+' ':node.name+' · ')+devices.get(node.id);
    const fresh=node.at<=now&&now<node.expires_at&&node.expires_at-node.at<=120;
    const members=tags(node.agents);
    const agents=node.agents.map(a=>{
      const label=a.name==='Agent '+a.id.slice(0,8)?'Agent ':a.name+' · ';
      const report:Agent=fresh&&a.state!=='unknown'?a:{id:a.id,name:a.name,state:'unknown'};
      return {...report,displayName:label+members.get(a.id)};
    }).sort((a,b)=>Number(active(b))-Number(active(a)));
    return {...node,displayName,agents,fresh,working:agents.filter(active).length};
  });
  return {enabled,pending,expires,expired:(view.enabled||view.pending)&&now>=expires,nodes,
    localOnly:nodes.length===1&&nodes[0].id===view.local_id,
    recent:nodes.filter(node=>node.fresh).length,
    working:nodes.reduce((count,node)=>count+node.working,0)};
}
