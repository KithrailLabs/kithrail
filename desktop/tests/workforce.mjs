// Synthetic desktop snapshots. No service, credentials or live devices.
import test from 'node:test';
import assert from 'node:assert/strict';
import {projectWorkforce,attemptStatus,taskSignal,connectedPeers,projectContact,sampleStale,modelRetryLabel} from '../src/workforce.ts';
import {currentWorkforce} from '../src/private-workforce.ts';

test('private view counts actual activity and hides work between refreshes',()=>{
  const view={enabled:true,pending:false,direct:true,local_id:'a',expires_at:1000,
    nodes:['a','b','c'].map((id,i)=>({id,name:'Computer '+id,kind:'computer',at:300+i,expires_at:420+i,
      agents:['claimed','blocked','working','reviewing','validating','completed','paused','idle','unknown','waiting']
        .map((state,n)=>({id:id+n,name:'Fixture '+n,state,project:'Project aabbccdd',updated_at:240,done:2,total:4}))}))};
  const live=currentWorkforce(view,419);
  assert.equal(live.recent,3);
  assert.equal(live.working,9);
  assert.equal(live.nodes[0].agents[0].state,'working');
  assert.equal(live.nodes[0].agents.find(a=>a.state==='unknown').project,undefined);
  assert.equal(view.nodes[0].agents[0].state,'claimed');
  const expired=currentWorkforce(view,420);
  assert.equal(expired.working,6);
  assert.equal(expired.recent,2);
  for(const agent of expired.nodes[0].agents){
    assert.deepEqual(Object.keys(agent).sort(),['displayName','id','name','state']);
    assert.equal(agent.state,'unknown');
  }
  assert.equal(currentWorkforce(view,299).recent,0);
  assert.deepEqual(currentWorkforce(view,1000).nodes,[]);
  assert.deepEqual(currentWorkforce({...view,enabled:false},419).nodes,[]);
  assert.equal(currentWorkforce({...view,pending:true,enabled:false},1000).pending,false);
});

test('private workforce labels stay distinct through reordering and expiry',()=>{
  const id=(head,tail)=>head+'0'.repeat(56-tail.length)+tail;
  const local=id('aaaaaaaa','1111aaaa'),peer=id('aaaaaaaa','2222aaaa'),phone=id('aaaaaaaa','3333bbbb');
  const agents=['0001abcd','0002abcd','0003eeee'].map((tail,i)=>({
    id:id('12345678',tail),name:i===2?'Agent 12345678':'Fixture AA',state:i===1?'working':'idle'
  }));
  const base={kind:'computer',name:'Computer aaaaaaaa',at:300,expires_at:420};
  const nodes=[{...base,id:local,agents},{...base,id:peer,agents:[agents[0]]},
    {...base,id:phone,kind:'phone',name:'Travel device',agents:[]}];
  const view={enabled:true,pending:false,direct:true,local_id:local,expires_at:1000,nodes};
  const live=currentWorkforce(view,350);
  assert.equal(live.localOnly,false);
  assert.deepEqual(live.nodes.map(n=>n.displayName),['This computer','Computer aaaaaaaa…2222aaaa','Travel device · aaaaaaaa…3333bbbb']);
  assert.deepEqual(live.nodes[0].agents.map(a=>a.displayName),[
    'Fixture AA · 12345678…0002abcd','Fixture AA · 12345678…0001abcd','Agent 12345678…0003eeee']);
  assert.equal(live.nodes[1].agents[0].displayName,'Fixture AA · 12345678');
  const labels=roster=>new Map(roster.nodes.map(n=>[n.id,[n.displayName,new Map(n.agents.map(a=>[a.id,a.displayName]))]]));
  const expired=currentWorkforce({...view,nodes:[...nodes].reverse()},420);
  assert.equal(expired.working,0);
  assert.deepEqual(labels(expired),labels(live));
  assert.equal(agents[0].displayName,undefined);
  const only=currentWorkforce({...view,nodes:[nodes[0]]},350);
  assert.equal(only.localOnly,true);
  assert.equal(only.working,1);
  assert.equal(currentWorkforce({...view,nodes:[nodes[1]]},350).localOnly,false);
});

function setup(){
  const d={time:300,network:true,device:{id:'node0'},policy:{grants:{}},links:{},peers:{},
    contribution:{enabled:true},spec_hash:'spec1',projects:[{id:'p',pending:0}],
    view:{project:'p',agents:{},attempts:{},objectives:{},tasks:{},candidates:{},epoch:1,paused:false},
    lifecycle:{},jobs:[],active_attempts:{},states:{},peer_work:[]};
  for(let n=0;n<3;n++){
    const node='node'+n,endpoint='e'+n;
    d.policy.grants[node]={device:{id:node,endpoint},expires:0};
    d.peers[node]={online:true,last_sync:d.time};
    d.links['p/'+endpoint]={project:'p',endpoint,last_sync:d.time-1,online:true};
    for(let i=0;i<10;i++)d.view.agents['a'+n+i]={node,capabilities:['implement','plan','review']};
  }
  const board=signal=>projectWorkforce(d,Object.entries(d.view.agents),signal);
  const status=id=>board().byAgent.get(id);
  function claim(agent,started=true){
    const id='claim-'+agent,task='task-'+agent,objective='goal-'+agent;
    d.view.objectives[objective]={id:objective,revision:1,planned:true};
    d.view.tasks[task]={id:task,objective,round:0,revision:1};
    d.active_attempts[task]=id;
    d.states[task]=started?'running':'claimed';
    return d.view.attempts[id]={id,agent,task,round:0,updated:240,started,until:380};
  }
  function implement(a){
    const job={project:'p',task:a.task,agent:a.agent,started:255,label:'Implementing',
      operation:{kind:'implement',attempt:a.id},progress:{phase:'Reading prompt'}};
    d.jobs.push(job);
    return job;
  }
  return {d,board,claim,implement,status};
}

test('three devices with ten profiles each put active agents first, counting each slot once',()=>{
  const {d,board,claim,implement}=setup();
  implement(claim('a09'));
  implement(claim('a08',false));
  const live=claim('a18');
  d.peer_work.push({node:'node1',agent:live.agent,task:live.task,label:'Implementing'});
  claim('a19',false);
  d.view.objectives.o={id:'o',planned:false,revision:1};
  d.peer_work.push({node:'node2',agent:'a29',objective:'o',label:'Planning'});
  const r=board();
  assert.equal(r.rows.length,30);
  assert.equal(r.working,3);
  assert.equal(r.claimed,2);
  assert.deepEqual(r.rows.slice(0,5).map(a=>a.id),['a09','a18','a29','a08','a19']);
  for(const id of ['node0','node1','node2']){
    const {count,working,claimed}=r.devices.get(id);
    assert.deepEqual([count,working,claimed],[10,1,id==='node2'?0:1],id);
  }
  assert.equal(r.byAgent.get('a09').phase,'Reading prompt');
  assert.equal(r.byAgent.get('a08').value,'claimed');
  assert.equal(r.byAgent.get('a08').phase,undefined);
  assert.equal(r.jobs.length,1);
  assert.equal(r.byAgent.get('a18').text,'Implementing');
  assert.equal(r.byAgent.get('a19').value,'claimed');
  assert.equal(r.byAgent.get('a29').text,'Planning');
  assert.equal(r.planners.get('o'),'a29');
  assert.equal(r.byAgent.get('a29').phase,undefined);
  assert.equal(r.byAgent.get('a20').text,'No activity reported');
});

test('planning labels follow the working count and drop stale or paused reports',()=>{
  const {d,board}=setup();
  d.view.objectives.o={id:'o',planned:false,revision:2};
  d.peer_work.push({node:'node1',agent:'a12',objective:'o',label:'Planning'});
  const check=(agent,signal)=>{
    const r=board(signal);
    assert.equal(r.working,agent?1:0);
    assert.equal(r.planners.get('o'),agent);
  };
  check('a12');
  check(undefined,'stale');
  d.view.paused=true;
  check();
  d.view.paused=false;
  d.links['p/e1'].last_sync=d.time-35;
  check();
  d.jobs.push({project:'p',agent:'a02',operation:{kind:'plan',objective:'o',revision:2},label:'Planning'});
  check('a02');
  d.lifecycle.a02={state:'paused'};
  check();
  d.links['p/e1'].last_sync=d.time-1;
  check('a12');
  d.view.dismissed=['o'];
  check();
});

test('current limits override an idle badge without hiding an active attempt',()=>{
  const {d,status,claim,implement}=setup();
  const agent='a02';
  for(const [fields,text] of [
    [{directed_budget:false},'Allowance on hold'],[{funding_hold:'private'},'Allowance on hold'],
    [{budget:false,directed_budget:true},'Directed work only'],
    [{accelerator_hold:'private'},'Waiting for GPU'],
    [{personal_blocked:true},'Project access restricted'],[{retry_at:d.time+1},'Waiting to retry']
  ]){
    d.bindings=[{agent,budget:true,available:false,...fields}];
    assert.equal(status(agent).text,text);
  }
  d.bindings=[{agent,provider:'local',budget:true,available:false}];
  d.contribution.provider_slots={local:0};
  assert.equal(status(agent).value,'paused');
  implement(claim(agent));
  assert.equal(status(agent).value,'running');
});

test('an earlier provider issue stops counting as blocked once current restrictions clear',()=>{
  for(const provider of ['codex','claude','cursor','local']){
    const {d,board,status,claim,implement}=setup();
    const agent='a02',binding={agent,provider,budget:true,available:false,retry_at:d.time+90};
    d.bindings=[binding];
    assert.equal(status(agent).value,'blocked');
    assert.equal(modelRetryLabel(binding,d.time),'Retry delay · 90 s');
    d.time=binding.retry_at;
    assert.equal(modelRetryLabel(binding,d.time),undefined);
    if(provider!=='local'){
      binding.budget=false;
      assert.equal(status(agent).text,'Allowance on hold');
      binding.budget=true;
    }
    assert.deepEqual(status(agent),{value:'idle',text:'Idle · Earlier provider issue'});
    assert.equal(board().rows.find(r=>r.id===agent).group,'waiting');
    for(const reason of ['stale','disconnected'])
      assert.deepEqual(board(reason).byAgent.get(agent),{value:reason});
    const attempt=claim(agent);
    attempt.until=d.time+60;
    implement(attempt);
    assert.equal(status(agent).value,'running');
  }
});

test('profile setup has its own delay and missing status fields imply no failure',()=>{
  const {d,status}=setup();
  const agent='a02',binding={agent,budget:true};
  d.bindings=[binding];
  assert.deepEqual(status(agent),{value:'idle'});
  assert.equal(modelRetryLabel(binding,d.time),undefined);
  Object.assign(binding,{available:null,retry_at:null,connect_retry_at:d.time+45});
  assert.deepEqual(status(agent),{value:'idle'});
  assert.equal(modelRetryLabel(binding,d.time),'Profile setup delay · 45 s');
  binding.retry_at=d.time+30;
  assert.equal(modelRetryLabel(binding,d.time),'Profile setup delay · 45 s');
  assert.equal(modelRetryLabel(binding,d.time+46),undefined);
});

test('thirty reported jobs survive simultaneous local phases and peer assignments',()=>{
  const {d,board,claim,implement}=setup();
  for(const [id,agent] of Object.entries(d.view.agents)){
    const a=claim(id);
    if(agent.node===d.device.id)implement(a);
    else d.peer_work.push({node:agent.node,agent:id,task:a.task,label:'Implementing'});
  }
  const r=board();
  assert.equal(r.working,30);
  assert.equal(r.rows.filter(row=>row.status.phase).length,10);
  assert.equal(new Set(r.rows.map(row=>row.status.task)).size,30);
  for(const device of r.devices.values())assert.equal(device.working,10);
  d.links['p/e1'].online=false;
  assert.equal(board().working,20);
});

test('only a fresh link on this project supports a peer report or a started claim',()=>{
  const {d,claim,board,status}=setup();
  const a=claim('a10');
  d.links['q/e1']={project:'q',endpoint:'e1',online:true,last_sync:d.time};
  d.peer_work.push({node:'node1',agent:'a11',label:'Assisting'});
  const link=d.links['p/e1'];
  link.last_sync=d.time-34;
  assert.equal(connectedPeers(d),2);
  assert.equal(status('a11').value,'running');
  link.last_sync--;
  assert.equal(status('a11').value,'unknown');
  assert.equal(status('a10').value,'unknown');
  assert.equal(status('a10').text,'Started · awaiting report');
  assert.equal(taskSignal(d,a.task,board().byAgent).text,'Activity unconfirmed');
  assert.equal(board().working,0);
  link.last_sync=d.time-60;
  assert.equal(connectedPeers(d),1);
  assert.equal(status('a10').value,'stale');
  assert.equal(taskSignal(d,a.task,board().byAgent).value,'stale');
  assert.equal(attemptStatus(d,a,status('a10')),'Started · activity unconfirmed');
  link.last_sync=d.time+1;
  assert.equal(status('a10').value,'stale');
  link.last_sync=d.time;
  link.online=false;
  assert.equal(status('a10').value,'offline');
  assert.deepEqual(board().reports,[]);
  link.online=true;
  d.network=false;
  assert.equal(connectedPeers(d),0);
  assert.equal(status('a10').value,'offline');
  d.network=true;
  d.policy.grants.node1.expires=d.time;
  assert.equal(status('a10').value,'unknown');
  assert.equal(board().working,0);
});

test('a local job must match the current attempt and round, even while an old lease remains',()=>{
  const {d,claim,implement,board,status}=setup();
  const a=claim('a04');
  assert.equal(status('a04').text,'No current job');
  const job=implement(a);
  assert.equal(attemptStatus(d,a,status('a04')),'Implementing');
  assert.equal(taskSignal(d,a.task,board().byAgent),undefined);
  job.operation.attempt='previous';
  assert.equal(board().working,0);
  job.operation.attempt=a.id;
  d.view.tasks[a.task].round++;
  assert.equal(board().working,0);
  assert.equal(attemptStatus(d,a,status('a04')),'Earlier attempt');
  d.view.tasks[a.task].round--;
  a.until=d.time;
  assert.equal(board().working,0);
  assert.equal(attemptStatus(d,a,status('a04')),'Claim expired');
  a.until=d.time+180;
  d.states[a.task]='superseded';
  assert.equal(board().working,0);
  assert.equal(attemptStatus(d,a,status('a04')),'Earlier attempt');
});

test('stage transitions record the last attempt, never a sync or lease renewal timestamp',()=>{
  const {d,claim,board,status}=setup();
  const a=claim('a14');
  a.until=d.time+180;
  const row=()=>board().rows.find(x=>x.id===a.agent);
  assert.equal(row().last.at,a.updated);
  a.checkpoint='saved';
  a.updated=260;
  a.suspended=true;
  assert.equal(attemptStatus(d,a,status(a.agent)),'Suspended');
  assert.equal(board().working,0);
  const retry={...a,id:'retry',suspended:false,updated:270,failure:'test'};
  d.view.attempts.retry=retry;
  assert.equal(attemptStatus(d,retry,status(a.agent)),'Failed');
  assert.equal(row().last.at,270);
  retry.failure=null;
  retry.result='result';
  d.view.candidates.result={created:290};
  assert.deepEqual(row().last,{at:290,text:'Submitted',task:a.task});
  assert.equal(attemptStatus(d,retry,status(a.agent)),'Submitted');
  assert.equal(board().working,0);
});

test('local review progress is current only while the review and project are current',()=>{
  const {d,claim,board,status}=setup();
  const {task}=claim('a15');
  d.states[task]='review';
  const c=d.view.candidates.result={task,round:0,spec:'spec1',epoch:1,reviews:{}};
  d.jobs.push({project:'p',task,agent:'a07',label:'Reviewing',operation:{kind:'review',candidate:'result'},
    progress:{step:'Running check 1 of 2'}});
  assert.equal(status('a07').phase,'Running check 1 of 2');
  assert.equal(board().working,1);
  c.reviews.a07={approve:true};
  assert.equal(board().working,0);
  delete c.reviews.a07;
  c.spec='old';
  assert.equal(board().working,0);
  c.spec='spec1';
  d.view.tasks[task].round++;
  assert.equal(board().working,0);
});

test('stale samples, pauses, interrupted synchronization and retirement suppress live labels',()=>{
  const {d,claim,implement,board,status}=setup();
  implement(claim('a03'));
  claim('a15');
  d.peer_work.push({node:'node2',agent:'a29',label:'Assisting'});
  assert.equal(sampleStale(50000,64999),false);
  assert.equal(sampleStale(50000,65000),true);
  assert.equal(sampleStale(50000,49999),true);
  for(const reason of ['stale','disconnected']){
    const r=board(reason);
    assert.equal(r.byAgent.get('a03').value,reason);
    assert.equal(r.working,0);
    assert.equal(r.jobs.length+r.reports.length,0);
  }
  d.projects[0].pending=1;
  assert.equal(board().working,0);
  d.projects[0].pending=0;
  d.view.paused=true;
  assert.equal(board().working,0);
  assert.equal(status('a15').text,'Project paused');
  d.view.paused=false;
  d.lifecycle.a03={state:'paused'};
  assert.equal(status('a03').value,'paused');
  d.view.retired_agents={a15:'retired'};
  assert.equal(status('a15').value,'retired');
  assert.equal(board().working,1);
});

test('other projects cannot leak phase, labels or an objective with the same identifier',()=>{
  const {d,board,status}=setup();
  d.view.objectives.o={id:'o',planned:false,revision:2};
  d.jobs.push({project:'q',agent:'a01',operation:{kind:'plan',objective:'o'},label:'private',progress:{phase:'private'}});
  assert.deepEqual(status('a01'),{value:'elsewhere',text:'Working on another project'});
  d.jobs.push({project:'p',agent:'a02',operation:{kind:'plan',objective:'o',revision:1},label:'Planning'});
  d.peer_work.push({node:'node1',agent:'a21',label:'Assisting'});
  assert.equal(board().working,0);
  assert.equal(board().reports.length,0);
  d.jobs[1].operation.revision=2;
  assert.equal(board().working,1);
});

test('candidate activity names only the exact current submission and expires with the link',()=>{
  const {d,board,claim}=setup();
  const {task}=claim('a09');
  d.states[task]='validation';
  const proposal={task,round:0,spec:'spec1',epoch:1,reviews:{}};
  d.view.candidates={first:{...proposal,id:'first'},second:{...proposal,id:'second'}};
  d.gates={first:'tests',second:'tests'};
  const report={node:'node1',task,agent:null,label:'Validating',candidate:'second'};
  d.peer_work=[report,{...report},{node:'node1',task,agent:null,label:'Validating'}];
  assert.deepEqual([...board().byCandidate],[['second',[report]]]);
  assert.equal(board().working,0,'a validation device does not add an agent');
  assert.equal(board('disconnected').byCandidate.size,0);
  d.links['p/e1'].last_sync=d.time-35;
  assert.equal(board().byCandidate.size,0);
  d.links['p/e1'].last_sync=d.time;
  for(const change of [{task:'another'},{epoch:2},{spec:'old'},{round:1},
                       {reopened:true},{invalidated_by:'dependency'}]){
    d.view.candidates.second={...proposal,...change,id:'second'};
    assert.equal(board().byCandidate.size,0);
  }
  d.states[task]='review';
  d.gates.first='review';
  d.peer_work=[{...report,label:'Reviewing',candidate:'first',agent:'a12'}];
  assert.equal(board().byCandidate.get('first')[0].agent,'a12');
  d.view.candidates.first.reviews.a12={approve:true};
  assert.equal(board().byCandidate.size,0);
});

test('project peer status uses the project link even for devices without agents',()=>{
  const {d}=setup();
  d.view.agents={};
  d.links['p/e1']={...d.links['p/e1'],online:false,last_sync:100};
  d.links['q/e1']={...d.links['p/e1'],project:'q',online:true,last_sync:d.time};
  assert.deepEqual(projectContact(d,'node1'),{contact:'offline',sync:100});
  assert.deepEqual(projectContact(d,'node2','stale'),{contact:'stale'});
  delete d.links['p/e1'];
  assert.deepEqual(projectContact(d,'node1'),{contact:'offline'});
  d.policy.grants.node1.expires=d.time;
  assert.deepEqual(projectContact(d,'node1'),{contact:'unknown'});
});
