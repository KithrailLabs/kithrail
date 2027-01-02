// KITHRAIL_TEST_WORKFORCE=1 node tests/dashboard.mjs
// The daemon owns the encrypted, wallet-free example. Only status responses
// sent to the renderer include the fixture devices, jobs and signed history.
import assert from 'node:assert/strict';

const connected='b'.repeat(64),offline='c'.repeat(64);
const id=i=>String(10000000+i).padEnd(64,'f');
const name=i=>'Fixture '+String.fromCharCode(65+Math.floor(i/10),65+i%10);
const work=new Map([
  [7,['running','Check the departure signal']],
  [8,['running','Lock doors until stopped']],
  [16,['validation','Confirm the service interval']],
  [17,['blocked','Clarify the boarding policy']],
  [18,['review','Review platform safety tests']],
  [19,['claimed','Test an empty platform']],
  [28,['running','Check the last station']]
]);

function display(d){
  const v=d.view,now=d.time;
  const nodes=[d.device.id,connected,offline];
  const owner=d.policy.grants[d.device.id];
  const objective=Object.values(v.objectives)[0];
  assert(objective,'Expected the example objective');
  Object.assign(d,{network:true,loopback_only:false,blocked:null,enrolled:true,assigned:true,
    installation:null,peers:{},links:{},jobs:[],peer_work:[],active_attempts:{},activity:[],
    experience:{},waiting:{},lifecycle:{},bindings:[],goal_status:{},states:{},preferred_candidates:{},
    gates:{},review_queue:{},validation_queue:{},pending_evidence:{},
    history:[{id:id(95),author:connected,time:now-2,summary:'Attempt failed · fixture',error:true},
      {id:id(96),author:connected,time:now-6,summary:'Attempt failed · example title'}]});
  d.contribution.enabled=true;
  Object.assign(v,{agents:{},attempts:{},tasks:{},candidates:{},
    objectives:{[objective.id]:{...objective,planned:true}}});
  for(const [n,node] of nodes.entries()){
    const endpoint=n?String(n+7).repeat(64):owner.device.endpoint;
    if(n){
      d.policy.grants[node]={...owner,role:'executor',device:{...owner.device,id:node,endpoint}};
      d.links[v.project+'/'+endpoint]={project:v.project,endpoint,online:n===1,
        last_sync:now-(n===1?6:95),received:0,deferred:0,error:null};
    }
    // The third computer is reachable in another workspace only. Global
    // presence must never make this project's old Start look live.
    d.peers[node]={online:true,last_sync:now-6,endpoint};
    if(node===offline)d.links['elsewhere/'+endpoint]={...d.links[v.project+'/'+endpoint],
      project:'elsewhere',online:true,last_sync:now-6};
  }
  for(let i=0;i<30;i++){
    const agent=id(i),node=nodes[Math.floor(i/10)],model='local-'+(1+i%10);
    v.agents[agent]={node,model,family:'local',provider:'local',context:8192,
      capabilities:['code','review'],profile:{name:name(i),presentation:'neutral',
        avatar:{version:1,face:i%3,hair:i%6,eyes:i%4,expression:(i+3)%4,outfit:i%4,
          accessory:i%6,skin:i%6,hair_color:(i+6)%10,eye_color:i%8,accent:(i+5)%8}}};
    if(i<10){
      d.lifecycle[agent]={id:agent,state:i===5?'paused':'connected',since:now-300,expected:''};
      d.bindings.push({id:agent,agent,provider:'local',model,registered:true,projects:[v.project],
        disabled:i===5,budget:true,skills:['code','review'],account:null});
    }
    if(!work.has(i))continue;
    const [state,title]=work.get(i);
    const task='task-'+i,attempt='attempt-'+i;
    v.tasks[task]={id:task,objective:objective.id,revision:objective.revision,created:now-720+i,
      round:1,priority:'directed',accepted:null,question:i===17?'Which stops allow boarding?':null,
      cancelled:false,work:{key:'check-'+i,title,domain:'Rust',risk:'routine',criteria:['Pass tests'],
        needs:{difficulty:2,tokens:2048,seconds:180,context:8000,tools:[]},depends:[]}};
    d.states[task]=state;
    if(state==='review'||state==='validation'){
      const checking=state==='validation';
      for(const n of checking?[116,216]:[118]){
        const candidate=id(n),artifact=id(n+300),author=id(1),key='submitted-'+n;
        v.attempts[key]={id:key,agent:author,task,round:1,started:true,updated:now-130,
          result:candidate,until:now-100,suspended:false,checkpoint:null,failure:null};
        v.candidates[candidate]={id:candidate,task,artifact,attempt:key,round:1,created:now-n,
          spec:d.spec_hash,epoch:v.epoch,checks:[],reviews:{},changes:[],authors:[author],
          staged:{},adopted:[],risk:checking?'high':'routine',reopened:false};
        d.pending_evidence[candidate]=[artifact];
        d.gates[candidate]=checking?'tests':'review';
        if(checking)d.validation_queue[candidate]={reason:'A different trusted device must validate it.',
          needs_another_device:true,remote:1,remote_online:1};
      }
      const candidate=id(100+i);
      d.preferred_candidates[task]=candidate;
      d.peer_work.push({agent:checking?null:agent,node,task,candidate,objective:null,
        label:checking?'Validating':'Reviewing'});
    }else{
      if(state!=='blocked')d.active_attempts[task]=attempt;
      v.attempts[attempt]={id:attempt,agent,task,score:50,until:now+75,round:1,
        epoch:v.epoch,basis:d.spec_hash,started:state==='running',updated:now-(i===28?125:65),
        checkpoint:i===28?'Saved before disconnect':null,suspended:false,failure:null,result:null,
        usage:{input:0,output:0,millis:0}};
    }
    if(i===8)d.jobs.push({key:'fixture-implementation',project:v.project,task,agent,
      started:now-80,label:'Implementing',provider:'local',operation:{kind:'implement',attempt},
      progress:{phase:'Generating',turns:3,step:'Read source',response_bytes:2850,first_text_ms:600,
        usage:{input:1800,output:950,millis:60000,peak_mib:1024,tools:3}}});
    if(i===17||i===28)d.peer_work.push({agent,node,task,objective:null,label:'Obsolete peer report'});
  }
  // A local model can spend time choosing its identity before it is an agent.
  // Do not count its initialization as work on the project.
  const pending=id(85);
  d.bindings.push({id:pending,agent:pending,provider:'local',model:'private-init',registered:false,
    projects:[v.project],disabled:false,budget:true,skills:['review'],account:null});
  d.jobs.push({key:'fixture-introduction',project:v.project,task:null,agent:pending,
    started:now-12,label:'Connecting',provider:'local',operation:{kind:'connect'},
    progress:{phase:'Reading prompt',cpu_threads:1,response_bytes:0,turns:1,
      usage:{input:0,output:0,millis:0,peak_mib:0,tools:0}}});
  Object.assign(d.projects.find(p=>p.id===v.project),{tasks:work.size,done:0});
  return d;
}

async function inViewport(locator,description){
  await locator.waitFor();
  const visible=await locator.evaluate(element=>{
    const bounds=element.getBoundingClientRect();
    const main=element.closest('main').getBoundingClientRect();
    return bounds.width>0&&bounds.height>0&&bounds.left>=main.left&&bounds.right<=main.right+1&&
      bounds.top>=main.top&&bounds.bottom<=Math.min(main.bottom,innerHeight)+1;
  });
  assert(visible,description+' should be in the initial viewport');
}

export function workforceDisplayFixture(rpc){
  let active=false;
  let retrying=false;
  let handoff;
  async function respond(request){
    if(!active)return rpc(request);
    assert.equal(request.op,'status','The display fixture must stay read-only');
    const d=display(await rpc(request));
    if(handoff){
      const v=d.view,candidate=v.candidates[id(118)],objective=id(99);
      v.objectives[objective]={...Object.values(v.objectives)[0],id:objective,planned:false,title:'Plan a new stop'};
      d.peer_work=d.peer_work.filter(r=>r.candidate!==candidate.id);
      d.peer_work.push({node:connected,agent:id(18),label:'Planning',objective,task:null});
      d.states[candidate.task]='integration';
      d.gates[candidate.id]='approved';
      candidate.changes=[v.spec.repos[0].name];
      v.spec.publish=false;
      d.policy.publisher=handoff==='remote'?connected:d.device.id;
      d.enrolled=handoff!=='unenrolled';
      d.compact=handoff==='compact';
      if(handoff!=='missing')delete d.pending_evidence[candidate.id];
    }
    // Same last failure throughout. Only an unexpired retry blocks work.
    Object.assign(d.bindings[2],{available:false,retry_at:retrying?d.time+30:null});
    return d;
  }

  async function check({page,dialog,click,save,heading,navigate,fit}){
    await click('Try example');
    await save('Create example');
    await page.getByText('Boarding rule exercise',{exact:true}).waitFor();
    const seed=await rpc({op:'status'});
    assert.equal(seed.projects.length,1);
    assert.equal(seed.rewards.state,'disabled');
    assert(!seed.network&&!seed.contribution.enabled&&!seed.bindings.length&&!seed.jobs.length);
    active=true;
    await page.reload();
    await heading('Organization');
    const profiles=page.locator('.agents button.profile');
    const profile=i=>profiles.filter({has:page.getByRole('heading',{name:name(i),exact:true})});
    const roster=page.getByRole('region',{name:'Project agents'});
    const search=roster.getByRole('searchbox',{name:'Find an agent'});
    const device=roster.getByRole('combobox',{name:'Filter agents by device'});
    const activity=roster.getByRole('combobox',{name:'Filter agents by activity'});
    async function count(n){
      await roster.getByText(n+' of 30 agents',{exact:true}).waitFor();
      assert.equal(await profiles.count(),n);
    }
    const names=()=>profiles.locator('h2').allTextContents();
    const options=async select=>(await select.locator('option').allTextContents()).map(s=>s.trim());
    const badge=async locator=>(await locator.locator('.badge').first().innerText()).trim();
    const task=i=>page.locator('button.task-card').filter({hasText:work.get(i)[1]});
    for(const size of [{width:1440,height:940},{width:960,height:700}]){
      await page.setViewportSize(size);
      await navigate('Organization');
      const agents=page.locator('.metrics .stat').filter({hasText:'Agents'});
      await agents.getByText('2 working · 1 claimed',{exact:true}).waitFor();
      assert.equal(await agents.locator('strong').innerText(),'30');
      assert.equal(await page.locator('.sync-state span').innerText(),'1 connected');
      const summary=page.locator('button.agent');
      assert.equal(await summary.count(),6);
      assert.deepEqual((await summary.locator('strong').allTextContents()).slice(0,3),[name(8),name(18),name(19)]);
      assert.deepEqual((await summary.locator('.badge').allTextContents()).slice(0,3),['Implementing','Reviewing','Claimed']);
      assert(await summary.first().getByText('Generating',{exact:true}).isVisible());
      const feed=page.locator('.feed-row');
      assert.equal(await feed.filter({hasText:'Attempt failed · fixture'}).locator('svg.amber').count(),1);
      assert.equal(await feed.filter({hasText:'Attempt failed · example title'}).locator('svg.amber,svg.mint').count(),0);
      await fit();

      await navigate('Resources');
      const peers=page.locator('section.panel').filter({has:page.getByRole('heading',{name:'Peer status'})});
      assert.equal(await badge(peers.locator('.list-item').filter({hasText:'bbbbbbbb'})),'Online');
      assert.equal(await badge(peers.locator('.list-item').filter({hasText:'cccccccc'})),'Offline');
      await peers.getByText('Synced 1m ago',{exact:true}).waitFor();

      await navigate('Workforce');
      await count(30);
      const onboarding=page.locator('.list-item').filter({hasText:'private-init'});
      assert.equal(await badge(onboarding),'Setting up profile');
      assert.match(await onboarding.innerText(),/Reading prompt · 1 CPU thread/);
      await page.evaluate(async()=>{await document.fonts.ready;document.querySelector('main').scrollTop=0;});
      await fit();
      assert.deepEqual((await names()).slice(0,3),[name(8),name(18),name(19)]);
      assert.deepEqual(await options(device),['All devices · 3','This computer · 1 of 10 working',
        'bbbbbbbb · 1 of 10 working','cccccccc · Offline · 10']);
      assert.deepEqual(await options(activity),['All activity · 30','Working · 2','Claimed · 1',
        'Blocked · 0','Idle here · 7','Paused · 1','No current report · 19','Retired · 0']);
      for(const [i,text] of [[8,'Implementing'],[18,'Reviewing']]){
        const card=profile(i);
        assert.equal(await badge(card),text);
        await inViewport(card.locator('.badge').first(),text+' badge');
        await inViewport(card.locator('h2'),text+' name');
        await inViewport(card.getByText(work.get(i)[1],{exact:true}),text+' task');
      }
      await inViewport(profile(8).getByText('Generating',{exact:true}),'local phase');
      assert.equal(await profile(18).getByText('Generating',{exact:true}).count(),0);
      assert.equal(await page.getByText('Obsolete peer report',{exact:true}).count(),0);
      assert.equal(await badge(profile(7)),'No current job');
      assert.equal(await badge(profile(17)),'No activity reported');
      assert.equal(await badge(profile(19)),'Claimed');
      assert.equal(await badge(profile(28)),'Offline');
      await profile(28).getByText('Last attempt · '+work.get(28)[1],{exact:true}).waitFor();
      await profile(28).getByText('Checkpoint · 2m ago',{exact:true}).waitFor();
      await profile(28).getByText('Synced 1m ago',{exact:true}).waitFor();

      await activity.selectOption('running');
      await count(2);
      assert.deepEqual(await names(),[name(8),name(18)]);
      await device.selectOption(connected);
      await count(1);
      assert.deepEqual(await names(),[name(18)]);
      await activity.selectOption('claimed');
      await count(1);
      assert.deepEqual(await names(),[name(19)]);
      await search.fill('  '+name(18).toLowerCase()+'  ');
      await count(0);
      await page.getByText('No agents match these filters.',{exact:true}).waitFor();
      await activity.selectOption('');
      await count(1);
      assert.deepEqual(await names(),[name(18)]);
      await click('Clear filters');
      await count(30);
      assert.equal(await search.inputValue(),'');
      assert.equal(await device.inputValue(),'');
      assert.equal(await activity.inputValue(),'');
      await search.fill('LOCAL-9');
      await count(3);
      assert.deepEqual(await names(),[name(8),name(18),name(28)]);
      await device.selectOption(offline);
      await count(1);
      assert.deepEqual(await names(),[name(28)]);
      await search.fill('');
      await count(10);
      assert((await names()).every(n=>n.startsWith('Fixture C')));
      assert(await activity.locator('option[value=running]').isDisabled());
      assert((await options(activity)).includes('No current report · 10'));
      await fit();
      await device.selectOption(seed.device.id);
      await activity.selectOption('paused');
      await count(1);
      assert.deepEqual(await names(),[name(5)]);
      await click('Clear filters');
      const recovered=profile(2).getByText('Idle · Earlier provider issue',{exact:true});
      await recovered.waitFor();
      retrying=true;
      await profile(2).getByText('Waiting to retry',{exact:true}).waitFor();
      await page.getByText('Retry delay · 30 s',{exact:true}).waitFor();
      assert((await options(activity)).includes('Blocked · 1'));
      retrying=false;
      await recovered.waitFor();
      assert((await options(activity)).includes('Blocked · 0'));
      await fit();

      await navigate('Task board');
      await fit();
      const assigned=page.locator('.column-label').filter({hasText:'Assigned'});
      assert.equal(await assigned.locator('small').innerText(),'4');
      const validating='Validating on bbbbbbbb · peer report';
      await task(16).getByText(validating,{exact:true}).waitFor();
      assert(!/Another trusted device required/.test(await task(16).innerText()));
      assert.equal(await badge(task(8)),'Running');
      assert.equal(await task(8).locator('.task-worker small').innerText(),'Implementing');
      assert.match(await task(8).locator('.task-step').innerText(),/^Generating · First text in 600 ms/);
      assert.equal(await badge(task(19)),'Claimed');
      assert.equal(await task(19).locator('.task-worker small').innerText(),'Claimed');
      assert.equal(await badge(task(17)),'Blocked');
      assert.equal(await task(17).locator('.task-worker').count(),0);
      assert.equal(await badge(task(7)),'Activity unconfirmed');
      assert.equal(await badge(task(28)),'Offline');
      assert.equal(await task(28).locator('.task-worker small').innerText(),'Last claim');
      for(const [i,text] of [[28,'Started · activity unconfirmed · Round 2'],[17,'Earlier attempt · Round 2'],[16,validating],
        [18,name(18)+' · Reviewing on bbbbbbbb · reported by peer']]){
        await task(i).click();
        await dialog().getByText(text,{exact:true}).waitFor();
        assert(!/Obsolete peer report/.test(await dialog().innerText()));
        await click('Close');
        await dialog().waitFor({state:'hidden'});
      }
      await navigate('Reviews');
      const card=n=>page.locator('button.review-card').filter({hasText:id(n).slice(0,8)});
      await card(116).getByText(validating,{exact:true}).waitFor();
      await card(118).getByText('Reviewing on bbbbbbbb · peer report',{exact:true}).waitFor();
      assert.equal(await card(216).getByText(validating,{exact:true}).count(),0);
      await card(216).getByText('A different trusted device must validate it.',{exact:true}).waitFor();
      await card(116).click();
      await dialog().getByText(validating,{exact:true}).waitFor();
      await click('Close');
      await dialog().waitFor({state:'hidden'});
    }
    // A signed approval alone does not establish local handoff readiness.
    for(const [mode,expected] of [
      ['missing','Waiting for evidence'],['compact','Approved · Check evidence'],
      ['remote','Awaiting publisher'],['unenrolled','Publisher setup required'],['ready','Ready for handoff']
    ]){
      handoff=mode;
      await page.reload();
      await heading('Organization');
      const planning=name(18)+' is planning · peer report';
      await page.locator('article.objective').getByText(planning,{exact:true}).waitFor();
      await navigate('Task board');
      await page.locator('.banner').getByText(planning,{exact:true}).waitFor();
      await task(18).getByText(expected,{exact:true}).waitFor();
      assert.equal(await task(18).getByText('Ready for handoff',{exact:true}).count(),mode==='ready'?1:0);
    }
    const after=await rpc({op:'status'});
    assert.equal(after.rewards.state,'disabled');
    assert(!after.network&&!after.contribution.enabled&&!after.jobs.length&&!after.bindings.length);
    assert.deepEqual(after.policy.grants,seed.policy.grants);
    assert.deepEqual(after.view.agents,seed.view.agents);
    assert.deepEqual(after.view.tasks,seed.view.tasks);
    console.log('Passed 30-agent display across three computers at 1440 and 960 pixels.');
  }
  return {respond,check};
}
