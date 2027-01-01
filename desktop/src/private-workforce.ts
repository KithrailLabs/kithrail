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

// Expire reports between reads, including while the owner has a native
// dialog open. A device can stay enrolled after its last report goes stale.
export function currentWorkforce(view:Workforce,now:number){
  const expires=view.expires_at??0;
  const enabled=view.enabled&&now<expires;
  const pending=view.pending&&now<expires;
  const nodes=(enabled?view.nodes:[]).map(node=>{
    const fresh=node.at<=now&&now<node.expires_at&&node.expires_at-node.at<=120;
    const agents=node.agents.map((a):Agent=>fresh&&a.state!=='unknown'
      ?a:{id:a.id,name:a.name,state:'unknown'}).sort((a,b)=>Number(active(b))-Number(active(a)));
    return {...node,agents,fresh,working:agents.filter(active).length};
  });
  return {enabled,pending,expires,expired:(view.enabled||view.pending)&&now>=expires,nodes,
    recent:nodes.filter(node=>node.fresh).length,
    working:nodes.reduce((count,node)=>count+node.working,0)};
}
