// Integration harness. The webview boundary is emulated in this test only.
// A real kithraild uses a new encrypted profile. External services use offline fixtures.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { spawn, execFileSync } from 'node:child_process';
import { createConnection } from 'node:net';
import { mkdtemp, rm, mkdir, writeFile, readFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { resolve, join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { chromium } from 'playwright';
import { providerFixture } from './providers.mjs';
import { discoveryFixture } from './discovery.mjs';
import { farmingFixture } from './farming.mjs';
import { publicPickupFixture } from './public-pickup.mjs';
import { supervisionFixture } from './supervision.mjs';
import { workforceDisplayFixture } from './workforce-display.mjs';
import { privateWorkforceFixture } from './private-workforce.mjs';
import { publicationFixture } from './publication.mjs';
import { overviewFixture } from './overview.mjs';

const binary=process.env.KITHRAILD;
const live=process.env.KITHRAIL_TEST_LOCAL_TEAM==='1';
const testGuest=process.env.KITHRAIL_TEST_GUEST==='1';
const ollama=!!process.env.KITHRAIL_TEST_OLLAMA;
assert(binary,'Set KITHRAILD to the built daemon');
const root=await mkdtemp(join(tmpdir(),'kr-ui-'));
const home=join(root,'node');
const output=process.env.KITHRAIL_CAPTURES;
const dist=resolve('dist');
let server,browser,page;
const errors=[];

async function rpc(request) {
  const socket=createConnection(join(home,'control.sock'));
  socket.setTimeout(ollama||live||testGuest||request.op==='doctor'||request.op==='prepare_cargo'?240000:12000,()=>socket.destroy(new Error('daemon timed out')));
  try {
    await once(socket,'connect');
    const data=Buffer.from(JSON.stringify(request));
    const header=Buffer.alloc(4);
    header.writeUInt32BE(data.length);
    socket.write(Buffer.concat([header,data]));
    let bytes=Buffer.alloc(0);
    for await(const chunk of socket) {
      bytes=Buffer.concat([bytes,chunk]);
      if(bytes.length>=4 && bytes.length>=4+bytes.readUInt32BE()){
        const r=JSON.parse(bytes.subarray(4));
        if('error'in r)throw Error(r.error);
        return r.result;
      }
    }
    throw Error('connection closed');
  }finally{socket.destroy();}
}
async function start() {
  server=spawn(binary,['--home',home,'--key-file',join(root,'key'),'serve','--offline'],{cwd:root,stdio:['ignore','ignore','inherit']});
  // The OS may verify the signed bundle on the first executable launch.
  // Abort on a real child exit and keep the disconnected case bounded.
  const startDeadline=Date.now()+60000;
  while(Date.now()<startDeadline){
    if(server.exitCode!==null||server.signalCode)throw Error('kithraild exited');
    try{return await rpc({op:'identity'});}catch{await delay(75);}
  }
  throw Error('daemon not responding');
}
async function stop(){
  if(!server||server.exitCode!==null||server.signalCode)return;
  const done=once(server,'exit');
  server.kill('SIGTERM');
  const timer=setTimeout(()=>server.kill('SIGKILL'),15000);
  await done;
  clearTimeout(timer);
}
async function capture(name){
  if(!output)return;
  await page.evaluate(async()=>{await document.fonts.ready;await Promise.all(document.getAnimations().filter(a=>a.playState==='running'&&a.effect.getTiming().iterations!==Infinity).map(a=>a.finished.catch(()=>{})));});
  await page.screenshot({path:join(output,'ui-'+name+'.png')});
}
function button(name) {return page.getByRole('button',{name,exact:true});}
async function localHead(folder){
  const head=execFileSync('/usr/bin/git',['-c','core.hooksPath=/dev/null','-c','protocol.allow=never','rev-parse','--verify','HEAD^{commit}'],
      {cwd:folder,encoding:'utf8',env:{GIT_CONFIG_NOSYSTEM:'1',GIT_CONFIG_GLOBAL:'/dev/null',GIT_NO_REPLACE_OBJECTS:'1',GIT_OPTIONAL_LOCKS:'0',GIT_NO_LAZY_FETCH:'1',PATH:'/usr/bin:/bin'}}).trim();
  assert.match(head,/^[a-f0-9]{40}$/);
  return head;
}
async function click(name){await button(name).first().click();}
function dialog(){return page.getByRole('dialog');}
function activation(){return dialog().getByLabel('Enable background contributions for all authorized projects on this computer',{exact:true});}
async function approveActivation(submit){
  assert(await button(submit).isDisabled());
  assert(await activation().evaluate(node=>node.required&&!node.checked));
  await activation().check();
}
async function save(name){
  await dialog().getByRole('button',{name,exact:true}).click();
  await dialog().waitFor({state:'hidden'});
}
async function field(name,value){
  await dialog().getByLabel(name,{exact:true}).fill(value);
}
async function heading(name){await page.getByRole('heading',{level:1,name,exact:true}).waitFor();}
async function navigate(name){await page.getByRole('navigation').getByRole('button',{name,exact:true}).click();await heading(name); assert.equal(await page.locator('nav [aria-current=page]').getAttribute('aria-label'),name);}
async function fit(){
  const overflow=await page.locator('main').evaluate(m=>m.scrollWidth-m.clientWidth);
  assert(overflow<=1,'Unintended horizontal overflow of '+overflow+' px');
}
try{
  if(ollama){
    const models=join(root,'local-library');
    process.env.OLLAMA_MODELS=models;
    const tag=join(models,'manifests','registry.ollama.ai','library','hosted');
    await mkdir(tag,{recursive:true});
    await mkdir(join(models,'blobs'));
    await writeFile(join(tag,'latest'),JSON.stringify({schemaVersion:2,layers:[]}));
  }
  const device=await start();
  browser=await chromium.launch({headless:true,args:process.env.KITHRAIL_TEST_CPU_BROWSER==='1'?['--disable-gpu']:[]});
  page=await browser.newPage({viewport:{width:1440,height:940}});
  page.setDefaultTimeout(6500);
  page.on('pageerror',err=>{errors.push(String(err));console.error(err);});
  page.on('console',msg=>{if(msg.type()==='error')console.error(msg.text());});
  await page.route('**/*',async route=>{
    const url=new URL(route.request().url());
    if(url.origin!=='https://test.kithrail.invalid')return route.abort();
    const path=url.pathname==='/'?'/index.html':url.pathname;
    if(!/^\/(index\.html|assets\/[a-zA-Z0-9_.-]+)$/.test(path))return route.abort();
    await route.fulfill({path:dist+path});
  });
  const checkRestart=process.env.KITHRAIL_TEST_UPGRADE==='1';
  const hostProbe=process.env.KITHRAIL_TEST_HOST_LIMITS==='1';
  let needsUpdate=checkRestart, canDispatch=checkRestart, restartCount=0;
  const moveProbe=process.env.KITHRAIL_TEST_RELOCATION==='1';
  let needsMove=moveProbe, transferProbe=null, partialProbe=null, failedProbe=null;
  let validationProbe=null, goalProbe=null, deliveryProbe=null, idleProbe, thermalProbe;
  let alternateProbe=null, inspectingProbe=false, renewalProbe=null, trialCoverage=null;
  const movement={id:'pinned-move',from:'/offline/Kithrail.app',to:'/offline/Current/Kithrail.app',models:['qwen3-0.6b-q8']};
  const discovery=process.env.KITHRAIL_TEST_DISCOVERY==='1'?discoveryFixture(rpc):null;
  if(discovery)await page.exposeFunction('studyAction',discovery.studyAction);
  const farming=process.env.KITHRAIL_TEST_FARMING==='1'?farmingFixture(rpc):null;
  if(farming)await page.exposeFunction('releaseFarmHold',farming.native);
  if(farming)await page.exposeFunction('createFarmHold',farming.hold);
  if(farming)await page.exposeFunction('createHeldObjective',farming.create);
  if(farming)await page.exposeFunction('planFarmHold',farming.plan);
  if(farming)await page.exposeFunction('pinScheduler',farming.pin);
  const pickup=process.env.KITHRAIL_TEST_PUBLIC_PICKUP==='1'?publicPickupFixture(rpc):null;
  await page.exposeFunction('publicPickup',pickup?.native??(args=>{
    assert.deepEqual(args,{action:'status'});
    return {enabled:false,paused:false,policy:null,projects:[]};
  }));
  const supervision=process.env.KITHRAIL_TEST_SUPERVISION==='1'?supervisionFixture(rpc):null;
  if(supervision)await page.exposeFunction('supervisionAction',supervision.native);
  const workforce=process.env.KITHRAIL_TEST_WORKFORCE==='1'?workforceDisplayFixture(rpc):null;
  const fleet=process.env.KITHRAIL_TEST_FLEET==='1'?privateWorkforceFixture(rpc):null;
  if(fleet)await page.exposeFunction('privateWorkforce',fleet.native);
  const providers=process.env.KITHRAIL_TEST_PROVIDERS==='1'?providerFixture(rpc):null;
  if(providers)await page.exposeFunction('providerReview',providers.native);
  const publication=publicationFixture(rpc);
  const overview=overviewFixture();
  await page.exposeFunction('publisherReview',publication.native);
  let releaseChecks=0;
  // The signed-file interoperability test runs in the Network workspace.
  // This display-only fixture exercises exact wei formatting and renderer
  // permissions without giving the browser a path, wallet or account key.
  let accountProbe=null,readCount=0,losePairReply=false,rewardDisconnected=false;
  const sourcePin='e'.repeat(64);
  // A public pin and a public profile exercise the real challenge export.
  // The corresponding Safe signature is exercised in Network's contract-core suite.
  const contractPin='20053634146c175516ab863724ded91b5925e426b2d1de08c57b593de48bcd50';
  await page.exposeFunction('contractChallenge',async args=>{
    assert.deepEqual(args,{expected:contractPin});
    const profile={network:'9c'.repeat(32),chain_id:82778318700545,address:'0x'+'11'.repeat(20),
      code_hash:'5f'.repeat(32),verifier:'d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a'};
    const source=join(root,'verifier-public.json'), dest=join(root,'contract-request.json');
    await writeFile(source,JSON.stringify(profile),{flag:'wx',mode:0o600});
    const challenge=['--home',home,'rewards','contract-challenge','--profile',source,'--expected',args.expected,'--output'];
    assert.throws(()=>execFileSync(binary,[...challenge,join(root,'absent','request.json')],
      {cwd:root,encoding:'utf8',stdio:'pipe'}),e=>e.stderr.includes('No reward request was sent'));
    assert.equal((await rpc({op:'rewards',request:{action:'status'}})).state,'enabled');
    const result=JSON.parse(execFileSync(binary,[...challenge,dest],{cwd:root,encoding:'utf8'}));
    const signed=JSON.parse(await readFile(dest,'utf8'));
    assert.equal(signed.value.version,2);
    assert.equal(signed.value.device,device.id);
    assert.equal(signed.value.expires_at-signed.value.issued_at,600);
    assert.deepEqual(signed.value.contract,profile);
    assert(result.bytes<4096);
    return true;
  });
  await page.exposeFunction('readStatement',args=>{
    assert(accountProbe);
    assert.deepEqual(args,{source:readCount?null:sourcePin});
    readCount++;
    accountProbe.statement={
      source:sourcePin,network:'a'.repeat(64),block:'b'.repeat(64),height:8568,
      state_root:'c'.repeat(64),nonce:'3',chain_time:1763647805,
      observed_at:Math.floor(Date.now()/1000)-(readCount===1?901:0),stale:readCount===1,
      balance_wei:'1234567890123456789012',claimed_wei:'4123000000000000000',
      available_wei:readCount===1?null:'1',
      credits:readCount===1?null:{earned_wei:'4123000000000000001',agents:[{
        agent:'f'.repeat(64),earned_wei:'3000000000000000001',available_wei:'1'
      }]}
    };
    return true;
  });
  let poolReads=0;
  await page.exposeFunction('readPoolStatement',()=>{
    assert.equal(accountProbe?.statement?.source,sourcePin);
    const at=Math.floor(Date.now()/1000);
    poolReads++;
    accountProbe.pool_statement={
      height:8569,block:'8'.repeat(64),observed_at:at-1,expires_at:at+45,
      stale:poolReads===2,tickets:3,excluded:1,
      outstanding_wei:'18000000000000000',claimed_wei:'16000000000000000'
    };
    return true;
  });
  const intakePreviews=[];
  const heldPreviews=[],heldReviews=[];
  await page.exposeFunction('confirmHeldIssues',({selection})=>{
    assert.equal(process.env.KITHRAIL_TEST_ACCESS,'1');
    heldReviews.push(selection);
    return false; // Cancel in the simulated native dialog. Never enable the source.
  });
  let intakeProbe=null;
  await page.exposeFunction('bridge',async request=>{
    if(rewardDisconnected&&request.op==='status')throw Error('Temporary reward setup disconnection');
    if(request.op==='enable_intake')assert(!request.request.issue_hold,'Held issues require a native confirmation');
    if(request.op==='inspect_intake'&&process.env.KITHRAIL_TEST_ACCESS==='1'){
      if(request.request.issue_hold){
        const status=await rpc({op:'status',project:request.project});
        const {issue_hold,selection,limit,follow_ups,repository}=request.request;
        const repo=status.view.spec.repos.find(r=>r.name===repository);
        assert.equal(repo.remote,'local/timetable');
        heldPreviews.push(request);
        return {project:request.project,device:status.device.id,revision:status.intake.revision,
          spec:status.spec_hash,approval:'b'.repeat(64),issue_hold,scanned:0,eligible:[],
          scope:{limit,follow_ups,issues:{remote:repo.remote,repository_id:'402',selection}}};
      }
      assert.equal(request.request.repository,null,'Keep the no-origin checkout offline');
      intakePreviews.push(request);
    }
    assert.notEqual(request.op,'public_work','Only the dedicated pickup command may reach public work');
    assert.notEqual(request.op,'fleet','Private workforce requires the dedicated native command');
    if(request.op==='network_activity')return overview.read(request);
    if(request.op==='rewards'){
      assert(['status','enable','disable','revoke','withdraw','parts','forget_statement','forget_pool_statement'].includes(request.request.action));
      if(accountProbe&&request.request.action==='forget_pool_statement'){
        delete accountProbe.pool_statement;
        return accountProbe;
      }
      if(accountProbe&&request.request.action==='forget_statement'){
        accountProbe.statement=null;
        delete accountProbe.pool_statement;
        return accountProbe;
      }
      return rpc(request);
    }
    if(providers)return providers.respond(request);
    if(discovery)return discovery.respond(request);
    if(farming)return farming.respond(request);
    if(pickup)return pickup.respond(request);
    if(supervision)return supervision.respond(request);
    if(workforce)return workforce.respond(request);
    if(fleet)return fleet.respond(request);
    // A display-only fixture checks independent goal links without VM access.
    if(goalProbe && request.op==='evidence' && request.project===goalProbe.project){
      assert(request.inspect);
      const run=goalProbe.runs.find(row=>row.proof===request.object);
      assert(run?.available);
      return {report:{check:run.check,status:0,stdout:run.passed?'119':'150',stderr:''},
        validation:{goal:'boarding must print one number, at most 120.50',
          problem:run.passed?null:'Measured 150, above the target.'}};
    }
    // Simulate GitHub for this offline UI test. Never forward a network request.
    if(request.op==='check_release'){
      assert.deepEqual(request,{op:'check_release'});
      releaseChecks++;
      if(releaseChecks===2)throw Error('Temporary release check failure');
      const available=releaseChecks>2;
      return {state:available?'available':'unpublished',installed:'0.1.13',latest:available?'0.1.14':null,
        page:'https://github.com/KithrailLabs/kithrail/releases'+(available?'/tag/v0.1.14':'')};
    }
    if(request.op==='relocate' && moveProbe){
      assert(needsMove&&!needsUpdate&&!canDispatch);
      assert.equal(request.expected,movement.id);
      needsMove=false;
      return {updated:true,change:movement};
    }
    if(request.op==='import_repository'&&process.env.KITHRAIL_TEST_ACCESS==='1'){
      assert.equal(request.expected?.length,64);
      await assert.rejects(rpc({...request,expected:'0'.repeat(64)}),/access rules changed/);
      assert(!(await rpc({op:'status'})).projects.some(p=>p.name==='timetable'));
    }
    const reply=await rpc(request);
    if(accountProbe&&request.op==='status')reply.rewards=accountProbe;
    if(request.op==='status')overview.apply(reply);
    if(intakeProbe&&request.op==='status'&&reply.view?.project===intakeProbe){
      // Display the last publisher scan without enabling any source or polling GitHub.
      reply.intake={...reply.intake,active:true,issues:2,settings:{follow_ups:false,limit:2,
        issues:{remote:'fixture/demo',repository_id:'402',selection:'labelled'}},
        cursor:{issue_hold:'funded',last:reply.time-2,next:reply.time+898,scanned:9,admitted:2,page:1,problem:null,
          skipped:[{reason:'too_long',number:11},{reason:'too_long',number:15},
            {reason:'invalid_text',number:12},{reason:'reserved',number:13},
            {reason:'duplicate'},{reason:'duplicate'},{reason:'unverified'}]}};
    }
    if(trialCoverage&&request.op==='status'&&reply.view?.project===trialCoverage.project){
      // Exercise only the display of the daemon's team inventory. Never write
      // the example grants or balances used for this preview to the profile.
      const current=reply.projects.find(p=>p.id===trialCoverage.project);
      Object.assign(current.coverage,trialCoverage.coverage);
      reply.validation=current.coverage.validation;
      if(trialCoverage.invite){
        const {account,settings}=trialCoverage.invite;
        reply.bindings.push({id:'offline-claude',model:'Offline reviewer',provider:'claude',agent:'offline-claude',
          skills:['review'],projects:[trialCoverage.project],registered:true,budget:true,
          disabled:false,gpu:false,personal_blocked:false,account});
        if(settings)reply.intake={...reply.intake,active:true,publisher:true,settings};
      }
      if(trialCoverage.limits){
        // An installed, compatible guest and an existing hosted assignment.
        // No real provider account or enrollment is involved.
        reply.limits_hash=trialCoverage.limits;
        reply.guest_gaps=[];
        reply.guest_issue=null;
        reply.bindings.push({id:'offline',model:'Offline model',provider:'codex',agent:'offline',
          skills:['plan','implement','review'],projects:[trialCoverage.project],
          registered:true,budget:true,disabled:false,gpu:false});
      }
    }
    if(deliveryProbe && request.op==='outcome' && request.objective===deliveryProbe.key){
      // Rendering fixture only. The read-only daemon stays on its original
      // task with no execution, publisher or sign-in permissions.
      const {result}=deliveryProbe;
      reply.status=result.status;
      const landed=result.status==='integrated'||result.status==='accepted_document';
      reply.page_counts.attempts=1;
      reply.page_counts.implementation_tokens=1340;
      const progress=landed?['completed','The project recorded acceptance.']
        :result.gate==='rejected'?['rejected','Review the findings.']
        :result.gate==='review'?['review','Awaiting independent review.']
        :['integration','Check the publisher route and current repository base.'];
      [reply.tasks[0].state,reply.tasks[0].next]=progress;
      reply.tasks[0].results=[result];
      reply.tasks[0].total_results=1;
    }
    if(goalProbe && request.op==='status' && reply.view?.project===goalProbe.project){
      // Compact status omits the full review ballots and pending proof list.
      reply.goal_status[goalProbe.key].observations=goalProbe.runs;
    }
    if(renewalProbe&&request.op==='status'&&reply.view?.project===renewalProbe.project){
      // Only project the link. Neither objective is edited or authorized for work.
      reply.view.maintenance??={};
      reply.view.maintenance[renewalProbe.successor]={agent:'local-example',note:'example-note',
        renewal:{grant:'example-window',predecessor:renewalProbe.predecessor,number:1}};
    }
    if(alternateProbe && request.op==='status' && reply.view?.project===alternateProbe && reply.maintenance){
      // Exercise the local recovery explanation without enabling inference.
      reply.blocked='Waiting for GPU load to settle';
      if(inspectingProbe)reply.jobs.push({key:'maintenance-active',project:alternateProbe,
        task:null,agent:null,started:reply.time-2,label:'Inspecting project',operation:{kind:'discover'}});
      Object.assign(reply.maintenance,{attempted:true,alternate:true,local_enabled:true,
        outcome:{outcome:'unknown_reference',at:reply.time,message:'The suggestion did not cite a supplied source.'}});
    }
    if(request.op==='status'&&idleProbe!==undefined){
      // UI-only activity samples. Leave the real contribution grant untouched.
      reply.health.idle_secs=idleProbe;
      Object.assign(reply.health,thermalProbe);
      Object.assign(reply.contribution,{idle_seconds:600,enabled:true,headless:false});
      reply.blocked=reply.automatic_guest_blocked='Waiting for inactivity';
    }
    if(request.op==='status'&&needsMove&&!needsUpdate)reply.relocation=movement;
    // Display-only fixture. The daemon independently tests both devices'
    // permissions and rejects a validation signed by the authoring device.
    if(validationProbe?.routine && request.op==='recap'){
      const item=reply.items.find(row=>row.project===validationProbe.project && row.objective===validationProbe.objective);
      assert(item);
      Object.assign(item,{phase:'validator_shortage',attention:true,task:validationProbe.task,candidate:validationProbe.candidate});
      reply.attention=reply.items.filter(row=>row.attention).length;
    }
    if(validationProbe && request.op==='status' && reply.view?.project===validationProbe.project){
      const task=Object.values(reply.view.tasks).find(t=>t.work.title==='Plan express services');
      const id='c'.repeat(64), artifact='d'.repeat(64);
      Object.assign(validationProbe,{objective:task.objective,task:task.id,candidate:id});
      if(validationProbe.routine)reply.policy.public_reviews={operators:{[reply.policy.owner]:'e'.repeat(64)},excluded:[]};
      task.work.risk=validationProbe.routine?'routine':'high';
      reply.states[task.id]='validation';
      reply.preferred_candidates[task.id]=id;
      reply.gates[id]='tests';
      reply.view.candidates[id]={id,spec:reply.spec_hash,epoch:reply.view.epoch,task:task.id,attempt:'exercise',
        artifact,changes:[],authors:[],checks:[],reviews:{},round:task.round,risk:task.work.risk,created:reply.time,
        adopted:[],validator:null,permit:false,published:false,reopened:false,staged:{}};
      reply.pending_evidence={[id]:[artifact]};
      reply.validation_queue={[id]:{needs_another_device:true,remote:validationProbe.remote,remote_online:0,
        reason:validationProbe.routine?'Public verification needs a separate verified operator':
          'This computer contributed to the change. A different trusted device must validate it.'}};
      if(validationProbe.scope){
        // An older daemon can still return a hold for an obsolete proposal.
        // Exercise a status refresh while the retry confirmation is open.
        const scope=validationProbe.scope;
        reply.validation_queue={};
        reply.gates[id]=scope==='round'?'permission':'review';
        reply.states[task.id]=scope==='round'?'ready':scope;
        if(scope!=='review')delete reply.preferred_candidates[task.id];
        if(scope==='round')task.round++;
        else reply.review_queue[id]={remaining:3,eligible:0,remote:0,remote_online:0,
          need_family:true,split:false,local:[{agent:'fixture',hold:'fixture-hold',
            reason:'Waiting for another reviewer.',retry_at:null}]};
      }
      if(validationProbe.correction){
        reply.states[task.id]='rejected';
        reply.gates[id]='failed';
        reply.validation_queue={};
        reply.resumptions={[task.id]:{attempt:'exercise',used:1,limit:3,correction:true,next_step:null}};
        reply.waiting[task.id]=['Waiting for memory or disk space','Another worker is busy'];
        reply.bids=[];
        if(validationProbe.resumed){
          delete reply.waiting[task.id];
          if(validationProbe.resumed==='legacy'){
            // An older daemon supplied only the bid preview.
            delete reply.retry_ready;
            reply.bids=[{task:task.id}];
          }else{
            // A separate local bid qualifies after all 128 preview slots.
            reply.retry_ready=[task.id];
            reply.bids=Array.from({length:128},(_,i)=>({task:'other-'+i}));
            reply.states[task.id]='suspended';
            delete reply.preferred_candidates[task.id];
            delete reply.view.candidates[id];
            delete reply.gates[id];
            reply.resumptions[task.id].correction=false;
            if(validationProbe.resumed==='empty')delete reply.resumptions[task.id];
          }
        }
      }
    }
    // Exercise the Linux UI on the Mac test machine, without changing actual grants.
    if(hostProbe&&request.op==='status'){
      reply.host_limits={cores:4,memory_mib:1536,disk_mib:2048,seconds:900,pids:100};
    }
    if(partialProbe&&request.op==='status'&&reply.view?.project===partialProbe){
      const first=reply.view.spec.checks[0];
      reply.view.spec.checks.push({...first,name:'large import'});
      reply.baseline={spec:reply.spec_hash,epoch:reply.view.epoch,passed:false,started:reply.time-40,
        finished:reply.time-15,phase:'check 2 of 2 · large import',failure:'Source read exceeds remaining transfer allowance',
        sources:{layered:true,requested:4,files:76,transferred:8*1048576,bytes:110*1048576},
        transfer:{used:8*1048576,limit:8*1048576},
        checks:[{name:first.name,status:0,millis:22,passed:true,transfer_bytes:8192,output:'Saved local transcript',problem:null}]};
    }
    if(failedProbe&&request.op==='status'&&reply.view?.project===failedProbe.project){
      const first=reply.view.spec.checks[0];
      reply.baseline_key=failedProbe.key;
      reply.baseline={spec:reply.spec_hash,epoch:reply.view.epoch,passed:false,started:reply.time-40,
        finished:reply.time-10,phase:null,failure:null,
        checks:[{name:first.name,status:1,millis:42,passed:false,output:'private-output /redacted/example/home',problem:'private-diagnostic'}]};
    }
    if(transferProbe&&request.op==='status'&&reply.view){
      const largest=transferProbe==='minute-exact'?8*1048576:8*1048576+48;
      const stuck={project:reply.view.project,endpoint:'0023df45961b',last_sync:reply.time,online:true,
        error:null,deferred:1,received:0,deferred_bytes:largest,largest_deferred:largest};
      const key=stuck.project+'/'+stuck.endpoint;
      const probe={...stuck,last_pull_ms:5300,reconnects:transferProbe==='disk'?2:1};
      reply.links={...reply.links,[key]:probe};
      reply.peers={...reply.peers,'f1039a247bba':{endpoint:stuck.endpoint,online:true,last_sync:reply.time}};
      reply.policy.grants.f1039a247bba={device:{id:'f1039a247bba',endpoint:stuck.endpoint},role:'executor',trusted:true,expires:0};
      reply.cache_disk_allowance=transferProbe==='disk'?0:100*1048576;
      reply.sync_mib=transferProbe==='sync'?8:transferProbe==='disabled'?0:20;
      reply.cache_mib=transferProbe==='quota'?5:80;
      reply.artifact_bytes=0;
      if(['minute','minute-exact','window','clock'].includes(transferProbe)){
        const limit=transferProbe.startsWith('minute')?8:10;
        const used=transferProbe==='minute'?0:2;
        const held=transferProbe==='clock';
        reply.physical_limits={...reply.physical_limits,payload_clock_hold:held,
          power_clock_hold:held,can_compute:!held,charged_ws:held?1800:0,
          limits:{power:held?{watts:120,daily_wh:1}:null,peer_mib_per_minute:limit},
          payload_bytes:used*1048576,payload_remaining:held?0:(limit-used)*1048576};
      }
      if(hostProbe){
        const full=transferProbe==='disk';
        if(full){
          const sample={agent:'sample',model:'Offline reviewer',provider:'local',calls:8,
            input:600,output:200,millis:800,peak_mib:500,failures:1,interruptions:2,unreported:0,updated:reply.time};
          reply.view.agents.sample={node:reply.device.id,model:sample.model,family:'test',provider:'local',
            capabilities:['review'],context:4096,profile:{name:'',presentation:'neutral',
              avatar:{version:1,face:0,hair:1,eyes:0,expression:0,outfit:0,accessory:0,skin:0,hair_color:0,eye_color:0,accent:0}}};
          reply.experience.sample={personal:{attempts:4,accepted:2,reviews:3,accurate:1,
            defect_reviews:2,false_approvals:1,confirmed_rejections:3},version:{},family:{}};
          reply.model_usage=[
            {...sample,activity:'Implementing',outcomes:{kind:'implementation',successful:2,assessed:4,
              per_100_calls:25,tokens_per_success:400}},
            {...sample,activity:'Reviewing',unreported:1,outcomes:{kind:'review',successful:1,assessed:3,
              per_100_calls:12.5,tokens_per_success:null}}
          ];
        }
        if(full)reply.bindings.push({id:'bench-probe',model:'Offline reviewer',agent:'sample',provider:'local',
          skills:['implement','review'],projects:[reply.view.project],disabled:true,benchmark:null,gpu:false,budget:true,account:null,
          edit_benchmark:{at:reply.time-30,generated:615,millis:27000,peak_mib:1350,
            conditions:{model:'Offline reviewer',weights_sha256:'1d'.repeat(32),license:'Apache-2.0',
              license_sha256:[],formatter:null,suite:'ac'.repeat(32),
              system:'linux',architecture:'x86_64',gpu:false,threads:2,max_tokens:512},
            observations:['admit','fare','width','reserve','retry','fare_class'].map((name,i)=>({
              case:name,correction:i>=3,verdict:['exact','different','exact','unchanged','exact','invalid'][i]
            }))},
          review_benchmark:{at:reply.time-15,correct:1,false_approvals:1,unsafe_cases:1,output_limit:384,
            conditions:{model:'Offline reviewer',weights_sha256:'1d'.repeat(32),license:'Apache-2.0',
              license_sha256:['ef'.repeat(32)],formatter:null,suite:'ae'.repeat(32),
              system:'linux',architecture:'x86_64',gpu:false,threads:2,max_tokens:384},
            generated:134,millis:4500,observations:[
              {case:'complete',edit:'seats_free > 0 and doors_open',expected:'approve',actual:'approve',explanation:'Checked both conditions.'},
              {case:'boundary',edit:'seats_free >= 0 and doors_open',expected:'reject',actual:'approve',explanation:'<b>Untrusted sample</b>'}
            ]}});
        if(full)reply.jobs.push({key:'reservation-check',project:reply.view.project,task:null,agent:null,
          started:reply.time-2,label:'Finishing private VM',operation:{kind:'validate'},
          reserved:{memory_mib:512,disk_mib:1024},progress:{turns:0,usage:{input:0,output:0,tools:0},
            transfer:{used:12*1048576,limit:16*1048576,source_bytes:11*1048576,source_files:10,last_transfer:reply.time}}});
        if(full)reply.jobs.push({key:'local-turn',project:reply.view.project,task:null,agent:null,
          started:reply.time-34,label:'Reviewing',provider:'local',operation:{kind:'review'},
          progress:{turns:2,phase:'Generating',cpu_threads:1,first_text_ms:15200,response_bytes:32,
            usage:{input:42,output:15,tools:0}}});
        reply.blocked='Memory pressure';
        Object.assign(reply.health,{os:'linux',memory_pressure:true,total_mib:3072,free_mib:full?0:391,
          linux_memory:{host_total_mib:16384,host_free_mib:8192,limit_mib:3072,remaining_mib:full?0:391,
            some_bp:1100,full_bp:125,unavailable:transferProbe==='disabled'}});
      }
    }
    if(needsUpdate&&request.op==='status'){
      reply.upgrade={installed:'0.1.14',running:'0.1.13',older:true};
      reply.contribution.enabled=canDispatch;
    }
    if(request.op==='stop_local')canDispatch=false;
    return reply;
  });
  await page.exposeFunction('restartProbe',async args=>{
    assert(checkRestart&&needsUpdate&&!canDispatch);
    assert.deepEqual(args,{device:device.id,expected:'0.1.13',online:false});
    assert.equal((await rpc({op:'status'})).contribution.enabled,false);
    await stop();
    const old=device.id;
    const next=await start();
    assert.equal(next.id,old);
    needsUpdate=false;
    restartCount++;
  });
  await page.exposeFunction('chooseModels',()=>process.env.KITHRAIL_TEST_OLLAMA??null);
  await page.exposeFunction('chooseCheckout',()=>join(root,'timetable'));
  await page.exposeFunction('verifyPair',()=>{
    const prefix=needsUpdate?'prior':'sample';
    const report=JSON.parse(execFileSync(binary,['--home',home,'--key-file',join(root,prefix+'.kithrail-key'),'verify-backup',join(root,prefix+'.kithrail-db')],{cwd:root,encoding:'utf8'}));
    assert(report.verified && !report.installed);
    return {name:prefix+'.kithrail-db',bytes:report.bytes,projects:report.projects.length,device:report.device};
  });
  await page.exposeFunction('saveFile',async record=>{
    if(record.kind==='pair_challenge'){
      const name=losePairReply?'lost-reply.json':'test-activation.json';
      const result=JSON.parse(execFileSync(binary,['--home',home,'rewards','challenge',
        '--chain-id',String(record.chain_id),'--address',record.address,'--output',join(root,name)],{cwd:root,encoding:'utf8'}));
      const signed=JSON.parse(await readFile(join(root,name),'utf8'));
      assert.equal(signed.value.device,device.id);
      assert.equal(signed.value.address,record.address);
      assert.equal(signed.value.expires_at-signed.value.issued_at,600);
      assert.equal(signed.value.chain_id,record.chain_id);
      assert(result.bytes<4096);
      if(losePairReply)throw Error('Pairing export unconfirmed. A request may already be pending.');
      return {name};
    }
    if(live&&record.kind==='example'){
      const name='Valley Express.bundle';
      const confirmation=await rpc({op:'finish_example',project:record.project,candidate:record.candidate,output:join(root,name)});
      assert(confirmation.completed);
      return {name};
    }
    if(record.kind==='backup'){
      const name=needsUpdate?'prior.kithrail-db':'sample.kithrail-db';
      await rpc({op:'backup',path:join(root,name)});
      return {name};
    }
    if(record.kind==='recovery'){
      const name=needsUpdate?'prior.kithrail-key':'sample.kithrail-key';
      execFileSync(binary,['--home',home,'--key-file',join(root,'key'),'recovery',join(root,name)],{cwd:root});
      return {name};
    }
    throw Error('Unrecognized export');
  });
  await page.addInitScript(()=>{
    window.__TAURI_INTERNALS__={
      transformCallback:()=>1,
      invoke(command,args){
        if(command==='connect_node'||command==='dashboard_ready'||command.startsWith('plugin:event|'))return Promise.resolve(1);
        if(window.trialProbe && !(command==='control'&&['status','network_activity'].includes(args.request.op))){
          if(window.trialSetup&&command==='control'&&args.request.op==='setup_environment'){
            window.trialSetup.push(structuredClone(args.request));
            return Promise.resolve({});
          }
          window.trialProbe.push(command==='control'?args.request.op:command);
          return Promise.reject(new Error('Provider preview must stay offline and read-only'));
        }
        if(command==='control')return window.bridge(args.request).then(reply=>{
          if(args.request.op==='status'){
            const {view,local_team,installed,catalog}=reply;
            window.currentTeam={project:view?.project,local_team,installed,catalog};
          }
          return reply;
        });
        if(command==='model_study')return window.studyAction(args.action);
        if(command==='supervise_device')return window.supervisionAction(args.action);
        if(command==='private_workforce')return window.privateWorkforce(args.action);
        if(command==='public_task_pickup')return window.publicPickup(args);
        if(command==='release_farm_hold')return window.releaseFarmHold(args.hold);
        if(command==='create_farm_hold')return window.createFarmHold(args);
        if(command==='create_held_objective')return window.createHeldObjective(args);
        if(command==='enable_held_issues')return window.confirmHeldIssues(args);
        if(command==='plan_farm_hold')return window.planFarmHold(args);
        if(command==='pin_farm_scheduler')return window.pinScheduler(args.selection);
        if(command==='contract_challenge')return window.contractChallenge(args);
        if(command==='import_statement')return window.readStatement(args);
        if(command==='import_pool_statement')return window.readPoolStatement();
        if(command==='review_publication')return window.publisherReview(args);
        if(['add_provider_key','review_account','claude_code_auth','cancel_claude_code_login','cursor_login'].includes(command))return window.providerReview(command,args);
        if(command==='restart_paused_node')return window.restartProbe(args);
        if(command==='choose_ollama_directory')return window.chooseModels();
        if(command==='choose_repository')return window.chooseCheckout();
        if(command==='verify_backup')return window.verifyPair();
        if(command==='save_record')return window.saveFile(args.record);
        return Promise.reject(new Error('Unknown IPC request'));
      }
    };
    window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener(){}};
  });
  await page.goto('https://test.kithrail.invalid/');
  if(checkRestart){
    await heading('Update the running node');
    assert.equal(await button('Restart paused node').count(),0);
    await capture('upgrade');
    await click('Stop local work');
    await button('Restart paused node').waitFor();
    await capture('paused-upgrade');
    await page.getByText('Back up before updating',{exact:true}).click();
    await click('Save backup…');
    await page.getByText('Saved prior.kithrail-db').waitFor();
    await click('Recovery key');
    await click('Export private key…');
    await page.getByText('Saved prior.kithrail-key').waitFor();
    await click('Verify backup and key…');
    await page.getByText(/Verified prior.kithrail-db.*This device/).waitFor();
    await capture('upgrade-backup');
    await click('Restart paused node');
  }
  await heading('Would you like to enable KITH rewards?');
  assert.equal(await page.getByRole('navigation').count(),0);
  assert.equal((await rpc({op:'rewards',request:{action:'status'}})).state,'unanswered');
  await capture('reward-consent');
  if(process.env.KITHRAIL_TEST_REWARDS==='1'){
    await click('Yes, enable KITH rewards');
    await heading('Control center');
    await click('Connect');
    await page.getByText(/A transfer request is never required/).waitFor();
    await click('Restore');
    await page.getByText(/without entering recovery words/).waitFor();
    await click('Contract wallet');
    const pinField=page.getByLabel('Contract verifier pin');
    await pinField.fill('0x'+'e'.repeat(62));
    assert(await button('Select profile and save request…').isDisabled());
    await pinField.fill(contractPin);
    await click('Select profile and save request…');
    await page.getByText('contract-wallet confirm',{exact:true}).waitFor();
    assert.equal(await page.getByText('kithrail-kith wallet pair',{exact:true}).count(),0);
    await capture('contract-verifier');
    await click('Cancel request');
    await click('Confirm unpair');
    await click('Create');
    await page.getByLabel('Private chain ID').fill('1');
    await page.getByLabel('Public test wallet address').fill('0x'+'12'.repeat(20));
    assert(await button('Save pairing request…').isDisabled());
    await page.getByLabel('Private chain ID').fill(String(0x4b4954000000));
    assert(await button('Save pairing request…').isDisabled());
    await page.getByLabel('Private chain ID').fill('82778318700545');
    rewardDisconnected=true;
    await button('Reconnect').waitFor({timeout:12000});
    assert(await button('Save pairing request…').isDisabled(),'Pairing requires a current device snapshot');
    assert(await button('Stop local').isEnabled());
    rewardDisconnected=false;
    await click('Reconnect');
    await button('Reconnect').waitFor({state:'hidden'});
    assert(await button('Save pairing request…').isEnabled(),'Reconnect preserves the public pairing form');
    // The CLI committed, but the renderer lost confirmation. It must refresh
    // the real pending state and offer cancellation before the user retries.
    losePairReply=true;
    await click('Save pairing request…');
    await page.getByRole('alert').filter({hasText:'Pairing export unconfirmed'}).waitFor();
    await button('Verify response…').waitFor({timeout:3000});
    await click('Cancel request');
    await click('Confirm unpair');
    await button('Save pairing request…').waitFor();
    assert.equal((await rpc({op:'rewards',request:{action:'status'}})).state,'enabled');
    losePairReply=false;
    await page.getByLabel('Private chain ID').fill('82778318700545');
    await page.getByLabel('Public test wallet address').fill('0x'+'12'.repeat(20));
    await click('Save pairing request…');
    await button('Verify response…').waitFor();
    await capture('reward-pairing');
    await click('Cancel request');
    await click('Confirm unpair');
    await button('Save pairing request…').waitFor();
    accountProbe={state:'paired',address:'0x'+'12'.repeat(20),chain_id:82778318700545,assignments:0};
    await page.getByText('Show wallet balance and earnings',{exact:true}).click();
    const sourceField=page.getByLabel('Light client source');
    await sourceField.fill('0x'+'e'.repeat(62));
    assert(await button('Verify statement…').isDisabled());
    await sourceField.fill(sourcePin);
    await click('Verify statement…');
    await page.getByText('Undisclosed',{exact:true}).waitFor();
    await page.getByText('Historical',{exact:true}).waitFor();
    const account=page.locator('.reward-panel .account');
    const poolScope=account.getByText(/exclude project-funded pool shares.*Verify each ticket/);
    assert.deepEqual(await account.locator('.totals dt').allTextContents(),
      ['Wallet balance','Network rewards available','Network rewards claimed']);
    assert(await poolScope.isVisible(),'The ticket process stays visible without reward disclosure');
    await page.getByText('1,234.567890123456789012 KITH',{exact:true}).waitFor();
    await fit();
    await click('Update statement…');
    await page.getByText('0.000000000000000001 KITH',{exact:true}).waitFor();
    await page.getByText('Authorized agents (1)',{exact:true}).click();
    assert(await account.getByText(/Network reward totals cover all agents on this wallet/).isVisible());
    await page.getByText('3.000000000000000001 KITH earned',{exact:true}).waitFor();
    await page.getByText('Source and block details',{exact:true}).click();
    await page.getByText(sourcePin,{exact:true}).waitFor();
    const layout=async()=>{
      await fit();
      const panel=page.locator('.reward-panel .account');
      await panel.evaluate(p=>p.scrollIntoView({block:'center'}));
      const facts=await panel.evaluate(p=>{
        const position=sel=>p.querySelector(sel).getBoundingClientRect();
        const width=position('.totals').width;
        return {
          starts:position('.statement-heading').bottom<=position('.totals').top,
          hashes:[...p.querySelectorAll('.refs code')].every(e=>e.getBoundingClientRect().width>=width-1),
          fits:[...p.querySelectorAll('dd,code')].every(e=>e.scrollWidth<=e.clientWidth+1)
        };
      });
      assert.deepEqual(facts,{starts:true,hashes:true,fits:true});
    };
    await page.getByText('Account statement verified',{exact:true}).waitFor({state:'hidden'});
    const walletAmounts=await account.locator('.totals dd').allTextContents();
    const shares=account.getByRole('region',{name:'Project-funded pool shares'});
    await click('Import pool shares…');
    await shares.getByText('Signed snapshot',{exact:true}).waitFor();
    assert.deepEqual(await shares.locator('dd').allTextContents(),['0.018 KITH','0.016 KITH']);
    assert(await shares.getByText('3 selected · 1 excluded from both totals').isVisible());
    assert.deepEqual(await account.locator('.totals dd').allTextContents(),walletAmounts);
    await page.getByText('Pool statement verified',{exact:true}).waitFor({state:'hidden'});
    await layout();
    await capture('reward-statement');
    await page.setViewportSize({width:1080,height:760});
    await layout();
    await capture('reward-statement-compact');
    await page.setViewportSize({width:900,height:650});
    await layout();
    await page.setViewportSize({width:1440,height:940});
    // Loss of the status channel affects both labels immediately. A new
    // connection can restore still-current observations.
    rewardDisconnected=true;
    await button('Reconnect').waitFor({timeout:12000});
    await account.getByText('Historical',{exact:true}).waitFor();
    await shares.getByText('Historical selection',{exact:true}).waitFor();
    await account.getByText(/node has stopped reporting/).waitFor();
    rewardDisconnected=false;
    await click('Reconnect');
    await account.getByText('Read only',{exact:true}).waitFor();
    await shares.getByText('Signed snapshot',{exact:true}).waitFor();

    // Advance only the emulated webview clock. The next poll continues
    // sending both original, signed observations with stale=false.
    await page.evaluate(()=>{
      window.wallBeforeExpiry=Date.now;
      Date.now=()=>window.wallBeforeExpiry()+610000;
    });
    await account.getByText(/snapshot is over ten minutes old/).waitFor({timeout:12000});
    await shares.getByText('Historical selection',{exact:true}).waitFor();
    await page.evaluate(()=>{
      Date.now=window.wallBeforeExpiry;
      delete window.wallBeforeExpiry;
    });
    await navigate('Organization');
    await navigate('Control center');
    await account.getByText(/snapshot is over ten minutes old/).waitFor({timeout:12000});
    await shares.getByText('Historical selection',{exact:true}).waitFor();
    // Only a genuinely new observation restores its own badge.
    await click('Update statement…');
    await account.getByText('Read only',{exact:true}).waitFor();
    assert(await shares.getByText('Historical selection',{exact:true}).isVisible());
    await click('Update pool shares…');
    await shares.getByText('Historical selection',{exact:true}).waitFor();
    assert(await shares.getByText(/Refresh the proofs/).isVisible());
    await click('Clear pool view');
    await button('Import pool shares…').waitFor();
    assert.equal(poolReads,2);
    assert.equal(await shares.locator('dd').count(),0);
    assert.deepEqual(await account.locator('.totals dd').allTextContents(),walletAmounts);
    await click('Forget source');
    await button('Confirm clear').waitFor();
    // A headless owner replaced the observer for this same wallet. The
    // pending confirmation must not transfer to the new source.
    const nextSource='d'.repeat(64);
    // A fully claimed network statement says nothing about outstanding pool tickets.
    const previous=accountProbe.statement;
    accountProbe.statement={...previous,source:nextSource,height:previous.height+1,block:'e'.repeat(64),
      available_wei:'0',claimed_wei:previous.credits.earned_wei,
      credits:{...previous.credits,agents:previous.credits.agents.map(a=>({...a,available_wei:'0'}))}};
    await button('Forget source').waitFor({timeout:12000});
    assert.equal(await button('Confirm clear').count(),0);
    await account.locator('.totals').getByText('0 KITH',{exact:true}).waitFor();
    assert(await poolScope.isVisible(),'Zero network rewards must not hide the separate ticket process');
    await page.getByText('Source and block details',{exact:true}).click();
    await page.getByText(nextSource,{exact:true}).waitFor();
    await click('Forget source');
    await click('Confirm clear');
    await page.getByText('Show wallet balance and earnings',{exact:true}).waitFor();
    assert.equal(await page.getByText('Signed account statement',{exact:true}).count(),0);
    assert.equal(readCount,3);
    accountProbe=null;
    await button('Save pairing request…').waitFor();
    await click('Disable rewards');
    await button('Enable KITH rewards').waitFor();
    await page.getByLabel('Limit daily electricity').check();
    await page.getByLabel('Maximum wall power (W)').fill('241');
    await page.getByLabel('Daily allowance (Wh)').fill('1');
    assert(await button('Save device budgets').isDisabled());
    await page.getByLabel('Daily allowance (Wh)').fill('10');
    await page.getByLabel('Limit peer synchronization').check();
    await page.getByLabel('Peer payloads per minute (MiB)').fill('64');
    await click('Save device budgets');
    await page.getByText('Reserved today',{exact:true}).waitFor();
    const budgets=(await rpc({op:'physical_limits'})).limits;
    assert.deepEqual(budgets,{power:{watts:241,daily_wh:10},peer_mib_per_minute:64});
    await page.getByLabel('Limit daily electricity').uncheck();
    await page.getByLabel('Limit peer synchronization').uncheck();
    await click('Save device budgets');
    await page.getByText('Reserved today',{exact:true}).waitFor({state:'hidden'});
    assert.deepEqual((await rpc({op:'physical_limits'})).limits,{power:null,peer_mib_per_minute:null});
    await page.reload();
    console.log('Reward consent, chain check, pairing challenge, cancellation, balance rendering and opt-out passed.');
  }else{
    await click('No, continue without rewards');
  }
  await heading('Organization');
  assert.equal((await rpc({op:'rewards',request:{action:'status'}})).state,'disabled');
  if(process.env.KITHRAIL_TEST_REWARDS==='1'){
    await overview.check({page,navigate,click,capture,fit,rpc,heading});
    const machine=await rpc({op:'machine'});
    assert.equal(machine.name.split(' ').length,4);
    assert(!JSON.stringify(machine).includes('_seal'));
    await navigate('Resources');
    await page.getByText('How to reconnect peers',{exact:true}).click();
    await page.getByText('kithraild shutdown',{exact:true}).waitFor();
    await page.getByText('kithraild serve',{exact:true}).waitFor();
    await page.getByLabel('Device identity',{exact:true}).getByText(machine.name,{exact:true}).waitFor();
    await page.getByText('Hardware privacy',{exact:true}).click();
    await button('Track storage changes').waitFor();
    await navigate('Organization');
  }
  if(checkRestart)assert.equal(restartCount,1);
  if(moveProbe){
    await click('Review installation change');
    await dialog().getByText(movement.to,{exact:true}).waitFor();
    assert(await button('Verify and switch').isDisabled());
    await dialog().getByLabel('I trust this installation on this computer').check();
    await capture('relocation');
    await save('Verify and switch');
    await button('Review installation change').waitFor({state:'hidden'});
    assert(!needsMove);
  }
  await page.waitForFunction(()=>document.querySelectorAll('canvas').length===3&&[...document.querySelectorAll('canvas')].every(c=>c.getContext('2d').getImageData(12,12,1,1).data[3]===255));
  if(providers)await providers.check({page,dialog,button,click,save,heading,navigate,capture,fit});
  else if(discovery)await discovery.check({page,dialog,button,click,save,heading,navigate,capture,fit,field});
  else if(farming)await farming.check({page,dialog,button,click,save,navigate,capture,fit});
  else if(pickup)await pickup.check({page,dialog,button,click,save,navigate,capture,fit});
  else if(supervision)await supervision.check({page,dialog,button,click,save,navigate,capture,fit});
  else if(workforce)await workforce.check({page,dialog,click,save,heading,navigate,fit});
  else if(fleet)await fleet.check({page,heading,navigate,fit});
  else if(process.env.KITHRAIL_TEST_CONTROL==='1')await projectControls();
  else if(process.env.KITHRAIL_TEST_GOALS==='1')await persistentGoals();
  else if(process.env.KITHRAIL_TEST_RECAP==='1')await projectRecap();
  else if(process.env.KITHRAIL_TEST_CONNECT==='1')await connectProjects();
  else if(process.env.KITHRAIL_TEST_FOCUS==='1')await projectFocus();
  else if(ollama)await ollamaImport();
  else if(process.env.KITHRAIL_TEST_SCHEDULER_SOURCE)await schedulerProject(process.env.KITHRAIL_TEST_SCHEDULER_SOURCE);
  else if(process.env.KITHRAIL_TEST_SELF_SOURCE)await selfProject(process.env.KITHRAIL_TEST_SELF_SOURCE);
  else if(live)await liveSample();
  else await dashboard(device);
  assert.deepEqual(errors,[]);
  // Requires the installed private guest helper and image. No model,
  // publisher, membership changes on a live project or external API.
  async function projectControls(){
    await click('Create project');
    await dialog().getByText('Try the coding example',{exact:true}).click();
    await save('Create example');
    await page.getByText('Boarding rule exercise',{exact:true}).waitFor();
    const project=(await rpc({op:'status'})).projects.find(p=>p.name==='Valley Express').id;
    const state=()=>rpc({op:'status',project});
    const before=await state();
    assert(!before.contribution.enabled&&!before.bindings.length&&before.referenced_files>0);
    await rpc({op:'setup_environment',project,approved_spec:before.spec_hash,validation:false,replicated:true});
    await navigate('Control center');
    await click('Verify local files');
    await page.getByText(/Local check passed/).waitFor();
    assert((await state()).integrity.bytes>0);
    await click('Preview access and limits');
    await button('Offer for 60 min').waitFor();
    await page.getByLabel('Minutes',{exact:true}).fill('15');
    assert.equal(await button('Offer for 60 min').count(),0);
    await click('Preview access and limits');
    await button('Offer for 15 min').waitFor();
    await fit();
    await capture('offer');
    await click('Offer for 15 min');
    await button('End offer now').waitFor();
    const offered=await state();
    assert(offered.volunteer.active&&!offered.contribution.enabled);
    assert.deepEqual(offered.volunteer.scope.request,{project,cores:1,minutes:15,review:false});
    await click('End offer now');
    await button('End offer now').waitFor({state:'hidden'});
    const closed=await state();
    assert(!closed.volunteer.active&&!closed.contribution.enabled&&!closed.jobs.length);
    assert.equal(closed.volunteer.summary.checks,0);
    await click('Pause project');
    await button('Resume project').waitFor();
    await page.getByText('Resume this project before offering compute.').waitFor();
    await page.getByText(/Review independence · Agent level/).click();
    await page.getByLabel('Require independent operators').check();
    assert(await button('Preview policy change').isDisabled());
    await page.getByRole('combobox',{name:/Operator for/}).selectOption('1');
    await click('Preview policy change');
    await button('Sign policy and rotate keys').waitFor();
    await page.getByText(/This roster cannot complete routine work yet/).waitFor();
    const exclude=page.getByLabel(/Exclude operator 1/);
    await exclude.check();
    assert.equal(await button('Sign policy and rotate keys').count(),0);
    await exclude.uncheck();
    await fit();
    await capture('operator-policy');
    await click('Sign policy and rotate keys');
    await page.getByText(/Review independence · One seat per operator/).waitFor();
    const changed=await state();
    assert.equal(changed.view.epoch,before.view.epoch+1);
    assert(changed.policy.public_reviews.operators[changed.device.id]);
    assert(!changed.policy.allow_publish&&changed.view.paused&&!changed.contribution.enabled);
    const coverage=changed.projects.find(p=>p.id===project).coverage;
    assert(coverage.operator_reviews&&!coverage.operator_missing&&!coverage.directed.covered);
    await click('Resume project');
    await button('Pause project').waitFor();
    await button('Preview access and limits').waitFor();
    await click('Pause project');
    await button('Resume project').waitFor();
    await page.getByText(/Review independence · One seat per operator/).click();
    await exclude.check();
    await click('Preview policy change');
    await click('Sign policy and rotate keys');
    await page.getByText(/0 trusted operator groups/).waitFor({state:'hidden'});
    await click('Resume project');
    await page.getByText(/excluded this operator from checks and reviews/).waitFor();
    assert.equal(await button('Preview access and limits').count(),0);
    const restricted=await state();
    assert.equal(restricted.view.epoch,changed.view.epoch+1);
    assert(!restricted.volunteer.active&&!restricted.contribution.enabled);
    await navigate('Projects');
    await click('Set up environment');
    await dialog().getByText(/excluded this operator from checks and reviews/).waitFor();
    assert.equal(await dialog().getByLabel('Run required candidate checks on this computer').count(),0);
    await page.keyboard.press('Escape');
    await navigate('Organization');
    await page.getByText('Local team coverage',{exact:true}).click();
    await page.getByText(/Models and devices controlled by one operator/).waitFor();
    await page.getByText(/Routine changes need four operators/).first().waitFor();
    await fit();
    console.log('Verified encrypted inputs, offered a guest, stopped it and confirmed a signed exclusion blocks new offers.');
  }

  async function persistentGoals(){
    await click('Create project');
    await dialog().getByText('Try the coding example',{exact:true}).click();
    await save('Create example');
    await page.getByText('Boarding rule exercise',{exact:true}).waitFor();
    const exercise=(await rpc({op:'status'})).projects.find(p=>p.name==='Valley Express').id;
    const original=await rpc({op:'status',project:exercise});
    assert(original.sealed_example&&original.view.snapshot);
    for(const label of ['Edit spec','Project providers','Project model licenses'])
      assert.equal(await button(label).count(),0);
    await button('Create another example').waitFor();
    await navigate('Workforce');
    await click('Connect provider');
    await dialog().getByText(/keeps its original provider permissions/).waitFor();
    assert.equal(await button('Review provider permissions').count(),0);
    await click('Create another example');
    await dialog().getByText('Provider permissions · Local only',{exact:true}).click();
    await dialog().getByLabel('Codex',{exact:true}).check();
    await save('Create paused trial');
    await page.getByRole('heading',{name:'Provider trial',exact:true}).waitFor();
    const trial=(await rpc({op:'status'})).projects.find(p=>p.name==='Valley Express · Provider trial');
    const fresh=await rpc({op:'status',project:trial.id});
    assert(fresh.sealed_example&&fresh.example&&fresh.view.paused&&!fresh.jobs.length&&!fresh.bindings.length);
    assert.deepEqual(fresh.view.spec.allowed_providers,['codex','local']);
    assert.equal(Object.keys(fresh.accounts).length,0);
    assert.deepEqual((await rpc({op:'status',project:exercise})).view,original.view);

    // The goal recovery case below deliberately edits a pinned project.
    // Reuse the same check and goal without modifying either sealed example.
    const nameOfProject='Timetable study';
    const {project}=await rpc({op:'create',spec:{...original.view.spec,name:nameOfProject}});
    const read=()=>rpc({op:'status',project});
    const imported=await read();
    assert(!imported.sealed_example);
    assert.equal(imported.text_only_checks,undefined);
    await rpc({op:'objective',project,title:Object.values(original.view.objectives)[0].title,
      goal:{expected:imported.spec_hash,persistent:true,target:null}});
    await page.locator('.project-tile').filter({hasText:nameOfProject}).click();
    await page.getByRole('heading',{name:nameOfProject,level:2,exact:true}).waitFor();
    const initial=await read();
    assert(!initial.contribution.enabled && initial.bindings.length===0);
    const title='Reduce the size of the timetable and preserve the destination.';
    await navigate('Organization');
    await click('New objective');
    const persistent=dialog().getByLabel('Continue from saved drafts');
    assert(await persistent.isChecked());
    const select=dialog().getByLabel('Measure the combined result');
    await field('Desired outcome',title);
    await select.selectOption('boarding');
    const threshold=dialog().getByLabel('Target value');
    const comparison=dialog().getByLabel('Comparison');
    const submit=button('Submit objective');
    assert(await submit.isDisabled());
    for(const invalid of ['1e5','120 ms','1.1234567890']){
      await threshold.fill(invalid);
      assert(await submit.isDisabled() && await button('Submit and add another').isDisabled());
    }
    await threshold.fill('120.50');
    assert(await submit.isEnabled());
    await page.setViewportSize({width:1040,height:710});
    await fit();
    assert(await dialog().evaluate(d=>d.scrollWidth<=d.clientWidth+1));
    await capture('goal-form');
    await click('Submit and add another');
    await page.waitForFunction(()=>document.querySelector('dialog textarea')?.value==='');
    assert(await persistent.isChecked());
    assert.equal(await select.inputValue(),'');
    await field('Desired outcome','Update the information shown at every stop.');
    await persistent.uncheck();
    await save('Submit objective');
    const created=await read();
    const record=Object.values(created.view.objectives).find(o=>o.title===title);
    assert(record);
    const key=record.id;
    const sample=Object.keys(initial.view.objectives)[0];
    assert.deepEqual(initial.view.goals[sample],{persistent:true});
    assert.deepEqual(Object.keys(created.view.goals).sort(),[sample,key].sort());
    const first=created.view.goals[key];
    assert(first.persistent && first.target.recipe.length===64);
    assert.equal(first.target.value,'120.50');
    assert.equal(first.target.comparison,'at_most');
    const line=page.locator('article.objective').filter({hasText:title});
    await line.getByText('boarding ≤ 120.50').waitFor();
    await line.getByRole('button',{name:'Define tasks'}).click();
    await field('Task title','Shorten the timetable.');
    await field('Acceptance criteria','Keep the station and the route endpoints.');
    await save('Add to board');
    await heading('Task board');
    await page.getByLabel('Filter by objective').selectOption(key);
    await page.getByText('boarding ≤ 120.50').first().waitFor();
    const report=page.getByRole('region',{name:'Objective outcome'});
    await report.getByRole('button',{name:'Check outcome'}).click();
    await report.getByText('In progress',{exact:true}).waitFor();
    await report.getByText('Deployment is unobserved.').waitFor();
    await report.getByText('Full task history').waitFor();
    await report.getByRole('button',{name:'Refresh evidence'}).click();
    await report.getByRole('button',{name:'Refresh evidence'}).waitFor();
    const boundary=await report.boundingBox();
    const caption=await page.locator('.goal-line .goal-caption').boundingBox();
    assert(caption.y>=boundary.y+boundary.height,'Goal label overlaps the outcome report');
    await report.scrollIntoViewIfNeeded();
    await capture('outcome');
    const result={candidate:'7'.repeat(64),authors:['8'.repeat(64)],status:'verified_proposal',
      gate:'approved',current:true,verified:true,missing:0,checks:[],total_checks:0,findings:[],
      validator:'a'.repeat(64),policy_epoch:4,review_basis:'operators',risk:'routine',
      reviews:[
        {reviewer:'b'.repeat(64),family:'Fixture <family>',weight:1001,approve:true,blocking:false,reason:'The destination remains in the output.'},
        {reviewer:'c'.repeat(64),family:'Fixture',weight:999,approve:true,blocking:false,reason:'The final route preserves the stop order.'},
        {reviewer:'d'.repeat(64),family:'Fixture',weight:1000,approve:false,blocking:false,reason:'The long route labels are harder to read.'}
      ],receipts:[],adopted:[]};
    deliveryProbe={key,result};
    const refresh=()=>report.getByRole('button',{name:'Refresh evidence'}).click();
    await refresh();
    await report.getByText(/No integration has been recorded/).waitFor();
    await report.getByText('Review and delivery',{exact:true}).click();
    await report.getByText('Separate operators required · Policy 4 · Routine risk').waitFor();
    await report.getByText(/Validation device · aaaaaaaa/).waitFor();
    await report.getByText('Fixture <family> · Review weight 1.001×').waitFor();
    await report.getByText('Fixture · Review weight 0.999×').waitFor();
    await report.getByText('Approval weight 2.000 of 3.000').waitFor();
    await report.getByText(/two thirds of the weight \(2\.000\)/).waitFor();
    assert.equal(await report.getByText(/fell short by/).count(),0);
    assert.equal(await report.locator('family').count(),0);
    await report.getByText('The final route preserves the stop order.').waitFor();
    assert.equal(await report.getByText(/Merged PR/).count(),0);
    const base='1'.repeat(40),head='2'.repeat(40),merge='3'.repeat(40);
    result.gate='published';
    result.status='accepted_document';
    await refresh();
    const deliveryBadge=report.locator('.result .badge');
    await deliveryBadge.filter({hasText:'Accepted'}).waitFor();
    assert.equal(await report.getByText('Published',{exact:true}).count(),0);
    assert.equal(await report.getByText(/Current publication settings/).count(),0);
    result.status='integrated';
    result.receipts=[{repo:'timetable',pr:26,base,head,merge}];
    await refresh();
    await report.getByText('timetable · Merged PR #26').waitFor();
    assert.equal(await deliveryBadge.innerText(),'Published');
    for(const [role,id] of [['Base',base],['Reviewed',head],['Merge',merge]]){
      const copy=report.getByRole('button',{name:`Copy timetable ${role} ${id}`,exact:true});
      assert.equal(await copy.getAttribute('title'),id);
    }
    assert.equal(await report.getByText(/No integration has been recorded/).count(),0);
    await report.getByText(/Current publication settings · Proposals only/).waitFor();
    await report.getByText('Deployment is unobserved.').waitFor();
    await fit();
    if(output){
      await page.locator('.toast').waitFor({state:'hidden'});
      await report.getByText('timetable · Merged PR #26').scrollIntoViewIfNeeded();
      await capture('outcome-delivery');
    }
    result.receipts=[];
    result.gate='adopted';
    result.review_basis='agents';
    result.adopted=[{repo:'timetable',base,commit:head,tree:merge}];
    await refresh();
    await report.getByText('timetable · Accepted local commit').waitFor();
    await report.getByText(/Agent-level review/).waitFor();
    assert.equal(await report.getByText(/Merged PR/).count(),0);
    // A different candidate is one point short. All three votes previously
    // appeared as 1.00 even though their recorded weights differ.
    const close={...result,candidate:'6'.repeat(64),gate:'rejected',status:'rejected',verified:false,adopted:[],
      reviews:result.reviews.map((vote,i)=>i===0?{...vote,weight:1000}:vote)};
    deliveryProbe={key,result:close};
    await refresh();
    await report.getByText(/Rejected · 66666666/).waitFor();
    await report.getByText('Review and delivery',{exact:true}).click();
    await report.getByText('Approval weight 1.999 of 2.999').waitFor();
    await report.getByText(/two thirds of the weight \(2\.000\)/).waitFor();
    await report.getByText('Approval weight fell short by 0.001.').waitFor();
    await report.getByText(/2 of 3 reviewers approved/).waitFor();
    assert.equal(await report.getByText(/Accepted local commit/).count(),0);
    await fit();
    if(output){
      await report.getByRole('group',{name:'Routine review totals'}).scrollIntoViewIfNeeded();
      await capture('outcome-close-vote');
    }
    close.reviews[2]={...close.reviews[2],blocking:true};
    await refresh();
    await report.getByText('A blocking finding prevents approval.').waitFor();
    assert.equal(await report.getByText(/fell short by/).count(),0);
    close.risk='high';
    await refresh();
    await report.getByText(/High risk/).waitFor();
    await report.getByText(/Requires unanimous approval/).waitFor();
    assert.equal(await report.getByRole('group',{name:'Routine review totals'}).count(),0);
    deliveryProbe={key,result:{...close,risk:'routine',gate:'review',status:'pending',reviews:close.reviews.slice(0,1)}};
    await refresh();
    await report.getByText(/· One approval$/).waitFor();
    await report.getByText(/two thirds of the final weight/).waitFor();
    assert.equal(await report.getByText(/fell short by/).count(),0);
    deliveryProbe=null;
    await report.getByRole('button',{name:'Close report'}).click();
    await page.locator('button.task-card').filter({hasText:'Shorten the timetable.'}).click();
    await dialog().getByText(/On the final combined change only/).waitFor();
    await page.keyboard.press('Escape');
    await dialog().waitFor({state:'hidden'});
    await capture('goal-board');
    goalProbe={project,key,runs:[
      {check:'boarding',proof:'1'.repeat(64),passed:true,available:true,reviewer:null},
      {check:'boarding',proof:'2'.repeat(64),passed:false,available:true,reviewer:'a'.repeat(64)},
      {check:'boarding',proof:'3'.repeat(64),passed:true,available:false,reviewer:'b'.repeat(64)}
    ]};
    await page.getByText('3 recorded runs').waitFor();
    const runs=page.locator('.goal-line .runs');
    assert(await runs.getByRole('button',{name:/bbbbbbbb.*Waiting for evidence/}).isDisabled());
    for(const [buttonName,reading] of [[/aaaaaaaa.*Failed/,'150'],['Validation','119']]){
      await runs.getByRole('button',{name:buttonName}).click();
      await dialog().getByText('boarding must print one number, at most 120.50').waitFor();
      await dialog().getByText(reading,{exact:true}).waitFor();
      await dialog().getByText(reading==='150'?'Failed · exit 0':'Passed · exit 0').waitFor();
      await page.keyboard.press('Escape');
      await dialog().waitFor({state:'hidden'});
    }
    goalProbe=null;
    await runs.waitFor({state:'detached'});
    await click('Revise goal');
    assert.equal(await threshold.inputValue(),'120.50');
    await comparison.selectOption('at_least');
    await threshold.fill('-0.25');
    await save('Save revision');
    const revised=await read();
    assert.equal(revised.view.objectives[key].revision,2);
    assert.equal(revised.view.goals[key].target.comparison,'at_least');
    assert.equal(revised.view.goals[key].target.value,'-0.25');
    assert(Object.values(revised.states).includes('superseded'));
    await navigate('Organization');
    await line.getByText('boarding ≥ -0.25').waitFor();
    await line.getByRole('button',{name:'Revise'}).click();
    await select.selectOption('');
    await persistent.uncheck();
    await save('Save revision');
    const removed=await read();
    assert(!removed.view.goals?.[key] && !removed.goal_status[key]);
    assert(!removed.contribution.enabled && removed.jobs.length===0);
    await navigate('Task board');
    await page.getByLabel('Filter by objective').selectOption(key);
    await click('Revise objective');
    assert(!await persistent.isChecked());
    await persistent.check();
    await save('Save revision');
    const restored=await read();
    assert.equal(restored.view.objectives[key].revision,4);
    assert.deepEqual(restored.view.goals[key],{persistent:true});
    await rpc({op:'plan',project,objective:key,revision:4,tasks:Array.from({length:9},(_,i)=>({
      key:'stop'+i,title:'Check timetable for station '+i,domain:'code',criteria:['Preserve the destination.'],
      depends:i===1?['stop0']:i===2?['stop1']:[]
    }))});
    await page.getByLabel('Filter by objective').selectOption(key);
    await report.getByRole('button',{name:'Check outcome'}).click();
    await report.getByText(/Tasks 1–8 of 9/).waitFor();
    await report.getByRole('button',{name:'Next tasks'}).click();
    await report.getByText(/Task 9 of 9/).waitFor();
    await report.getByRole('button',{name:'First page'}).click();
    await report.getByText(/Tasks 1–8 of 9/).waitFor();
    await rpc({op:'objective',project,title:'Check the arrival headings.'});
    await report.getByRole('button',{name:'Next tasks'}).click();
    await report.getByRole('alert').filter({hasText:'The project changed between pages'}).waitFor();
    assert.equal(await report.getByText(/Task 9 of 9/).count(),0);
    // Viewing an older objective must select that revision's outcome and
    // exclude both other tasks and newer requests that still need a plan.
    await navigate('Organization');
    await page.locator('article.objective').filter({hasText:'Check the arrival headings.'}).waitFor();
    await line.getByRole('button',{name:'View tasks',exact:true}).click();
    await heading('Task board');
    assert.equal(await page.getByLabel('Filter by objective').inputValue(),key);
    await report.getByText(title,{exact:true}).waitFor();
    assert.equal(await page.locator('button.task-card').count(),9);
    assert.equal(await page.locator('.banner').filter({hasText:'Check the arrival headings.'}).count(),0);
    await report.getByRole('button',{name:'Check outcome'}).click();
    await report.getByText(/Tasks 1–8 of 9/).waitFor();
    assert.equal(await report.getByRole('alert').count(),0);
    const station=i=>page.locator('button.task-card').filter({hasText:'Check timetable for station '+i});
    await station(0).click();
    await dialog().getByRole('button',{name:'Cancel task',exact:true}).click();
    await dialog().getByText(/2 dependent tasks will be blocked/).waitFor();
    await save('Confirm cancellation');
    await station(2).getByText(/Prerequisite cancelled/).waitFor();
    await station(3).getByText('Ready',{exact:true}).waitFor();
    await report.getByRole('button',{name:'Refresh evidence'}).click();
    await report.getByText('Incomplete',{exact:true}).waitFor();
    const impact=report.getByText(/^Entire revision/);
    assert.equal(await impact.innerText(),'Entire revision · 1 cancelled · 2 blocked by cancellation · 6 other unfinished');
    await report.getByRole('button',{name:'Next tasks'}).click();
    await report.getByText(/Task 9 of 9/).waitFor();
    assert.equal(await impact.innerText(),'Entire revision · 1 cancelled · 2 blocked by cancellation · 6 other unfinished');
    await station(2).click();
    await dialog().getByText(/A prerequisite was cancelled/).waitFor();
    await dialog().getByRole('button',{name:'Revise objective',exact:true}).click();
    await dialog().getByLabel('Desired outcome').waitFor();
    await page.keyboard.press('Escape');
    await dialog().waitFor({state:'hidden'});
    await page.getByLabel('Filter by objective').selectOption('');
    const oversized=Array.from({length:129},(_,i)=>'Add a route to stop '+i).join('\n');
    const {objective}=await rpc({op:'objective',project,title:oversized});
    const held=page.locator('.banner').filter({hasText:'at most 128 tasks'});
    await held.getByRole('button',{name:'Revise request'}).click();
    await dialog().getByText(/at most 128 tasks/).waitFor();
    assert.equal(await dialog().getByLabel('Desired outcome').inputValue(),oversized);
    await field('Desired outcome','Add a route to stop 1');
    await save('Save revision');
    await held.waitFor({state:'detached'});
    const recovered=await read();
    assert.equal(recovered.view.objectives[objective].revision,2);
    assert(!recovered.goal_status[objective]?.problem && !recovered.jobs.length);

    // Removing the final repository keeps the signed goal on its original
    // revision. Only an explicit, current confirmation can remove it.
    const measuredTitle='Document the next timetable and check the boarding count.';
    const {objective:measured}=await rpc({op:'objective',project,title:measuredTitle,
      goal:{expected:recovered.spec_hash,persistent:true,target:{check:'boarding',comparison:'at_most',value:'95'}}});
    const {version,name,vision,allowed_providers,allowed_model_licenses}=recovered.view.spec;
    const documents={version,name,vision,allowed_providers,allowed_model_licenses};
    await rpc({op:'update_project',project,expected:recovered.spec_hash,spec:documents});
    const detached=await read();
    assert.equal(detached.view.spec.repos.length,0);
    assert(detached.goal_status[measured].problem && detached.goal_status[key].problem);
    const revise=page.locator('.banner').filter({hasText:measuredTitle}).getByRole('button',{name:'Revise request'});
    const remove=dialog().getByRole('checkbox',{name:'Remove the repository goal for this revision'});
    const confirm=dialog().getByRole('button',{name:'Save revision'});
    await revise.click();
    await dialog().getByText('boarding ≤ 95',{exact:true}).waitFor();
    assert.equal(await dialog().getByLabel('Desired outcome').inputValue(),measuredTitle);
    assert(!await remove.isChecked() && await confirm.isDisabled());
    await remove.check();
    assert(await confirm.isEnabled());
    await rpc({op:'update_project',project,expected:detached.spec_hash,spec:{...documents,vision:'A guide to each stop.'}});
    await dialog().getByRole('alert').filter({hasText:'Project inputs changed'}).waitFor();
    assert(await confirm.isDisabled());
    await save('Cancel');
    const unchanged=await read();
    assert.equal(unchanged.view.objectives[measured].revision,1);
    assert.deepEqual(unchanged.view.goals[measured],detached.view.goals[measured]);
    await revise.click();
    assert(!await remove.isChecked() && await confirm.isDisabled());
    await remove.check();
    await save('Save revision');
    const cleared=await read();
    assert.equal(cleared.view.objectives[measured].revision,2);
    assert.equal(cleared.view.objectives[measured].title,measuredTitle);
    assert(!cleared.view.goals?.[measured] && !cleared.goal_status[measured]);
    assert.deepEqual(cleared.view.goals[key],{persistent:true});
    await page.getByLabel('Filter by objective').selectOption(key);
    await click('Revise goal');
    await dialog().getByText('Continuation from saved drafts will stop.').waitFor();
    assert(!await remove.isChecked() && await confirm.isDisabled());
    await remove.check();
    await save('Save revision');
    const documented=await read();
    assert.equal(documented.view.objectives[key].revision,5);
    assert.equal(documented.view.objectives[key].title,title);
    assert(!documented.view.goals?.[key] && !documented.goal_status[key]);
    assert(!documented.contribution.enabled && !documented.jobs.length);

    // Keep the development presets' text verifier, including under a new
    // name. A separate one-number check can still use the name "workspace".
    for(const preset of ['kithrail_development','kithrail_runtime']){
      const spec=await rpc({op:'local_template',preset});
      spec.repos[0].revision='a'.repeat(40);
      const mixed=preset==='kithrail_runtime';
      if(mixed){
        spec.checks[0].name='verify';
        spec.checks.push({...spec.checks[0],name:'workspace',argv:['python3','-B','-c','print(12)']});
      }
      const {project}=await rpc({op:'create',spec});
      const state=await rpc({op:'status',project});
      const check=spec.checks[0].name;
      assert.deepEqual(state.text_only_checks,[check]);
      await assert.rejects(rpc({op:'objective',project,title:'Count priority decisions.',
        goal:{expected:state.spec_hash,persistent:true,target:{check,comparison:'at_most',value:'12'}}}),
        /workspace check reports text/);
      await navigate('Projects');
      await page.locator('.project-tile').filter({hasText:spec.name}).click();
      await page.getByRole('heading',{name:spec.name,level:2,exact:true}).waitFor();
      await navigate('Organization');
      await click('New objective');
      await dialog().getByText(/workspace check reports text/).waitFor();
      assert(await persistent.isChecked());
      await field('Desired outcome','Preserve scheduler priority.');
      if(mixed){
        assert.deepEqual(await select.locator('option').evaluateAll(rows=>rows.map(o=>o.value)),['','workspace']);
        await select.selectOption('workspace');
        await threshold.fill('12');
      }else{
        assert.equal(await select.count(),0);
      }
      await save('Submit objective');
      const after=await rpc({op:'status',project});
      assert.equal(Object.keys(after.view.objectives).length,1);
      const [saved]=Object.values(after.view.goals);
      assert(saved.persistent);
      assert.equal(saved.target?.check,mixed?'workspace':undefined);
      assert(!after.contribution.enabled && !after.jobs.length);
    }
    console.log('PASS persistent objectives, task board, signed numeric thresholds, clean opt-out and revisions');
  }
  async function connectProjects(){
    const makeRepo=async(name,paths)=>{
      const dir=join(root,name);
      await mkdir(dir);
      const git=(...args)=>execFileSync('/usr/bin/git',['-c','user.name=Test','-c','user.email=test@example.invalid',
        '-c','core.hooksPath=/dev/null','-c','commit.gpgSign=false',...args],{cwd:dir,
        env:{PATH:'/usr/bin:/bin',HOME:root,GIT_CONFIG_NOSYSTEM:'1'},encoding:'utf8'}).trim();
      git('init','-q','-b','main');
      git('remote','add','origin','https://fixture.invalid/hidden-owner/'+name+'.git');
      for(const path of paths) {
        const dest=join(dir,path);
        await mkdir(resolve(dest,'..'),{recursive:true});
        await writeFile(dest,path+'\n');
      }
      git('add','.');
      git('commit','-qm','Working baseline');
      await writeFile(join(dir,paths[0]),'This edit must stay outside the project.\n');
      return {dir,git};
    };
    const shared=await makeRepo('studio',[
      'src/items.txt','viewer/project.godot','viewer/rust/export/src/lib.rs','viewer/rust/studio/src/pack_task.rs',
      'viewer/rust/studio/src/terrain_pack.rs']);
    const game=await makeRepo('game',[
      'project.godot','rust/shared/src/lib.rs','assets/shared/logo.svg','shared-export.json','Tools/verify_shared_export.sh']);
    const app=await makeRepo('timetable',[
      'Cargo.toml','Cargo.lock','crates/core/src/lib.rs','crates/scheduler/Cargo.toml','crates/scheduler/src/priority.rs',
      'crates/scheduler/src/focus.rs','crates/scheduler/src/lib.rs','crates/scheduler/src/tests/history.rs',
      'crates/avatar/Cargo.toml','crates/avatar/src/lib.rs','crates/project/Cargo.toml','crates/project/src/context.rs',
      'crates/project/src/self_project/check.py','crates/project/tests/snapshot.rs','crates/project/tests/props.rs',
      'crates/project/src/symbols.rs','crates/project/src/targets.rs','crates/project/src/window.rs','crates/protocol/src/lib.rs',
      'crates/windows/Cargo.toml','crates/windows/src/lib.rs',
      'crates/providers/src/threads.rs','examples/base.txt','scripts/check_threads.rs']);
    const checkWidth=async()=>assert(await dialog().locator('.modal-body').evaluate(el=>el.scrollWidth<=el.clientWidth+1));
    const down=()=>dialog().locator('.modal-body').evaluate(el=>el.scrollTo(0,el.scrollHeight));
    await click('Create project');
    await click('Import ProjectSpec');
    await click('Load game pilot');
    await click('Compare exports');
    await field('Project name','Export comparison');
    await field('game.shared checkout',shared.dir);
    await field('game.godot checkout',game.dir);
    assert(await button('Connect project').isDisabled());
    await click('Preview commits and access');
    await dialog().getByText('Read-only checkout',{exact:true}).first().waitFor();
    assert.equal((await rpc({op:'status'})).projects.length,0);
    assert.equal(await dialog().getByText('Read-only checkout',{exact:true}).count(),2);
    await down();
    await checkWidth();
    await capture('connect-game');
    await field('Project name','Incoming exports');
    assert(await button('Connect project').isDisabled());
    await field('Project name','Export comparison');
    game.git('commit','-qm','Move this branch during review','--allow-empty');
    await click('Connect project');
    await dialog().getByText(/commits or project access changed/).waitFor();
    assert.equal((await rpc({op:'status'})).projects.length,0);
    await click('Refresh preview');
    await dialog().getByText(game.git('rev-parse','HEAD').slice(0,8),{exact:true}).waitFor();
    await save('Connect project');
    await heading('Projects');
    let state=await rpc({op:'status'});
    const spec=state.view.spec;
    assert.equal(spec.name,'Export comparison');
    assert.deepEqual(spec.allowed_providers,['local']);
    assert.equal(spec.repos[0].revision,shared.git('rev-parse','HEAD'));
    assert.equal(spec.repos[1].revision,game.git('rev-parse','HEAD'));
    assert.equal(spec.toolchains.studio,spec.repos[0].revision);
    assert(spec.repos.every(r=>r.remote==='local/'+r.name && !r.writable.length));
    assert(!JSON.stringify(spec).includes(root));
    assert(state.assigned&&!state.validation&&!state.contribution.enabled&&!state.bindings.length);
    await page.getByText('Read-only source access',{exact:true}).waitFor();
    await page.getByText(/open Edit spec and approve specific writable paths/).waitFor();
    await button('Set up environment').waitFor();
    await click('Setup guide');
    await dialog().getByText(/Read-only source access/).waitFor();
    assert.equal(await dialog().getByText(/reviewed patch|Arrange candidate validation|Define an outcome/).count(),0);
    await dialog().getByText('Discuss findings',{exact:true}).click();
    await heading('Communications');
    await navigate('Organization');
    await click('New objective');
    await dialog().getByText(/These sources are read-only/).waitFor();
    await click('Close');
    await navigate('Projects');
    assert.equal(Object.keys((await rpc({op:'status'})).view.objectives).length,0);
    await page.setViewportSize({width:900,height:650});
    await click('Create project');
    await click('Import ProjectSpec');
    await click('Kithrail source');
    await click('Improve scheduling');
    await click('Choose kithrail checkout');
    await click('Preview commits and access');
    await dialog().getByText(/2 editable now/).waitFor();
    await dialog().getByText('Provider permissions · Local only',{exact:true}).click();
    for(const name of ['Claude','Codex','Cursor'])
      await dialog().getByRole('checkbox',{name,exact:true}).check();
    assert(await button('Connect project').isDisabled());
    await click('Preview commits and access');
    await dialog().getByText('Allowed providers · claude, codex, cursor, local',{exact:true}).waitFor();
    await down();
    await checkWidth();
    await capture('connect-self');
    await save('Connect project');
    const self=(await rpc({op:'status'})).projects.find(p=>p.name==='Kithrail scheduling');
    assert(self);
    state=await rpc({op:'status',project:self.id});
    assert.equal(state.view.spec.repos[0].revision,app.git('rev-parse','HEAD'));
    assert.deepEqual(state.view.spec.repos[0].writable,['crates/scheduler/src/priority.rs','crates/scheduler/src/focus.rs','crates/scheduler/tests']);
    assert(state.assigned && !state.validation && !state.jobs.length && !state.bindings.length);
    assert.equal(await readFile(join(app.dir,'Cargo.toml'),'utf8'),'This edit must stay outside the project.\n');
    assert.deepEqual(state.view.spec.allowed_providers,['claude','codex','cursor','local']);
    assert.equal(state.view.spec.publish,false);
    assert.equal(Object.keys(state.accounts).length,0);
    await button('Choose models').waitFor();
    assert.equal(await page.getByText('Read-only source access',{exact:true}).count(),0);
    await click('Setup guide');
    await dialog().getByText('Define an outcome',{exact:true}).waitFor();
    await dialog().getByText('Connect models',{exact:true}).click();
    await heading('Workforce');
    await button('Connect provider').waitFor();
    await page.getByRole('button',{name:/^(Find models for my team|Set up local model)$/}).waitFor();
    await navigate('Projects');
    await click('Project providers');
    assert(await button('Save provider permissions').isDisabled());
    await dialog().getByRole('checkbox',{name:'Cursor',exact:true}).uncheck();
    await checkWidth();
    await save('Save provider permissions');
    const after=await rpc({op:'status',project:self.id});
    assert.deepEqual(after.view.spec,{...state.view.spec,allowed_providers:['claude','codex','local']});
    assert(!after.enrolled&&!after.validation&&!after.jobs.length&&!after.bindings.length);
    assert.equal(Object.keys(after.accounts).length,0);
    await click('Create project');
    await click('Import ProjectSpec');
    await click('Kithrail source');
    await click('Develop runtime');
    await dialog().getByText(/tests the runtime together with the fleet, scheduler/).waitFor();
    await click('Develop Kithrail');
    await dialog().getByText(/six Rust crates/).waitFor();
    await click('Choose kithrail checkout');
    await click('Preview commits and access');
    await dialog().getByText(/Allowed providers · local/).waitFor();
    await checkWidth();
    await save('Connect project');
    const dev=(await rpc({op:'status'})).projects.find(p=>p.name==='Kithrail development');
    assert(dev);
    const current=()=>rpc({op:'status',project:dev.id});
    const project=await current();
    assert.deepEqual(project.view.spec.cargo_roots['kithrail/Cargo.lock'],['kithrail-scheduler','kithrail-project','kithrail-avatar']);
    assert(!project.intake.active&&!project.contribution.enabled&&!project.view.spec.publish);
    await click('Choose sources');
    const panel=page.locator('section.continuous');
    const source=panel.getByLabel('Public GitHub issues');
    assert.equal(await source.inputValue(),'');
    const extra=panel.getByLabel('Queue optional improvements after acceptance');
    assert(await extra.isChecked());
    await extra.uncheck();
    assert(await button('Preview sources').isDisabled());
    await source.selectOption('kithrail');
    const who=panel.getByLabel('Admit open issues from');
    assert.equal(await who.inputValue(),'labelled');
    await who.selectOption('open');
    await panel.getByText(/Any GitHub user/).waitFor();
    await who.selectOption('labelled');
    await source.selectOption('');
    await extra.check();
    await click('Preview sources');
    await button('Enable continuous work').waitFor();
    const cap=panel.getByLabel('Open objectives per source');
    await cap.fill('9');
    assert(!await button('Enable continuous work').count());
    assert(await button('Preview sources').isDisabled());
    await cap.fill('2');
    await click('Preview sources');
    await button('Enable continuous work').waitFor();
    await fit();
    await capture('continuous-work');
    await click('Enable continuous work');
    await panel.getByText('Review follow-ups',{exact:true}).waitFor();
    assert(await button('Check now').isDisabled());
    const active=await current();
    assert(active.intake.active&&active.intake.revision&&active.intake.hold.includes('paused'));
    assert(active.intake.settings.follow_ups&&!active.intake.settings.issues);
    assert.equal(active.intake.settings.limit,2);
    assert.deepEqual(active.view.spec,project.view.spec);
    assert(!active.contribution.enabled&&!active.jobs.length&&!active.bindings.length);
    await click('Edit spec');
    await dialog().getByText(/Continuous work will stop/).waitFor();
    assert(await button('Save spec').isDisabled());
    await field('ProjectSpec JSON',JSON.stringify(active.view.spec));
    assert(await button('Save spec').isDisabled());
    await save('Cancel');
    assert.deepEqual(await rpc({op:'update_project',project:dev.id,expected:active.spec_hash,
      spec:active.view.spec}),{ok:true});
    const repeated=await current();
    assert.equal(repeated.spec_hash,active.spec_hash);
    assert.equal(repeated.intake.revision,active.intake.revision);
    assert.equal(repeated.enrolled,true);
    for(const label of ['Project providers','Project model licenses']){
      await click(label);
      await dialog().getByText(/Continuous work will stop/).waitFor();
      await save('Cancel');
    }
    assert.equal((await current()).intake.revision,active.intake.revision);
    await click('Stop intake');
    await button('Choose sources').waitFor();
    const off=await current();
    assert(!off.intake.active&&!off.intake.hold&&!off.intake.settings);
    assert.notEqual(off.intake.revision,active.intake.revision);
    await publication.check(dev.id,{page,button,click,fit,capture});
    await click('Create project');
    await dialog().getByText('Try the coding example',{exact:true}).click();
    await button('Create example').waitFor();
    await dialog().getByText('Provider permissions · Local only',{exact:true}).click();
    for(const label of ['Codex','Claude','Cursor']){
      await dialog().getByLabel(label,{exact:true}).check();
    }
    await dialog().getByText(/Provider trial · Starts paused/).waitFor();
    await save('Create paused trial');
    await page.getByRole('heading',{name:'Provider trial',exact:true}).waitFor();
    const trial=(await rpc({op:'status'})).projects.find(p=>p.name==='Valley Express · Provider trial');
    assert(trial?.paused);
    const read=()=>rpc({op:'status',project:trial.id});
    const fresh=await read();
    assert(fresh.example&&fresh.enrolled&&fresh.replicated_input&&!fresh.validation);
    assert(!fresh.bindings.length&&!fresh.jobs.length&&!fresh.view.spec.publish);
    assert.deepEqual(fresh.view.spec.allowed_providers,['claude','codex','cursor','local']);
    assert.equal(Object.keys(fresh.accounts).length,0);
    await page.getByText(/two reviewers independent of the author/).waitFor();
    await fit();
    await capture('provider-trial');
    const initialSettings=await rpc({op:'settings'});
    // Start the guide's read-only installation inventory before trapping
    // actions. Disabled controls must never resume work or ask for grants.
    await click('Check trial setup');
    const baselineStep=dialog().getByRole('button',{name:/Test the pinned inputs/});
    await baselineStep.waitFor();
    assert(await baselineStep.isDisabled());
    await baselineStep.getByText(/This project is paused.*Background contributions are off/).waitFor();
    await page.evaluate(()=>{window.trialProbe=[];});
    await baselineStep.evaluate(node=>node.click());
    assert(await baselineStep.isVisible());
    await save('Close');
    const runBaseline=button('Run baseline checks');
    assert(await runBaseline.isDisabled());
    await page.getByText(/This project is paused.*Background contributions are off/).waitFor();
    await page.getByText(/separate coding example.*Local only.*Leave models unassigned/).waitFor();
    assert.equal(await button('Enable contributions to test').count(),0);
    await runBaseline.evaluate(node=>node.click());
    assert.deepEqual(await page.evaluate(()=>window.trialProbe),[]);
    const afterChecks=await read();
    assert(afterChecks.view.paused&&!afterChecks.contribution.enabled&&!afterChecks.validation);
    assert(!afterChecks.baseline&&!afterChecks.jobs.length&&!afterChecks.bindings.length);
    assert.deepEqual(await rpc({op:'settings'}),initialSettings);
    const subscription=async()=>{
      await click('Assign Claude');
      await dialog().getByRole('button',{name:'Subscription',exact:true,pressed:true}).waitFor();
      await dialog().getByText('Claude Code subscription',{exact:true}).waitFor();
      assert.equal(await dialog().getByText('Claude Messages API key',{exact:true}).count(),0);
      assert.equal(await dialog().getByRole('button',{name:'Add a new API key'}).count(),0);
    };
    await subscription();
    await dialog().getByRole('button',{name:'Messages API',exact:true}).click();
    await dialog().getByRole('button',{name:'Messages API',exact:true,pressed:true}).waitFor();
    await dialog().getByText('Claude Messages API key',{exact:true}).waitFor();
    assert.equal(await dialog().getByText('Claude Code subscription',{exact:true}).count(),0);
    await save('Close');
    await subscription();
    await save('Close');
    await click('Assign Cursor');
    await dialog().getByText('Manual Cursor SDK key',{exact:true}).waitFor();
    await save('Close');
    const box=page.locator('section.trial').filter({has:page.getByRole('heading',{name:'Provider trial'})});
    const initial=fresh.projects.find(p=>p.id===trial.id).coverage;
    assert(!fresh.contribution.enabled);
    trialCoverage={project:trial.id,coverage:initial,limits:fresh.limits_hash};
    await box.getByRole('button',{name:'Review Codex',exact:true}).waitFor();
    await page.evaluate(()=>{window.trialSetup=[];});
    const checks=dialog().getByLabel('Run required candidate checks on this computer');
    const enable='Enable trial validation';
    const sendDirect=()=>checks.evaluate(node=>node.form.dispatchEvent(new Event('submit',{bubbles:true,cancelable:true})));
    await click('Set up trial validation');
    assert.equal(await button('One model').count(),0);
    assert(await checks.evaluate(node=>node.required&&!node.checked));
    assert(await button(enable).isDisabled());
    await sendDirect();
    assert.equal(await page.evaluate(()=>window.trialSetup.length),0);
    await checks.check();
    await dialog().getByText(/restart other authorized projects/).waitFor();
    await sendDirect();
    assert.equal(await page.evaluate(()=>window.trialSetup.length),0);
    await approveActivation(enable);
    assert(await button(enable).isEnabled());
    await checks.uncheck();
    assert.equal(await activation().count(),0);
    assert(await button(enable).isDisabled());
    await checks.check();
    await approveActivation(enable);
    // A changed device policy invalidates a form, including direct submission.
    trialCoverage.limits='ab'.repeat(32);
    await dialog().getByText(/project or device limits changed/).waitFor();
    assert(await button(enable).isDisabled());
    await sendDirect();
    assert.equal(await page.evaluate(()=>window.trialSetup.length),0);
    await save('Cancel');
    await click('Set up trial validation');
    await checks.check();
    await approveActivation(enable);
    await save(enable);
    // A normal environment setup can still preserve a stopped machine.
    await click('Set up environment');
    assert(!await checks.isChecked());
    assert.equal(await activation().count(),0);
    await save('Save environment');
    assert.deepEqual(await page.evaluate(()=>{
      const requests=window.trialSetup;
      delete window.trialSetup;
      return requests;
    }),[true,false].map(validation=>({op:'setup_environment',project:trial.id,validation,replicated:true,
      roots:{},expected_limits:trialCoverage.limits,approved_spec:fresh.spec_hash})));
    const one={...initial.directed,agents:2,planners:1,authors:1,reviewers:1,independent:1};
    trialCoverage={project:trial.id,coverage:{validation:true,pending:1,directed:one,general:one}};
    await box.getByText(/one more independent reviewer/).waitFor();
    await box.getByText(/1 awaiting registration/).waitFor();
    assert.equal(await box.getByText(/Local assignments cover/).count(),0);
    const two={...one,agents:3,reviewers:2,independent:2,covered:true};
    trialCoverage.coverage={validation:true,directed:two,general:one};
    await box.getByText(/cover human requests and critical work only/).waitFor();
    trialCoverage.coverage={validation:true,directed:two,general:two};
    await box.getByText(/cover a routine proposal/).waitFor();
    trialCoverage=null;
    await box.getByText(/two reviewers independent of the author/).waitFor();
    assert.deepEqual(await page.evaluate(()=>{
      const calls=window.trialProbe;
      delete window.trialProbe;
      return calls;
    }),[]);
    const still=await read();
    assert(still.view.paused&&!still.bindings.length&&!still.jobs.length);
    assert.equal(Object.keys(still.accounts).length,0);
    assert.deepEqual(still.model_usage,[]);
    assert.deepEqual(still.view,fresh.view);
    assert.deepEqual(await rpc({op:'settings'}),initialSettings);
    assert(!(await current()).view.paused);
    console.log('Created a paused four-provider example with private inputs and no account access.');
    assert.equal(await readFile(join(app.dir,'Cargo.toml'),'utf8'),'This edit must stay outside the project.\n');
    console.log('Reviewed pinned checkouts, rejected a moved branch, connected both self projects, verified continuous work consent and preserved working edits');
    await click('Create project');
    await click('Import ProjectSpec');
    await field('ProjectSpec JSON',JSON.stringify({...state.view.spec,name:'Hosted scheduling',allowed_providers:['codex']}));
    await save('Create project');
    await button('View providers').waitFor();
    assert.equal(await button('Set up local model').count(),0);
    await click('Setup guide');
    await dialog().getByText('Connect models',{exact:true}).click();
    await heading('Workforce');
    assert.equal(await page.getByRole('button',{name:/^(Find models for my team|Set up local model)$/}).count(),0);
    await click('Connect provider');
    await dialog().getByText(/approve local access before connecting a provider/).waitFor();
    assert.equal(await button('Check connection and list models').count(),0);
    await click('Review local setup');
    await dialog().getByText(/Approve the input paths and guest tools/).waitFor();
    assert(await button('One model').isDisabled());
    assert(await button('Local team').isDisabled());
    await click('Close');
    assert.deepEqual(await rpc({op:'settings'}),initialSettings);
    console.log('Verified read-only project guidance and mixed and hosted model setup without connecting an account.');
  }
  async function projectRecap(){
    const add=async name=>(await rpc({op:'create',spec:{version:1,name,vision:'Write clear notices for a local library.'}})).project;
    const one=await add('Catalog');
    const two=await add('Reading room');
    const cli=(...args)=>JSON.parse(execFileSync(binary,['--home',home,'recap',...args],{cwd:root,encoding:'utf8'}));
    const intro='Place the entrance sign beside the reading room';
    const {objective}=await rpc({op:'objective',project:two,title:intro+'\n\nPrivate source details'});
    await rpc({op:'plan',project:two,objective,revision:1,tasks:[{
      key:'entrance',title:'Check the entrance sign',domain:'design',criteria:['Direction and distance must be visible']
    }]});
    for(let i=0;i<13;i++)await rpc({op:'objective',project:one,title:'Describe how to locate shelf '+i});
    const before=cli();
    assert.equal(before.total,14);
    assert.equal(before.projects,2);
    assert.equal(cli('--after',before.next).items.length,2);
    await page.reload();
    await heading('Organization');
    await click('Catch up across projects');
    await dialog().getByText('14 changed',{exact:true}).waitFor();
    await click('Next page');
    await dialog().getByText(/13–14 of 14/).waitFor();
    await dialog().getByLabel('Project',{exact:true}).selectOption(two);
    await dialog().getByText('1 changed',{exact:true}).waitFor();
    await dialog().getByText(intro,{exact:true}).waitFor();
    assert(!(await dialog().textContent()).includes('Private source details'));
    await fit();
    await capture('recap');
    const map='Provide a plain-language entrance map.';
    const {objective:successor}=await rpc({op:'objective',project:two,title:map});
    await click('Mark this page seen');
    await dialog().getByText(/progress changed/).waitFor();
    assert.equal(cli('--project',two).changed,2);
    await click('Refresh recap');
    await dialog().getByText('2 changed',{exact:true}).waitFor();
    await click('Mark this page seen');
    await dialog().getByText('0 changed',{exact:true}).waitFor();
    assert.equal(cli().changed,13);
    await dialog().getByLabel('Include updates already seen').check();
    await dialog().getByText(intro,{exact:true}).waitFor();
    renewalProbe={project:two,predecessor:objective,successor};
    await click('Open task');
    await dialog().getByRole('heading',{name:'Task details'}).waitFor();
    await dialog().getByText('Check the entrance sign',{exact:true}).waitFor();
    await click('Close');
    await heading('Task board');
    const filter=page.getByLabel('Filter by objective');
    assert.equal(await filter.inputValue(),objective);
    // The board stays mounted when navigating back from a renewal.
    const report=page.getByRole('region',{name:'Objective outcome'});
    await filter.selectOption(successor);
    await report.getByText(map,{exact:true}).waitFor();
    await page.getByLabel('Filter tasks').fill('successor only');
    await page.getByRole('button',{name:/^After adoption of Place the entrance sign/}).click();
    await report.getByText(intro,{exact:true}).waitFor();
    assert.equal(await filter.inputValue(),objective,'Linked maintenance history must select the predecessor');
    assert.equal(await page.getByLabel('Filter tasks').inputValue(),'','A previous search must not hide the linked task');
    await page.locator('.task-card').getByText('Check the entrance sign',{exact:true}).waitFor();
    await click('Revise objective');
    assert.equal(await dialog().getByLabel('Desired outcome').inputValue(),intro+'\n\nPrivate source details');
    await click('Close');
    renewalProbe=null;
    await navigate('Organization');
    await click('Catch up across projects');
    await dialog().getByLabel('Include updates already seen').check();
    await dialog().getByLabel('Project',{exact:true}).selectOption(one);
    await dialog().getByText('13 changed',{exact:true}).waitFor();
    await dialog().getByRole('button',{name:'Open objective'}).first().click();
    await heading('Task board');
    assert.notEqual(await page.getByLabel('Filter by objective').inputValue(),objective);
    assert.equal(cli().changed,13);
    assert.equal((await rpc({op:'status',project:two})).contribution.enabled,false);
    const maintenance=(...args)=>JSON.parse(execFileSync(binary,['--home',home,'maintenance',...args],
      {cwd:root,encoding:'utf8'}));
    await navigate('Projects');
    const panel=page.getByRole('region',{name:'Idle maintenance'});
    await panel.getByText('Standard limit',{exact:true}).waitFor();
    assert.equal(maintenance('status',one).window,null);
    await panel.getByRole('button',{name:'Allow more suggestions'}).click();
    await panel.getByLabel('Extra suggestions').fill('9');
    const inspect=panel.getByRole('button',{name:'Review limits'});
    assert(await inspect.isDisabled());
    await panel.getByLabel('Extra suggestions').fill('2');
    await inspect.click();
    const approve=panel.getByRole('button',{name:'Sign these limits'});
    await approve.waitFor();
    await panel.getByLabel('Window in hours').fill('72');
    assert.equal(await approve.count(),0);
    assert.equal(maintenance('status',one).window,null);
    await inspect.click();
    await approve.waitFor();
    await capture('renewal-terms');
    alternateProbe=one;
    await approve.click();
    await panel.getByText('0 of 2 extra suggestions used',{exact:true}).waitFor();
    await panel.getByText(/different approved local model can try once/).waitFor();
    await panel.getByText('Local model status · Waiting for GPU load to settle').waitFor();
    assert.equal(await panel.getByText(/wait for new direction/).count(),0);
    inspectingProbe=true;
    await panel.getByText('Inspecting project',{exact:true}).waitFor({timeout:12000});
    assert.equal(await panel.getByText(/Waiting for GPU|can try once/).count(),0);
    inspectingProbe=false;
    alternateProbe=null;
    const active=maintenance('status',one);
    assert.deepEqual(active.window.terms,{count:2,hours:72,cooldown_hours:6});
    assert(!active.local_enabled);
    assert.equal(maintenance('status',two).window,null);
    await panel.getByRole('button',{name:'Stop extra suggestions'}).click();
    await panel.getByText('Standard limit',{exact:true}).waitFor();
    const args=[one,'--count','1','--hours','12','--cooldown-hours','2'];
    const preview=maintenance('inspect',...args);
    assert.equal(maintenance('status',one).window.terms,null);
    const signed=maintenance('enable',...args,'--approve',preview.approval);
    assert.notEqual(signed.window.revision,active.window.revision);
    assert.equal(maintenance('stop',one,'--revision',signed.window.revision).progress.phase,'disabled');
    const final=await rpc({op:'status',project:one});
    assert(!final.contribution.enabled&&!final.jobs.length&&!final.bindings.length);
    assert.equal(Object.keys(final.accounts).length,0);
    assert.equal(cli().changed,13);
    console.log('Verified owner-only extra maintenance limits and revocation across CLI and dashboard, with no automatic enrollment.');
    console.log('Verified encrypted catch-up across two projects, paging, stale acknowledgement rejection, scope and links without worker access.');
  }
  async function projectFocus(){
    const settings=await rpc({op:'settings'});
    assert.equal(settings.contribution.enabled,false);
    const add=async(name,priority,n)=>{
      const spec={version:1,name,vision:'Write clear notices for a local library.',allowed_providers:['local'],publish:false};
      const {project}=await rpc({op:'create',spec});
      settings.projects[project]={spec};
      for(let i=0;i<n;i++)await rpc({op:'objective',project,title:'Describe how to locate shelf '+(i+1),priority});
      return project;
    };
    const one=await add('Catalog','directed',2);
    const two=await add('Reading room','directed',1);
    const three=await add('Events','improvement',1);
    // No credentials, VM, provider or contribution grant are needed to see
    // the backlog estimates. This test starts no agent or external work.
    await rpc({op:'configure',settings});
    const report=()=>rpc({op:'project_focus'});
    const cli=(...args)=>JSON.parse(execFileSync(binary,['--home',home,'focus',...args],{cwd:root,encoding:'utf8'}));
    const current=await report();
    assert.equal(current.policy.projects.mode,'dynamic');
    assert.equal(cli('show').expected,current.expected);
    assert.deepEqual(current.skipped,{});
    assert(current.queues[one].share>current.queues[two].share);
    assert(current.queues[two].share>current.queues[three].share);
    await page.reload();
    await heading('Organization');
    const team=page.locator('details.coverage');
    const toggle=team.locator('summary');
    await toggle.click();
    const localProjects=team.locator('section');
    assert.equal(await localProjects.count(),3);
    assert.equal(await localProjects.getByText('0 independent reviewers',{exact:true}).count(),3);
    assert.equal(await localProjects.getByText('Needs a planner, an author, and two independent reviewers',{exact:true}).count(),3);
    assert.equal(await localProjects.getByText(/No eligible local models/).count(),3);
    await fit();
    await capture('team-coverage');
    await toggle.click();
    // A third model is available only against the directed reserve.
    // Keep all model counts fixed while changing the local validation grant.
    const project=await page.evaluate(()=>window.currentTeam.project);
    const profile=await rpc({op:'status',project});
    const initial=profile.projects.find(p=>p.id===project).coverage;
    assert(initial.enrolled&&!initial.operator_reviews);
    const general={...initial.general,agents:2,planners:1,authors:1,reviewers:1,independent:1,covered:false};
    const directed={...general,agents:3,reviewers:2,independent:2,covered:true};
    for(const [validation,expected] of [
      [false,'Candidate checks need a trusted validator'],
      [true,'Enough models for human requests and critical work only']
    ]){
      trialCoverage={project,coverage:{general,directed,validation}};
      await page.reload();
      await heading('Organization');
      await toggle.getByText(expected,{exact:true}).waitFor();
      await click('Setup guide');
      const models=dialog().getByRole('button',{name:/Connect models/});
      await models.getByText(expected).waitFor();
      await models.getByText('1 agent needs the reserved allowance').waitFor();
      await dialog().getByText('Review provider allowances',{exact:true}).waitFor();
      assert.equal(await dialog().getByText('Arrange candidate validation',{exact:true}).count(),Number(!validation));
    }
    // Keep ordinary coverage full. Only the first project snapshot relies on
    // hosted reviewers. Inspect the warning before supplying any identity.
    const author={...general,agents:1,independent:0};
    const sources={issues:{remote:'fixture/demo',repository_id:'402',selection:'labelled'},limit:2,follow_ups:true};
    for(const [local_models,expected,account,settings] of [
      [author,'Needs two independent reviewers','claude-included',sources],
      [directed,'Routine model roles covered','messages-api',null]
    ]){
      const mixed={...directed,agents:local_models.agents+2,reviewers:local_models.reviewers+2,independent:local_models.independent+2};
      trialCoverage={project,coverage:{general:mixed,directed:mixed,validation:true,local_models},invite:{account,settings}};
      await page.reload();
      await heading('Organization');
      await toggle.getByText('Routine work covered',{exact:true}).waitFor();
      await toggle.click();
      await team.getByText(/This snapshot counts eligible agents/).waitFor();
      const fallback=localProjects.first().locator('.local-models');
      await fallback.getByText('Local models only',{exact:true}).waitFor();
      assert((await fallback.innerText()).includes(expected));
      await click('Invite');
      await dialog().getByLabel('Device identity').waitFor();
      assert.equal(await dialog().getByText(/Signing immediately makes personal Claude Code unavailable/).count(),Number(account==='claude-included'));
      assert.equal(await dialog().getByText(/Signing immediately pauses GitHub issue imports and review follow-ups/).count(),Number(!!settings));
      assert.equal(await dialog().getByText(/Reapprove the sources in Projects → Continuous work/).count(),Number(!!settings));
      assert.equal(await dialog().getByText(/invalidates pending approvals/).count(),1);
      await fit();
    }
    trialCoverage=null;
    await page.reload();
    await heading('Organization');
    await toggle.getByText('Needs a planner, an author, and two independent reviewers',{exact:true}).waitFor();
    await click('Project focus');
    const mode=name=>dialog().getByRole('button',{name:new RegExp('^'+name)});
    const rule=dialog().getByLabel('Priority rule');
    const settled=async()=>{await delay(200);await dialog().getByText('Updating estimates…',{exact:true}).waitFor({state:'hidden'});assert(!await dialog().getByText(/Preview unavailable/).count());};
    const top=()=>dialog().locator('.modal-body').evaluate(el=>el.scrollTo(0,0));
    const checkWidth=async()=>{
      await fit();
      assert(await dialog().locator('.modal-body').evaluate(el=>el.scrollWidth<=el.clientWidth+1));
      assert(await dialog().locator('.project-row').evaluateAll(rows=>rows.every(row=>row.clientHeight<90 && row.scrollWidth<=row.clientWidth+1)));
    };
    assert(await button('Save focus').isDisabled());
    await checkWidth();
    await capture('focus-dynamic');
    await mode('Weighted').click();
    await field('Project weight for Catalog','3');
    await field('Project weight for Reading room','1');
    await field('Project weight for Events','0');
    await settled();
    await top();
    assert.equal(await dialog().getByText('75%',{exact:true}).count(),1);
    assert.equal((await report()).expected,current.expected,'preview must not save');
    await checkWidth();
    await capture('focus-weighted');
    await field('Project weight for Catalog','0');
    await field('Project weight for Reading room','0');
    assert(await button('Save focus').isDisabled());
    await field('Project weight for Catalog','3');
    await field('Project weight for Reading room','1');
    await rule.selectOption('mixed');
    await field('Critical fixes weight','84');
    await field('Human requests weight','25');
    await field('Blockers weight','16');
    await field('Improvements weight','7');
    await field('New features weight','0');
    assert(await button('Save focus').isDisabled());
    await field('New features weight','2');
    await settled();
    await rule.scrollIntoViewIfNeeded();
    await dialog().locator('.modal-body').evaluate(el=>el.scrollTo(0,el.scrollHeight));
    await checkWidth();
    await capture('focus-work');
    await save('Save focus');
    const weighted=await report();
    assert.deepEqual(weighted.policy.projects,{mode:'weighted',shares:{[one]:3,[two]:1}});
    assert.equal(weighted.queues[one].share,0.75);
    assert.equal(weighted.queues[two].share,0.25);
    assert.equal(weighted.queues[three].share,0);
    assert.deepEqual(weighted.policy.mix,{first:'mixed',critical:84,directed:25,dependency:16,improvement:7,evolution:2});
    await assert.rejects(rpc({op:'set_project_focus',expected:current.expected,policy:current.policy}),/Focus changed/);
    await page.setViewportSize({width:900,height:650});
    await navigate('Control center');
    await click('Project focus');
    await mode('Full focus').click();
    await dialog().getByRole('radio',{name:'Focus on Events'}).check();
    await rule.selectOption('directed');
    await settled();
    await checkWidth();
    await top();
    await capture('focus-full-compact');
    await save('Save focus');
    const only=await report();
    assert.deepEqual(only.policy.projects,{mode:'full',project:three});
    assert.equal(only.policy.mix.first,'directed');
    assert.equal(only.queues[one].share,0);
    assert.equal(only.queues[three].share,1);
    await navigate('Organization');
    await toggle.click();
    await localProjects.getByText('Outside project focus',{exact:true}).first().waitFor();
    assert.equal(await localProjects.getByText('Outside project focus',{exact:true}).count(),2);
    assert.equal(await team.getByRole('button',{name:'Edit focus'}).count(),2);
    await fit();
    await capture('team-focus-compact');
    await toggle.click();
    await rpc({op:'pause',project:three,paused:true});
    const resting=await report();
    assert(Object.values(resting.queues).every(row=>!row.share),'full focus must stay idle');
    await stop();
    await start();
    assert.deepEqual(await report(),resting);
    await page.reload();
    await heading('Organization');
    await click('Project focus');
    const first=cli('dynamic','--expected',only.expected);
    await dialog().getByText(/Projects or settings changed/).waitFor();
    assert(await button('Save focus').isDisabled());
    await save('Cancel');
    const fixed=cli('weighted','--expected',first.expected,'--share',one+'=1','--share',two+'=4');
    const work=cli('mix','--expected',fixed.expected,'--first','critical','--directed','40','--improvement','2');
    assert.equal(work.policy.mix.directed,40);
    assert.deepEqual(work.policy.projects.shares,{[one]:1,[two]:4});
    const restricted=cli('full',one,'--expected',work.expected);
    assert.deepEqual(restricted.policy.projects,{mode:'full',project:one});
    assert.equal((await rpc({op:'settings'})).contribution.enabled,false);
    assert.equal((await rpc({op:'status'})).jobs.length,0);
    console.log('Verified dynamic weights, live draft estimates, work mix, strict focus, CLI, stale edits and restart');
    await projectSwitches(one,two,three);
  }
  async function projectSwitches(catalog,reading,events){
    const selector=page.getByLabel('Current project',{exact:true});
    const opening=page.getByText('Opening project…',{exact:true});
    await selector.selectOption(events);
    await button('Resume').waitFor();
    // Hold real status replies at the webview boundary. A second selection
    // queues behind the first, so release each one explicitly without sleeps.
    await page.evaluate(()=>{
      const api=window.__TAURI_INTERNALS__;
      const invoke=api.invoke;
      const probe=window.switchProbe={};
      probe.finish=()=>{api.invoke=invoke;probe.release?.();delete window.switchProbe;};
      api.invoke=async(command,args)=>{
        const reply=await invoke(command,args);
        if(command==='control'&&args.request.op==='status'&&probe.next&&args.request.project===probe.next){
          probe.waiting=probe.next;
          probe.next=null;
          const result=await new Promise(resolve=>probe.release=resolve);
          probe.waiting=null;
          if(result==='reject')throw Error('Project status unavailable');
          if(result)return invoke(command,{request:{...args.request,project:result}});
        }
        return reply;
      };
    });
    const select=async id=>{
      await page.evaluate(id=>{window.switchProbe.next=id;},id);
      await selector.selectOption(id);
      await opening.waitFor();
    };
    const held=id=>page.waitForFunction(id=>window.switchProbe.waiting===id,id);
    const release=result=>page.evaluate(result=>window.switchProbe.release(result),result);
    try{
      await select(catalog);
      await held(catalog);
      for(const name of ['Resume','Invite','New objective'])assert.equal(await button(name).count(),0,name+' still targets Events');
      for(const name of ['Search workspace','Setup guide','Attention queue'])assert(await button(name).isDisabled(),name+' opened a stale project');
      assert(await button('Stop local').isEnabled(),'Emergency stop must remain available');
      await page.keyboard.press('Control+k');
      assert.equal(await dialog().count(),0,'Search shortcut exposed the previous project');
      await navigate('Memory');
      assert.equal(await button('Record decision').count(),0);
      await navigate('Organization');
      await select(reading);
      await release('reject');
      await held(reading);
      assert.equal(await page.getByText(/The dashboard lost its connection/).count(),0,'Superseded failure disconnected the current project');
      assert.equal(await page.getByRole('alert').count(),0);
      await release();
      await button('New objective').waitFor();
      assert.equal(await selector.inputValue(),reading);

      await select(catalog);
      await held(catalog);
      await select(events);
      await release();
      await held(events);
      assert(await opening.isVisible(),'Superseded success ended the current switch');
      assert.equal(await selector.inputValue(),events);
      await release(catalog);
      await page.getByRole('alert').filter({hasText:'Couldn’t open Events. Still viewing Reading room.'}).waitFor();
      assert.equal(await selector.inputValue(),reading,'An unrelated fallback project replaced the prior selection');
      await select(catalog);
      await held(catalog);
      await release('reject');
      await page.getByRole('alert').filter({hasText:'Couldn’t open Catalog. Still viewing Reading room.'}).waitFor();
      assert.equal(await selector.inputValue(),reading,'Rejected switch left the selector on the failed project');
    }finally{
      await page.evaluate(()=>window.switchProbe.finish());
    }
    await selector.selectOption(catalog);
    await click('New objective');
    await dialog().getByText('Catalog',{exact:true}).waitFor();
    const title='Add references to the new library catalog.';
    await field('Desired outcome',title);
    await save('Submit objective');
    for(const project of [catalog,reading,events]){
      const {view}=await rpc({op:'status',project});
      assert.equal(Object.values(view.objectives).some(o=>o.title===title),project===catalog,'The objective must land only in Catalog');
      if(project===events)assert(view.paused,'Switching must not resume paused work');
    }
    console.log('Verified delayed, stale, mismatched and rejected project switches, emergency stop availability and objective destination.');
  }
  async function ollamaImport(){
    const source=process.env.KITHRAIL_TEST_OLLAMA;
    const tag=process.env.KITHRAIL_TEST_TAG;
    const sha=process.env.KITHRAIL_TEST_SHA;
    assert(source&&tag&&/^[a-f0-9]{64}$/.test(sha));
    const before=await rpc({op:'status'});
    assert.deepEqual(before.ollama,{});
    assert.equal(before.contribution.enabled,false);
    await navigate('Resources');
    await click('Import from Ollama');
    await dialog().getByRole('heading',{name:'Ollama models'}).waitFor();
    await click('Scan Ollama library');
    await dialog().getByText(/Cloud-only tags/).waitFor();
    assert(!await dialog().getByRole('checkbox').count());
    await capture('ollama-unavailable');
    await click('Choose models folder');
    const picker=dialog().getByRole('combobox',{name:'Ollama model'});
    await picker.selectOption(tag,{timeout:30000});
    const scan=await rpc({op:'inspect_ollama',library:source});
    const selected=scan.entries.find(e=>e.reference===tag);
    assert(selected?.candidate&&!selected.reason&&!selected.installed&&!selected.candidate.built_in);
    const model=selected.candidate.model;
    assert.equal(model.sha256,sha);
    const approval={op:'import_ollama',reference:tag,expected:selected.expected,library:source,accept_license:true};
    await assert.rejects(rpc({...approval,expected:'0'.repeat(64)}),/changed/);
    await assert.rejects(rpc({...approval,accept_license:false}),/license/);
    await assert.rejects(rpc({...approval,quota_mib:0}),/allowance/);
    assert(!Object.keys((await rpc({op:'status'})).ollama).length);
    await dialog().getByText('Verify model details').click();
    await dialog().getByText(sha,{exact:true}).waitFor();
    const submit=dialog().getByRole('button',{name:/^Import [0-9]/});
    assert(await submit.isDisabled());
    for(const [width,height] of [[900,650],[1440,940]]){
      await page.setViewportSize({width,height});
      assert(await dialog().locator('.modal-body').evaluate(el=>el.scrollWidth<=el.clientWidth+1));
      await capture('ollama-'+width);
    }
    await dialog().getByText('Verify model details').click();
    await click('Read license text');
    await dialog().locator('pre.terms').first().waitFor();
    const files=await rpc({op:'ollama_terms',library:source,reference:tag,expected:selected.expected});
    assert.deepEqual(await dialog().locator('pre.terms').allTextContents(),files.terms);
    await click('Hide license text');
    await dialog().getByRole('checkbox',{name:/reviewed the license/}).check();
    assert(await submit.isEnabled());
    await submit.click();
    async function verified(waitFor){
      const error=dialog().getByRole('alert');
      await waitFor.or(error).first().waitFor({timeout:245000});
      if(!await waitFor.isVisible())throw Error(await error.first().textContent());
    }
    await verified(dialog().getByText(/Copied and verified/));
    await click('Test in Rust');
    await verified(dialog().getByText(/Structured reply verified/));
    await capture('ollama-verified');
    await save('Close');
    const imported=await rpc({op:'status'});
    assert.deepEqual(imported.ollama,{[model.name]:tag});
    assert.equal(imported.catalog.length,before.catalog.length+1);
    assert(imported.installed.includes(model.name));
    assert.equal(imported.jobs.length,0);
    assert.equal(imported.bindings.length,0);
    assert.deepEqual(imported.contribution,before.contribution);
    assert.equal((await rpc(approval)).reused,true);
    await stop();
    assert.deepEqual(await start(),device);
    const saved=await rpc({op:'status'});
    assert.deepEqual(saved.ollama,imported.ollama);
    assert(saved.installed.includes(model.name));
    await navigate('Organization');
    await click('Create project');
    await field('Project name','Private model test');
    await field('Vision','Check an authorized local worker.');
    await save('Create project');
    await click('Find models for my team');
    await click('One model');
    await dialog().getByRole('button',{name:'Import from Ollama'}).click();
    await dialog().getByRole('combobox',{name:'Imported model'}).selectOption(model.name);
    await click('Select this model');
    assert.equal(await dialog().getByRole('combobox',{name:'Local model'}).inputValue(),model.name);
    assert.equal(await dialog().getByText(/official Qwen repository/).count(),0);
    await capture('ollama-matching');
    await save('Cancel');
    const after=await rpc({op:'status'});
    assert.equal(after.bindings.length,0);
    assert.deepEqual(after.contribution,before.contribution);
    console.log('Verified private Ollama import, eligibility, Rust inference, restart and automatic matching');
    const project=after.view.project;
    const blockedBy=model.license==='MIT'?'Apache-2.0':'MIT';
    const restrict=async()=>{
      if(blockedBy==='MIT')await click('MIT only');
      else await dialog().getByRole('checkbox',{name:'MIT',exact:true}).uncheck();
    };
    await navigate('Projects');
    await click('Project model licenses');
    assert(await dialog().getByRole('checkbox',{name:model.license,exact:true}).isChecked());
    await restrict();
    await capture('license-project');
    await save('Save project licenses');
    const scoped=await rpc({op:'model_licenses',project});
    assert.deepEqual(scoped.effective,[blockedBy]);
    assert.match(scoped.blocked[model.name],/This project/);
    assert(!scoped.node_blocked[model.name]);
    await navigate('Organization');
    await click('Find models for my team');
    await click('One model');
    await dialog().getByRole('combobox',{name:'Local model'}).selectOption(model.name);
    await dialog().getByText(/This project does not allow/).waitFor();
    assert(await button('Enable local work').isDisabled());
    await save('Cancel');
    await navigate('Resources');
    await click('Model licenses');
    await click('Clear all');
    await dialog().getByText(/No licenses selected/).waitFor();
    await dialog().getByRole('checkbox',{name:'CC-BY-NC-4.0',exact:true}).check();
    await dialog().getByText(/You selected a noncommercial license/).waitFor();
    await click('Restore defaults');
    await restrict();
    await page.setViewportSize({width:900,height:650});
    assert(await dialog().locator('.modal-body').evaluate(el=>el.scrollWidth<=el.clientWidth+1));
    await capture('license-node');
    await save('Save computer licenses');
    const node=await rpc({op:'model_licenses'});
    assert.deepEqual(node.node,[blockedBy]);
    assert.match(node.node_blocked[model.name],/This computer/);
    await assert.rejects(rpc(approval),/This computer/);
    await assert.rejects(rpc({op:'test_ollama',model:model.name}),/This computer/);
    await assert.rejects(rpc({op:'set_model_licenses',expected:before.model_licenses.node_revision,allowed:before.model_licenses.node}),/settings changed/);
    const rescan=await rpc({op:'inspect_ollama',library:source});
    const refused=rescan.entries.find(e=>e.reference===tag);
    assert.match(refused.reason,/This computer/);
    assert.equal(refused.expected,null);
    await click('Import from Ollama');
    await dialog().getByRole('combobox',{name:'Imported model'}).selectOption(model.name);
    await dialog().getByText(/This computer does not allow/).waitFor();
    assert.equal(await button('Test in Rust').count(),0);
    assert.equal(await button('Connect to project').count(),0);
    await save('Close');
    await stop();
    assert.deepEqual(await start(),device);
    assert.deepEqual((await rpc({op:'model_licenses'})).node,[blockedBy]);
    assert.deepEqual((await rpc({op:'model_licenses',project})).project,[blockedBy]);
    assert((await rpc({op:'status'})).installed.includes(model.name));
    console.log('Verified independent computer and project license restrictions, stale changes and blocked cached weights');
  }
  async function dashboard(device){
  await capture('first');await fit();
  await page.setViewportSize({width:900,height:650});
  await capture('small');await fit();
  await click('Try example');
  await dialog().getByText('Valley Express',{exact:true}).waitFor();
  await button('Create example').waitFor();
  await capture('try-example');
  await click('Cancel');
  assert.equal((await rpc({op:'status'})).projects.length,0);
  await click('Check setup');
  await dialog().getByText('Your first project').waitFor();
  await click('Installation checks');
  await dialog().getByText('qwen3-0.6b-q8',{exact:false}).waitFor();
  await dialog().getByText('Provider software',{exact:true}).waitFor();
  await dialog().getByText('Claude Messages',{exact:true}).waitFor();
  await dialog().getByText('Adapter missing',{exact:true}).waitFor();
  const installed=await rpc({op:'doctor',verify:false});
  const software=installed.provider_files;
  assert.equal(typeof software.codex_cli,'boolean');
  assert(software.claude_messages&&!software.cursor_adapter);
  assert.deepEqual((await rpc({op:'status'})).accounts,{});
  if(testGuest){
    page.setDefaultTimeout(180000);
    // Let hash checks and transient host load settle. Never loosen the
    // profile's operating limits or silently retry a failed diagnostic.
    const waitForCapacity=async kind=>{
      const deadline=Date.now()+240000;
      let quiet=0,reason;
      while(Date.now()<deadline){
        const state=await rpc({op:'status'});
        reason=state.installation?'Setup in progress':state.diagnostic_wait[kind];
        if(reason===null){
          quiet||=Date.now();
          if(Date.now()-quiet>=15000)return;
        }else quiet=0;
        await delay(1000);
      }
      throw Error('No quiet interval for the '+kind+' test · '+(reason||'intermittent pressure'));
    };
    await waitForCapacity('guest');
    await click('Test private VM');
    await button('Cancel test').first().click({timeout:15000});
    await dialog().getByRole('alert').first().waitFor({timeout:35000});
    assert.equal((await rpc({op:'status'})).contribution.enabled,false);
    await waitForCapacity('guest');
    await click('Test private VM');
    const passed=dialog().getByText(/Both guests passed/);
    const trouble=dialog().getByRole('alert');
    await passed.or(trouble).first().waitFor();
    if(!await passed.isVisible())throw Error('Private VM test failed · '+await trouble.first().textContent());
    assert.equal(await button('Cancel test').count(),0);
    const after=await rpc({op:'status'});
    assert(!after.installation&&!after.contribution.enabled&&!after.projects.length&&!after.jobs.length);
    if(!after.diagnostic_wait.guest)assert(await button('Test private VM').isEnabled());
    await capture('vm-result');
    console.log('Dashboard cancelled a private VM test and completed a fresh pair without enrolling');
    const tools=installed.guest_tools;
    const canRender=tools.godot==='4.7.2-standard'&&tools.display==='xvfb-software';
    const canCompare=canRender&&installed.arch==='x86_64'&&tools.blender==='5.1.2';
    assert.equal(await button('Render test scene').count(),Number(canRender));
    assert.equal(await button('Compare Blender export').count(),Number(canCompare));
    for(const [available,action,success] of [
      [canRender,'Render test scene',/Godot render verified/],
      [canCompare,'Compare Blender export',/Blender export verified/]
    ]){
      if(!available)continue;
      await waitForCapacity('graphics');
      await click(action);
      const label=dialog().getByText(success);
      await label.or(trouble).first().waitFor();
      if(!await label.isVisible())throw Error('Graphics test failed · '+await trouble.first().textContent());
      const frame=dialog().getByAltText('Station shelter rendered by Godot inside the private guest');
      await frame.waitFor();
      assert.deepEqual(await frame.evaluate(async img=>{
        await img.decode();
        return [img.naturalWidth,img.naturalHeight,img.clientWidth<=img.parentElement.clientWidth];
      }),[1024,640,true]);
      const current=await rpc({op:'status'});
      assert(!current.installation&&!current.contribution.enabled&&!current.projects.length&&!current.jobs.length);
      assert.deepEqual(current.accounts,{});
      await capture(canCompare&&action==='Compare Blender export'?'blender-result':'graphics-result');
      console.log(action+' passed with a fresh 1024 by 640 frame and no signed-in accounts.');
    }
  }
  await click('Verify installed files');
  // A full offline team can include several GiB of model weights.
  await dialog().getByText('Hash check').waitFor({timeout:240000});
  page.setDefaultTimeout(9000);
  assert(await dialog().evaluate(el=>el.scrollWidth<=el.clientWidth+1));
  await capture('inspection');
  assert.equal(releaseChecks,0,'Installation checks must never contact GitHub on their own');
  await click('Check for releases');
  await dialog().getByText('No stable release found.').waitFor();
  await click('Check for releases');
  await dialog().getByText(/Temporary release check failure/).waitFor();
  assert.equal(await dialog().getByTitle('Copy release link').count(),0);
  await click('Check for releases');
  await dialog().getByText('Version 0.1.14 is available.').waitFor();
  assert.equal((await dialog().getByTitle('Copy release link').textContent()).trim(),'https://github.com/KithrailLabs/kithrail/releases/tag/v0.1.14');
  assert.equal(releaseChecks,3);
  assert(await dialog().evaluate(el=>el.scrollWidth<=el.clientWidth+1));
  await capture('release-check');
  await click('Close');
  await click('Explore the character catalog');
  await dialog().getByLabel('Hair',{exact:true}).selectOption({label:'Braids'});
  await capture('catalog');
  await click('Close');
  await page.setViewportSize({width:1440,height:940});
  await click('Create project');
  await click('Import ProjectSpec');
  const specField=dialog().getByLabel('ProjectSpec JSON');
  await dialog().locator('input[type=file]').setInputFiles({name:'spec.json',mimeType:'application/json',buffer:Buffer.from('{"version":1,"name":"Local notes"}')});
  await page.waitForFunction(()=>document.querySelector('textarea')?.value.includes('Local notes'));
  await click('Load game pilot');
  await dialog().getByText(/Local models by default · proposals only/).waitFor();
  await capture('pilot');
  await click('Review or edit JSON');
  const pilot=JSON.parse(await specField.inputValue());
  assert.equal(pilot.name,'Game pilot');
  assert.equal(pilot.publish,false);
  assert.deepEqual(pilot.allowed_providers,['local']);
  assert.equal(pilot.toolchains.rust,'1.99.1');
  assert.equal(pilot.toolchains.godot,'4.7.2-standard');
  assert.equal(pilot.repos.length,2);
  assert(pilot.repos.every(r=>r.revision==='0'.repeat(40)));
  assert(await dialog().getByRole('button',{name:'Create project',exact:true}).isDisabled());
  await assert.rejects(rpc({op:'create',spec:pilot}),/Choose local checkouts/);
  assert(pilot.repos.every(r=>r.remote===`local/${r.name}`));
  assert.deepEqual(pilot.guest_requirements,{cores:2,memory_mib:5632,pids:0,seconds:2700,transfer_mib:65536});
  assert.deepEqual(pilot.checks.slice(1,4).map(c=>c.name),['export','studio-plan','studio-sources']);
  assert(pilot.checks[3].argv.join(' ').includes('validate_export'));
  assert(pilot.checks.some(c=>c.name==='stage-display'&&c.argv.join(' ').includes('stage_rust_game.sh')));
  const scene = pilot.checks.find(c=>c.visual);
  assert(scene.argv.join(' ').includes('$TMPDIR/kithrail-launch'));
  assert.equal(scene.capture_after_stdout,'Game menu ready');
  assert(scene.argv[2].includes('await RenderingServer.frame_post_draw'));
  await dialog().getByText(/64.0 GiB of writable disk and 64.0 GiB of file transfers/).waitFor();
  await click('Kithrail source');
  await dialog().getByText(/three protected files/).waitFor();
  await click('Review or edit JSON');
  const readOnly=JSON.parse(await specField.inputValue());
  assert.deepEqual(readOnly.repos[0].writable,[]);
  assert.equal(readOnly.publish,false);
  await click('Propose a test');
  await dialog().getByText(/Propose one missing test file/).waitFor();
  await capture('self-template');
  assert(await dialog().getByRole('button',{name:'Connect project'}).evaluate(el=>el.getBoundingClientRect().bottom<=el.closest('dialog').getBoundingClientRect().bottom));
  await click('Review or edit JSON');
  const regression=JSON.parse(await specField.inputValue());
  assert.equal(regression.publish,false);
  assert.deepEqual(regression.allowed_providers,['local']);
  assert.deepEqual(regression.repos[0].writable,['crates/providers/tests/thread_budget.rs']);
  assert.equal(regression.repos[0].revision,readOnly.repos[0].revision);
  await page.setViewportSize({width:900,height:650});
  assert(await dialog().evaluate(el=>el.scrollWidth<=el.clientWidth+1));
  await click('Read-only checks');
  await dialog().getByText(/three protected files/).waitFor();
  await click('Review or edit JSON');
  assert.deepEqual(JSON.parse(await specField.inputValue()),readOnly);
  await specField.fill('{}');
  assert.equal(await button('Read-only checks').count(),0);
  await page.setViewportSize({width:1440,height:940});
  await save('Cancel');
  assert.equal((await rpc({op:'status'})).projects.length,0);
  await click('Create project');
  await field('Project name','Juniper Rail');
  await field('Vision','Connect villages with a small railway network. Keep saved timetables compatible.');
  await save('Create project');
  await page.getByText('Juniper Rail',{exact:true}).first().waitFor();
  await navigate('Projects');
  await click('Edit spec');
  const initial=await rpc({op:'status'});
  const revised={...initial.view.spec,vision:initial.view.spec.vision+' Track shared links.'};
  await field('ProjectSpec JSON',JSON.stringify(revised));
  await save('Save spec');
  const prior={op:'update_project',spec:initial.view.spec,project:initial.view.project,expected:initial.spec_hash};
  await assert.rejects(rpc(prior),/project changed/);
  await navigate('Organization');
  await click('Add first objective');
  await field('Desired outcome','Design express routes and define station transfers');
  await save('Submit objective');
  await click('Define tasks');
  await field('Task title','Plan express services');
  await field('Acceptance criteria','Express trains skip the two intermediate stops.');
  await click('Add task');
  await dialog().getByLabel('Task title').nth(1).fill('Specify station connections');
  await dialog().getByLabel('Acceptance criteria').nth(1).fill('Each station has a transfer window.');
  await dialog().getByLabel('Depends on').nth(1).fill('step1');
  await save('Add to board');
  await heading('Task board');
  await page.getByText('Specify station connections',{exact:true}).waitFor();
  await capture('board');
  if(process.env.KITHRAIL_TEST_VALIDATION==='1'){
    validationProbe={project:initial.view.project,remote:0};
    await page.getByText('Another trusted device required').waitFor({timeout:12000});
    await page.getByText('Plan express services',{exact:true}).click();
    await dialog().getByText(/Enroll a trusted execution device/).waitFor();
    await dialog().getByText(/three independent reviewers/).waitFor();
    await capture('validation-needed');
    await click('Close');
    validationProbe.routine=true;
    await navigate('Organization');
    await click('Catch up across projects');
    await dialog().getByText('Validator needed',{exact:true}).waitFor();
    await dialog().getByText(/No eligible validator found/).waitFor();
    await click('Open proposal');
    await dialog().getByRole('heading',{name:'Candidate review'}).waitFor();
    await dialog().getByText(/operator group separate from all authors/).waitFor();
    await dialog().getByText(/Routine changes start with two independent reviewers/).waitFor();
    assert.equal(await dialog().getByText(/three independent reviewers/).count(),0);
    await click('Close');
    validationProbe.routine=false;
    validationProbe.remote=1;
    await navigate('Reviews');
    await page.locator('.review-card').filter({hasText:'A different trusted device'}).click();
    await dialog().getByText(/other trusted device has not synced/).waitFor({timeout:12000});
    assert.equal(await dialog().getByText(/Enroll a trusted execution device/).count(),0);
    assert.equal(await dialog().getByText(/Loading artifact/).count(),0);
    await capture('validation-away');
    await click('Close');
    validationProbe.scope='review';
    const badge=page.locator('nav button[aria-label="Reviews"] small');
    await badge.waitFor({timeout:12000});
    assert.equal(await badge.textContent(),'1');
    await page.locator('.review-card').click();
    await dialog().getByRole('button',{name:/^Retry with /}).click();
    const retry=dialog().getByRole('button',{name:'Allow another attempt'});
    await retry.waitFor();
    validationProbe.scope='superseded';
    await dialog().getByText(/The objective changed.*earlier revision/).waitFor({timeout:12000});
    assert.equal(await retry.count(),0);
    await click('Close');
    assert.equal(await badge.count(),0);
    await page.getByText('No open reviews',{exact:true}).waitFor();
    await click('All candidates · 1');
    await page.locator('.review-card').filter({hasText:'earlier revision'}).waitFor();
    validationProbe.scope='round';
    await page.locator('.review-card').filter({hasText:'earlier task round'}).waitFor({timeout:12000});
    await click('Attention queue');
    await dialog().getByText('No outstanding decisions',{exact:true}).waitFor();
    await click('Close');
    delete validationProbe.scope;
    validationProbe.correction=true;
    await navigate('Task board');
    const card=page.locator('button.task-card').filter({hasText:'Plan express services'});
    await card.getByText('Check failed',{exact:true}).waitFor();
    await card.getByText('Edits saved · 1 of 3 attempts used',{exact:true}).waitFor();
    const wait=card.getByText('Local · Waiting for memory or disk space',{exact:true});
    await wait.waitFor();
    assert.match(await wait.getAttribute('title'),/Another worker is busy/);
    validationProbe.resumed='legacy';
    await card.getByText('Ready to correct',{exact:true}).waitFor();
    await wait.waitFor({state:'hidden'});
    validationProbe.resumed='handoff';
    const queue=page.locator('.column').filter({has:page.locator('.column-label').filter({hasText:'Queue'})});
    await queue.getByText('Ready to resume',{exact:true}).waitFor({timeout:12000});
    await card.click();
    await dialog().getByText('Ready to resume',{exact:true}).waitFor();
    await dialog().getByText('Draft saved',{exact:true}).waitFor();
    validationProbe.resumed='empty';
    await dialog().getByText('Ready to retry',{exact:true}).waitFor({timeout:12000});
    assert.equal(await dialog().getByText('Draft saved',{exact:true}).count(),0);
    await click('Close');
    await page.getByRole('button',{name:'List',exact:true}).click();
    await page.locator('button.list-item').filter({hasText:'Plan express services'})
      .getByText('Ready to retry',{exact:true}).waitFor();
    await page.getByRole('button',{name:'Board',exact:true}).click();
    await queue.getByText('Ready to retry',{exact:true}).waitFor();
    validationProbe=null;
    await card.getByText('Ready to retry',{exact:true}).waitFor({state:'hidden',timeout:12000});
    await page.getByText('Another trusted device required').waitFor({state:'hidden',timeout:12000});
    assert.deepEqual((await rpc({op:'status'})).view.candidates,{});
  }
  await page.getByText('Plan express services',{exact:true}).click();
  await click('Discussion');
  await heading('Communications');
  await page.getByLabel('Message',{exact:true}).fill('Check the route graph for duplicate stops.');
  await click('Send message');
  await page.getByText('Check the route graph for duplicate stops.').waitFor();
  await click('Request help');
  await page.getByLabel('Ask for assistance').waitFor();
  await page.getByLabel('Message',{exact:true}).fill('Which stops should be skipped?');
  await click('Send message');
  await click('Reply to request');
  await page.getByLabel('Message',{exact:true}).fill('Skip the two intermediate stops.');
  await click('Send message');
  await page.getByText('Answered',{exact:true}).waitFor();
  await capture('help');
  await click('Discussion');
  await page.getByText('Skip the two intermediate stops.',{exact:true}).waitFor();
  await click('Record decision');
  const linkedTask=await dialog().getByLabel('Affected task or candidate IDs').inputValue();
  assert.equal((await rpc({op:'status'})).view.tasks[linkedTask].work.title,'Plan express services');
  await field('Decision','Route graph');
  await field('Reasoning and scope','Use a directed acyclic graph for this test timetable.');
  await save('Record decision');
  await navigate('Memory');
  await page.getByLabel('Search project memory').fill('acyclic');
  await page.getByText('Route graph',{exact:true}).first().waitFor();
  const guidance=process.env.KITHRAIL_TEST_VALIDATION==='1'?'Check the <station> label at the last stop.':null;
  if(guidance){
    // Record a real signed instruction on the disposable project. It
    // must appear only on the addressed task and render as plain text.
    const project=initial.view.project;
    const reason=guidance;
    await rpc({op:'reopen',project,task:linkedTask,round:0,accepted:null,reason});
    const focused=await rpc({op:'status',project,focus:linkedTask});
    assert.deepEqual(focused.task_guidance,{task:linkedTask,round:1,text:reason});
    await navigate('Task board');
    await page.getByText('Plan express services',{exact:true}).click();
    await dialog().getByText('Maintainer guidance for this round').waitFor();
    await dialog().getByText(reason,{exact:true}).waitFor();
    assert.equal(await dialog().locator('station').count(),0);
    await capture('task-guidance');
    await click('Close');
    await page.getByText('Specify station connections',{exact:true}).click();
    await dialog().getByText('Acceptance criteria',{exact:true}).waitFor();
    assert.equal(await dialog().getByText(reason,{exact:true}).count(),0);
    await click('Close');
  }
  await navigate('Organization');
  await capture('project');
  await click('Revise');
  await field('Desired outcome','Unsaved local guidance');
  const observed=Object.values((await rpc({op:'status'})).view.objectives)[0];
  const direction={op:'steer',project:initial.view.project,objective:observed.id,revision:observed.revision};
  await rpc({...direction,title:'Check station spacing before defining local lines'});
  await dialog().getByText(/This objective changed while you were editing/).waitFor({timeout:10000});
  assert(await dialog().getByRole('button',{name:'Save revision'}).isDisabled());
  assert.equal(await dialog().getByLabel('Desired outcome').inputValue(),'Unsaved local guidance');
  await assert.rejects(rpc({...direction,title:'Stale local guidance'}),/objective changed/);
  await assert.rejects(rpc({...direction,op:'plan',tasks:[]}),/plan superseded/);
  await click('Close');
  await click('Revise');
  assert.equal(await dialog().getByLabel('Desired outcome').inputValue(),'Check station spacing before defining local lines');
  const revisedOutcome='Define local lines before adding express services';
  await field('Desired outcome',revisedOutcome);
  if(process.env.KITHRAIL_TEST_LIMITS==='1'){
    // Hold an actual poll of revision 2 across the write, then hold the read
    // of revision 3. Neither the write receipt nor the old poll can unlock
    // a new editor. Leave the daemon and the captured snapshots unmodified.
    await page.evaluate(()=>{
      const api=window.__TAURI_INTERNALS__;
      const invoke=api.invoke;
      const probe=window.revisionProbe={};
      const old=new Promise(resolve=>probe.releaseOld=resolve);
      const fresh=new Promise(resolve=>probe.releaseFresh=resolve);
      probe.finish=()=>{
        api.invoke=invoke;
        probe.releaseOld();
        probe.releaseFresh();
        delete window.revisionProbe;
      };
      api.invoke=async(command,args)=>{
        const reply=await invoke(command,args);
        if(command==='control'){
          if(args.request.op==='steer')probe.saved=true;
          if(args.request.op==='status'){
            if(probe.saved){probe.fresh=true;await fresh;}
            else{probe.old=true;await old;}
          }
        }
        return reply;
      };
    });
    try {
      await page.waitForFunction(()=>window.revisionProbe.old,null,{timeout:15000});
      const submit=dialog().getByRole('button',{name:'Save revision',exact:true});
      await submit.click();
      await page.waitForFunction(()=>window.revisionProbe.saved);
      await page.evaluate(()=>window.revisionProbe.releaseOld());
      await page.waitForFunction(()=>window.revisionProbe.fresh);
      assert(await dialog().isVisible());
      assert(await submit.isDisabled());
    } finally {
      await page.evaluate(()=>window.revisionProbe.finish());
    }
    await dialog().waitFor({state:'hidden'});
  }else await save('Save revision');
  await click('Define tasks');
  await dialog().getByText(revisedOutcome,{exact:true}).waitFor();
  assert.equal(await dialog().getByText(/This objective changed while you were editing/).count(),0);
  await field('Acceptance criteria','Include a map and stop list.');
  await save('Add to board');
  await navigate('Control center');
  await click('Save backup…');
  await page.getByText('Saved sample.kithrail-db').waitFor();
  const db=await readFile(join(root,'sample.kithrail-db'));
  assert(!db.includes('Juniper Rail') && !db.includes('SQLite format') && db.length>4096);
  await click('Recovery key');
  await click('Export private key…');
  await page.getByText('Saved sample.kithrail-key').waitFor();
  assert.deepEqual(await readFile(join(root,'key')),await readFile(join(root,'sample.kithrail-key')));
  await click('Verify backup and key…');
  await page.getByText(/Verified sample.kithrail-db.*1 project.*This device/).waitFor();
  await click('Pause project');
  await button('Resume project').waitFor();
  await click('All owned projects');
  await dialog().getByLabel('I confirm the scope of this change').check();
  await save('Apply to owned projects');
  await button('Clear project pause').waitFor();
  const paused=(await rpc({op:'status'})).view;
  assert(paused.organization_paused&&paused.project_paused&&paused.paused);
  await click('All owned projects');
  await dialog().getByRole('button',{name:'Resume',exact:true}).click();
  await dialog().getByLabel('I confirm the scope of this change').check();
  await save('Apply to owned projects');
  await button('Resume project').waitFor();
  const stillHeld=(await rpc({op:'status'})).view;
  assert(!stillHeld.organization_paused&&stillHeld.project_paused&&stillHeld.paused);
  await click('Resume project');
  await click('Edit limits');
  await dialog().getByLabel('Concurrent jobs').fill('2');
  const idleTests=dialog().getByLabel('Automatic tests per 24 hours');
  assert.equal(await idleTests.inputValue(),'0');
  await idleTests.clear();
  assert(await idleTests.evaluate(el=>el.validity.valueMissing));
  await idleTests.fill('25');
  assert(await idleTests.evaluate(el=>el.validity.rangeOverflow));
  await idleTests.fill('3');
  for (const provider of ['Codex','Claude','Cursor','Local']) {
    const input=dialog().getByLabel(provider+' agents',{exact:true});
    assert.equal(await input.inputValue(),'1');
    const minimum=provider==='Local'?1:0;
    assert.equal(await input.getAttribute('min'),String(minimum));
    await input.fill(String(minimum-1));
    assert.equal(await input.evaluate(el=>el.validity.rangeUnderflow),true);
    await input.fill(String(minimum));
    assert.equal(await input.evaluate(el=>el.validity.valid),true);
    await input.fill('17');
    assert.equal(await input.evaluate(el=>el.validity.rangeOverflow),true);
    await input.fill(provider==='Codex'?'2':provider==='Claude'?'3':'1');
  }
  await dialog().getByText(/Raise Concurrent jobs/).waitFor();
  await dialog().getByText('Guest and model limits').click();
  if(hostProbe){
    await dialog().getByRole('group',{name:'Linux host limits'}).getByText('128 exceeds 100').waitFor();
    await capture('linux-limits');
  }
  await dialog().getByLabel('Guest processes').fill('96');
  if(hostProbe){
    assert.equal(await dialog().getByText('128 exceeds 100').count(),0);
    await dialog().getByRole('group',{name:'Linux host limits'}).getByText('100',{exact:true}).waitFor();
  }
  await dialog().getByLabel('Turns per attempt or review').fill('11');
  await dialog().getByText('Storage and peer transfers').click();
  await dialog().getByLabel('Artifacts per peer sync').fill('160');
  await save('Save limits');
  const saved=await rpc({op:'status'});
  assert.deepEqual(saved.contribution.provider_slots,{codex:2,claude:3,cursor:1,local:1});
  assert.equal(saved.contribution.slots,2);
  assert.equal(saved.contribution.idle_benchmarks,3);
  assert.deepEqual(saved.idle_test_status,{starts:0,next_slot:null});
  await click('Edit limits');
  assert.equal(await dialog().getByLabel('Automatic tests per 24 hours').inputValue(),'3');
  assert.equal(await dialog().getByLabel('Codex agents',{exact:true}).inputValue(),'2');
  await dialog().getByText('Guest and model limits').click();
  assert.equal(await dialog().getByLabel('Guest processes').inputValue(),'96');
  assert.equal(await dialog().getByLabel('Turns per attempt or review').inputValue(),'11');
  await dialog().getByText('Storage and peer transfers').click();
  assert.equal(await dialog().getByLabel('Artifacts per peer sync').inputValue(),'160');
  await save('Save limits');
  for(const name of ['Workforce','Projects','Task board','Reviews','Intelligence','Resources','Memory','Communications','Control center','Organization']){
    await navigate(name);await fit();
    await page.setViewportSize({width:900,height:650});await fit();
    await page.setViewportSize({width:1440,height:940});
  }
  for(const [sample,text,thermal,reading] of [
    [null,'No idle reading',{thermal_pending:true,temperature:48},'Waiting for a reading'],
    [269,'5m 31s more without input',{thermal_pending:false,temperature:null},'No sensor reported'],
    [599,'1 second more without input',{thermal_pending:false,temperature:52},'52 °C']
  ]){
    idleProbe=sample;
    thermalProbe={total_mib:16384,free_mib:8192,hot:false,...thermal};
    await page.reload();await heading('Organization');await navigate('Resources');
    await page.getByText(text,{exact:false}).waitFor();
    await page.getByText(reading,{exact:true}).waitFor();
    assert.equal(await page.getByText('48 °C',{exact:true}).count(),0);
    await fit();
    if(sample===269)await capture('idle');
  }
  idleProbe=undefined;
  thermalProbe=undefined;
  await page.reload();await heading('Organization');
  if(process.env.KITHRAIL_TEST_LIMITS==='1'){
    for(const [mode,text] of [['sync','at least 9 MiB per sync'],['disabled','Artifact transfers are paused'],
            ['minute','at least 9 MiB in a single minute'],
            ['minute-exact','The largest artifact and its request need at least 9 MiB in a single minute'],
            ['window','Waiting for space in this computer’s rolling peer allowance'],
            ['clock','A recorded transfer is ahead of this computer’s clock'],
            ['quota','at least 9 MiB of total capacity'],['disk','Free space on the disk containing this profile']]){
      transferProbe=mode;
      await page.reload();await heading('Organization');await navigate('Resources');
      await page.getByText(text,{exact:false}).waitFor();
      await page.getByText('Last project sync finished in 5.3s',{exact:true}).waitFor();
      if(mode==='minute'||mode==='minute-exact')await page.getByText('Review Device budgets in Control center.',{exact:false}).waitFor();
      if(mode==='minute-exact'){
        await page.getByText('Sync records and other transfers can raise that minimum.',{exact:false}).waitFor();
        assert.equal(await page.getByText('Waiting for space in this computer’s rolling peer allowance',{exact:false}).count(),0);
      }
      if(mode==='window')await page.getByText('8.0 MiB remains for all peers.',{exact:false}).waitFor();
      if(mode==='clock')assert.equal(await page.getByText('Waiting for space in this computer’s rolling peer allowance',{exact:false}).count(),0);
      const recovered=mode==='disk'?'2 interrupted syncs':'1 interrupted sync';
      await page.getByText('Recovered '+recovered+' for this project since startup',{exact:true}).waitFor();
      if(hostProbe){
        await page.getByText('Host memory free',{exact:true}).waitFor();
        await page.getByText('All tasks 1.25%',{exact:true}).waitFor();
        assert.equal(await page.getByText('macOS reported memory pressure',{exact:false}).count(),0);
        if(mode==='disabled')await page.getByText('Linux could not read the service memory limits',{exact:false}).waitFor();
        else {
          await page.getByText('Linux service limit',{exact:true}).waitFor();
          await page.getByText(mode==='disk'?'The Linux service has used its available memory':'Linux reports that tasks are stalled',{exact:false}).waitFor();
        }
      }
      if(mode==='clock'){
        await navigate('Control center');
        await page.getByText('Reserved for the recorded day',{exact:true}).waitFor();
        await page.getByText('The clock is earlier than a recorded electricity reservation.',{exact:false}).waitFor();
        await page.getByText('Peer synchronization is waiting for the clock',{exact:false}).waitFor();
        assert.equal(await page.getByText('Compute paused until the next allowance',{exact:false}).count(),0);
      }
      if(mode==='disk'){
        if(hostProbe)await page.getByText('Reserved for this job · 512.0 MiB memory · 1.0 GiB disk').waitFor();
        if(hostProbe)await page.getByText('VM transfers · 12.0 MiB of 16.0 MiB · 10 source files').waitFor();
        if(hostProbe)await page.getByText('Generating · 1 CPU thread · First text in 15.2 s · 32 B',{exact:true}).waitFor();
        await capture('disk-pressure');
        if(hostProbe){
          await navigate('Intelligence');
          await page.getByText('25 acceptances per 100 calls',{exact:true}).click();
          await page.getByText('12.5 correct reviews per 100 calls',{exact:true}).click();
          await page.getByText('Accepted / assessed attempts',{exact:true}).waitFor();
          await page.getByText('Correct / assessed reviews',{exact:true}).waitFor();
          await page.getByText('Some calls lack token counts.',{exact:false}).waitFor();
          assert.equal(await page.getByText('Tokens per correct review',{exact:true}).count(),0);
          assert.equal(await page.locator('.call dd').getByText('400',{exact:true}).count(),1);
          await fit();
          await capture('work-per-call');
          await page.getByText('Defective changes approved · 1 of 2',{exact:true}).waitFor();
          await page.getByText('Confirmed by independent rerun · 3',{exact:true}).waitFor();
          await page.getByText('Flawed changes approved · 1 of 1',{exact:true}).waitFor();
          const edits=page.getByRole('region',{name:'Rust edit results'});
          await edits.getByText('2 of 3 exact',{exact:true}).waitFor();
          await edits.getByText('1 of 3 exact',{exact:true}).waitFor();
          assert(await page.getByRole('button',{name:'Retest Rust edits'}).isDisabled());
          await edits.getByText('Inspect six sample edits',{exact:true}).click();
          await edits.getByText('Unchanged',{exact:true}).waitFor();
          await edits.getByText('Different edit',{exact:true}).waitFor();
          await edits.getByText('Invalid response',{exact:true}).waitFor();
          await edits.getByText('Test conditions',{exact:true}).click();
          await edits.getByText('ac'.repeat(32),{exact:true}).waitFor();
          await fit();
          await edits.getByText('Inspect six sample edits',{exact:true}).click();
          const review=page.locator('.review-measurement');
          await review.getByText('This result lowers the model’s local review ranking.',{exact:false}).waitFor();
          await review.getByText('Vote weights stay unchanged.',{exact:false}).waitFor();
          await review.getByText('Test conditions',{exact:true}).click();
          await review.getByText('Linux x86-64 · CPU · 2 threads',{exact:true}).waitFor();
          for(const pair of ['1d','ef','ae'])await review.getByText(pair.repeat(32),{exact:true}).waitFor();
          await fit();
          await capture('review-conditions');
          assert(await page.getByRole('button',{name:'Retest reviewer'}).isDisabled());
          await page.getByText('Inspect sample decisions',{exact:true}).click();
          await page.getByText('Approved · Expected rejection',{exact:true}).waitFor();
          await page.getByText('Reviewer’s explanation',{exact:true}).first().click();
          await page.getByText('<b>Untrusted sample</b>',{exact:true}).waitFor();
          await capture('review-calibration');
        }
      }
      await fit();
      await page.setViewportSize({width:900,height:650});await fit();
      await page.setViewportSize({width:1440,height:940});
    }
    transferProbe=null;
    await page.reload();await heading('Organization');
  }
  await click('Stop local');
  await page.getByText('Local work stopped.',{exact:false}).waitFor();

  // Submit each request separately. A duplicate stays editable and the next
  // request cannot accidentally inherit critical priority from this one.
  await navigate('Organization');
  await click('New objective');
  const another='Submit and add another';
  const incoming='Recover the missing stop on the night train';
  const following='Document the Sunday timetable';
  await dialog().getByText('Juniper Rail',{exact:true}).waitFor();
  assert(await button(another).isDisabled());
  await field('Desired outcome',incoming);
  await dialog().getByLabel('Priority').selectOption('critical');
  await page.setViewportSize({width:900,height:650});
  assert(await dialog().evaluate(el=>el.scrollWidth<=el.clientWidth&&el.querySelector('.modal-body').scrollWidth<=el.querySelector('.modal-body').clientWidth));
  await click(another);
  await dialog().getByText('Objective submitted',{exact:true}).waitFor();
  await page.waitForFunction(()=>document.activeElement?.matches('dialog textarea'));
  const outcome=dialog().getByLabel('Desired outcome');
  assert.equal(await outcome.inputValue(),'');
  assert.equal(await dialog().getByLabel('Priority').inputValue(),'directed');
  await field('Desired outcome',incoming);
  await click(another);
  await dialog().getByRole('alert').waitFor();
  assert.equal(await outcome.inputValue(),incoming);
  await field('Desired outcome',following);
  await save('Submit objective');
  await page.setViewportSize({width:1440,height:940});
  const before=await rpc({op:'status'});
  const backlog=Object.values(before.view.objectives);
  assert.equal(before.view.project,initial.view.project);
  assert.deepEqual(backlog.filter(o=>o.title===incoming).map(o=>o.priority),['critical']);
  assert.deepEqual(backlog.filter(o=>o.title===following).map(o=>o.priority),['directed']);
  assert.equal(before.contribution.enabled,false);
  assert.equal(before.contribution.slots,2);
  assert.equal(before.view.paused,false);
  assert.equal(before.view.messages.length,guidance?4:3);
  if(guidance)assert.equal(before.view.messages[3].text,guidance);
  assert.equal(before.view.messages[2].reply_to,before.view.messages[1].id);
  assert.equal(before.view.messages[2].round,0);
  assert.equal(Object.keys(before.view.knowledge).length,1);
  assert.equal(Object.values(before.states).filter(s=>s==='superseded').length,2);
  await page.reload();await heading('Organization');
  await page.getByText('Define local lines before adding express services',{exact:true}).waitFor();
  await stop();
  assert.deepEqual(await start(),device);
  const after=await rpc({op:'status'});
  assert.deepEqual(before.view,after.view);
  if(guidance){
    const historic=await rpc({op:'status',project:initial.view.project,focus:linkedTask});
    assert.equal(historic.states[linkedTask],'superseded');
    assert.equal(historic.task_guidance,null);
  }

  const project=after.view.project;
  // Disposable, offline ledger only. No provider login, API, credit or real account.
  execFileSync(binary,['--home',home,'--key-file',join(root,'key'),'account','included','cursor','ui-test',
    '--calls','20','--hours','2','--confirm-overages-disabled'],{cwd:root});
  await page.reload();await heading('Organization');await navigate('Resources');
  await click('Account history');
  await dialog().getByText('20 calls · $0.00 limit',{exact:true}).waitFor();
  await dialog().getByText('Access authorized',{exact:true}).waitFor();
  await capture('ledger');
  await click('Withdraw account access');
  await save('Confirm withdrawal');
  const localAccount=await rpc({op:'account',account:'ui-test'});
  assert.equal(localAccount.authorization,null);
  assert.equal(localAccount.allowance.capacity,20);
  await click('Account history');
  await dialog().getByText('Access withdrawn',{exact:true}).waitFor();
  await click('Close');
  await rpc({op:'message',project,channel:'project',text:'First dispatch plan'});
  for(let i=0;i<65;i++){
    const note={title:'Decision '+i,text:'Documentation for service '+i,evidence:[],alternatives:[],links:[]};
    await rpc({op:'note',project,note});
  }
  for(let i=0;i<18;i++)await rpc({op:'message',project,channel:'organization',text:'Longer message '+i+' '+('x'.repeat(61000))});
  await rpc({op:'message',project,channel:'project',text:'Latest dispatch plan'});
  const bounded=await rpc({op:'status',project});
  assert.equal(bounded.earlier_messages,true);
  assert.equal(bounded.earlier_notes,true);
  assert.equal(Object.keys(bounded.view.knowledge).length,64);
  assert.equal(bounded.decision_count,66);
  assert.deepEqual(Object.values(bounded.decision_limits),[{status:'historical',reason:'The objective was revised'}]);
  assert.match(bounded.decision_digest,/^[a-f0-9]{64}$/);
  assert(Buffer.byteLength(JSON.stringify(bounded.view.messages))<=1024*1024);
  assert(!bounded.view.messages.some(m=>m.text==='First dispatch plan'));
  await page.reload();await heading('Organization');
  await navigate('Communications');
  await page.getByText('Latest dispatch plan',{exact:true}).waitFor();
  await click('Load earlier messages');
  await page.getByText('First dispatch plan',{exact:true}).waitFor();
  await navigate('Memory');
  await page.getByText('64 of 66 decisions',{exact:true}).waitFor();
  await click('Load earlier decisions');
  await page.getByText('66 of 66 decisions',{exact:true}).waitFor();
  await page.getByText('Historical · The objective was revised',{exact:true}).waitFor();
  await page.getByText('Route graph',{exact:true}).first().click();
  await dialog().getByText('Use a directed acyclic graph for this test timetable.').waitFor();
  await dialog().getByText('Historical decision',{exact:true}).waitFor();
  await click('Close');
  await page.getByLabel('Search project memory').fill('route');
  await page.getByText('Check the route graph for duplicate stops.',{exact:true}).waitFor();
  await click('Decisions only');
  await page.getByText('Historical · The objective was revised',{exact:true}).waitFor();
  assert.equal(await page.getByText('Check the route graph for duplicate stops.',{exact:true}).count(),0);
  await page.getByLabel('Search project memory').fill('acyclic');
  await page.getByText('Route graph',{exact:true}).first().click();
  await dialog().getByText('Use a directed acyclic graph for this test timetable.').waitFor();
  await dialog().getByText('Historical decision',{exact:true}).waitFor();
  await capture('decision-history');
  await click('Close');
  await navigate('Organization');

  // Keep the summary small while preserving all acceptance criteria on open.
  for (let batch=0;batch<2;batch++){
    const {objective}=await rpc({op:'objective',project,title:'Locate stops '+batch});
    const tasks=Array.from({length:16},(_,i)=>({
      key:'stop'+i,title:'Stop '+batch+'-'+i,domain:'design',
      criteria:['Check stop number '+batch+'-'+i,...Array.from({length:20},(_,n)=>'Map '+n+' '+'span '.repeat(375))],
    }));
    await rpc({op:'plan',project,objective,revision:1,tasks});
  }
  const summary=await rpc({op:'status',project});
  assert.equal(summary.compact,true);
  assert(Object.values(summary.view.tasks).every(t=>t.work.criteria.length===0));
  await page.reload();await heading('Organization');await navigate('Task board');
  for (const label of ['0-0','1-15']){
    await page.getByText('Stop '+label,{exact:true}).first().click();
    await dialog().getByText('Check stop number '+label,{exact:true}).waitFor();
    await click('Close');
  }
  await navigate('Organization');

  // One disposable checkout, including a private field and an uncommitted edit.
  const checkout=join(root,'timetable');
  await mkdir(checkout);
  function git(...args) {
    return execFileSync('/usr/bin/git',['-c','user.name=Test','-c','user.email=local@example.invalid',
       '-c','core.hooksPath=/dev/null','-c','commit.gpgSign=false',...args],{cwd:checkout,
       env:{PATH:'/usr/bin:/bin',HOME:root,GIT_CONFIG_NOSYSTEM:'1'},encoding:'utf8'}).trim();
  }
  git('init','-q','-b','work/rail');
  if(process.env.KITHRAIL_TEST_ACCESS!=='1'){
    git('remote','add','origin','https://name:fixture-secret@github.com/private/rail.git');
  }
  await writeFile(join(checkout,'links.sh'),'echo train\n');
  await writeFile(join(checkout,'.env'),'fixture-secret');
  await writeFile(join(checkout,'Cargo.lock'),`version = 4
[[package]]
name = "itoa"
version = "1.0.19"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3bd1574e617a9a6c1f8f8181bd7e841e1f20e4277607ef28945765188d6284d4"
`);
  if(process.env.KITHRAIL_TEST_ACCESS==='1'){
    await mkdir(join(checkout,'src'));
    for(const name of ['config.py','test.py','scratch.py','.env']){
      await writeFile(join(checkout,'src',name),'private-unread-content');
    }
    git('add','src');
  }
  git('add','links.sh','.env','Cargo.lock');
  git('commit','-qm','Start');
  const revision=git('rev-parse','HEAD');
  await writeFile(join(checkout,'links.sh'),'unsaved edit');
  await navigate('Projects');
  await click('Create project');
  await click('Git checkout');
  await click('Browse…');
  await button('links.sh').waitFor();
  assert(!/fixture-secret|\.env/.test(await dialog().innerText()));
  await click('links.sh');
  await click('Cargo.lock');
  await field('Writable paths','links.sh');
  await field('Required guest check','sh links.sh');
  await dialog().getByLabel('Require exact output',{exact:true}).check();
  await field('Expected standard output','train');
  await field('Vision','Test a local project in an isolated VM.');
  await capture('checkout');
  if(process.env.KITHRAIL_TEST_ACCESS==='1'){
    const area=dialog().getByRole('region',{name:'Pinned file access'});
    await field('Readable paths','src');
    await field('Writable paths','src');
    await dialog().getByText('Excluded and read-only paths',{exact:true}).click();
    await field('Excluded paths','src/scratc');
    await click('Preview file access');
    await area.getByText(/excluded path missing/).waitFor();
    await field('Excluded paths','src/scratch.py');
    await click('Preview file access');
    await area.getByText(/2 writable/).waitFor();
    assert(!/\.env|scratch\.py|private-unread-content/.test(await area.innerText()));
    await click('Protect src/test.py');
    await area.getByText(/1 writable/).waitFor();
    assert.equal(await dialog().getByLabel('Read-only exceptions').inputValue(),'src/test.py');
    await area.scrollIntoViewIfNeeded();
    await capture('access');
    await area.getByLabel('Writable files only').check();
    await area.getByText('src/test.py',{exact:true}).waitFor({state:'hidden'});
    await area.getByLabel('Find selected files').fill('TEST');
    await click('Find');
    await area.getByText('No matching files.').waitFor();
    await field('Readable paths','links.sh\nCargo.lock');
    await area.getByText(/The selection changed/).waitFor();
    assert(await dialog().getByRole('button',{name:'Create project'}).isDisabled());
    assert(!(await rpc({op:'status'})).projects.some(p=>p.name==='timetable'));
    await field('Writable paths','links.sh');
    await field('Read-only exceptions','');
    await field('Excluded paths','');
    await click('Clear preview');
    await click('Preview file access');
    await area.getByText(/2 readable/).waitFor();
    await area.getByText(/1 writable/).waitFor();
    await field('Expected standard output','train ');
    await area.getByText(/The selection changed/).waitFor();
    assert(await dialog().getByRole('button',{name:'Create project'}).isDisabled());
    await field('Expected standard output','train');
    await area.getByText(/The selection changed/).waitFor({state:'hidden'});
  }
  await save('Create project');
  await page.getByText('timetable',{exact:true}).first().waitFor();
  const imported=(await rpc({op:'status'})).projects.find(p=>p.name==='timetable');
  const local=await rpc({op:'status',project:imported.id});
  const repo=local.view.spec.repos[0];
  assert.equal(repo.remote,'local/timetable');
  assert.equal(repo.branch,'work/rail');
  assert.equal(repo.revision,revision);
  assert.deepEqual(repo.inputs,['links.sh','Cargo.lock']);
  assert.deepEqual(repo.writable,['links.sh']);
  assert.equal(local.view.spec.publish,false);
  assert.equal(local.view.spec.checks[0].expected_stdout,'train');
  await page.getByText('Required standard output',{exact:true}).first().waitFor();
  await page.locator('pre.guest-command').filter({hasText:/^train$/}).first().waitFor();
  assert(local.enrolled && !local.contribution.enabled);
  assert(!JSON.stringify(local.view).includes(root));
  assert(!JSON.stringify(local).includes('fixture-secret'));
  assert.equal(await readFile(join(checkout,'links.sh'),'utf8'),'unsaved edit');
  await capture('imported');
  if(process.env.KITHRAIL_TEST_ACCESS==='1'){
    assert.equal(git('remote'),'');
    const panel=page.locator('section.continuous');
    await panel.getByRole('button',{name:'Choose sources'}).click();
    const source=panel.getByLabel('Public GitHub issues');
    assert.equal(await source.inputValue(),'');
    await panel.getByText(/review follow-ups work without GitHub/).waitFor();
    await source.selectOption(repo.name);
    const warning=panel.getByText(/Check the GitHub path before previewing/);
    await warning.waitFor();
    assert((await warning.innerText()).includes(repo.remote));
    assert.equal(intakePreviews.length,0);
    const terms=panel.getByLabel('New issue work on this publisher');
    const review=panel.getByRole('button',{name:'Review issue holds…'});
    assert.equal(await terms.inputValue(),'');
    await terms.selectOption('reward');
    await panel.getByText(/Only this publisher waits for a paid permit/).waitFor();
    await panel.getByRole('button',{name:'Preview sources'}).click();
    await review.waitFor();
    await terms.selectOption('funded');
    await review.waitFor({state:'hidden'});
    await panel.getByRole('button',{name:'Preview sources'}).click();
    await review.click();
    await source.selectOption('');
    assert.deepEqual(heldPreviews.map(p=>p.request.issue_hold),['reward','funded']);
    assert.deepEqual(heldReviews,[{...heldPreviews[1].request,project:imported.id,device:local.device.id,
      expected:'b'.repeat(64),spec:local.spec_hash,revision:local.intake.revision}]);
    assert.deepEqual((await rpc({op:'status',project:imported.id})).intake,local.intake);
    await warning.waitFor({state:'hidden'});
    await panel.getByRole('button',{name:'Preview sources'}).click();
    await panel.getByRole('button',{name:'Enable continuous work'}).waitFor();
    assert.equal(intakePreviews.length,1);
    assert.equal(intakePreviews[0].project,imported.id);
    assert.equal(intakePreviews[0].request.follow_ups,true);
    assert.equal(intakePreviews[0].request.issue_hold,undefined);
    await panel.getByRole('button',{name:'Cancel'}).click();
    const after=await rpc({op:'status',project:imported.id});
    assert.deepEqual(after.intake,local.intake);
    assert(!after.contribution.enabled);
    intakeProbe=imported.id;
    await panel.getByText('7 skipped',{exact:true}).waitFor({timeout:13000});
    await panel.getByText(/#11, #15 · Shorten the title/).waitFor();
    await panel.getByText(/#12 · Use a clear/).waitFor();
    await panel.getByText(/#13 · Reserved work/).waitFor();
    await panel.getByText(/2 · Already known/).waitFor();
    await panel.getByText(/1 · Could not verify the issue/).waitFor();
    await panel.getByText(/Issue intake resumes when a slot opens/).waitFor();
    await panel.getByText(/New issues require external funding on this publisher/).waitFor();
    intakeProbe=null;
    await panel.getByText('7 skipped',{exact:true}).waitFor({state:'hidden',timeout:13000});
    assert.deepEqual((await rpc({op:'status',project:imported.id})).intake,local.intake);
    assert.equal(intakePreviews.length,1);
  }
  if(process.env.KITHRAIL_TEST_LIMITS==='1'){
    partialProbe=imported.id;
    await navigate('Projects');
    const stage=page.getByText('Stopped during · check 2 of 2 · large import');
    await stage.waitFor({timeout:13000});
    await page.getByText('1 of 2 results saved to this computer.').waitFor();
    await page.getByText('Incomplete',{exact:true}).waitFor();
    assert.equal(await page.getByRole('progressbar',{name:'VM file transfers'}).getAttribute('value'),String(8*1048576));
    await page.locator('summary').filter({hasText:'Passed · 22 ms'}).click();
    await page.getByText('8 KiB transferred during this check').waitFor();
    await page.getByText('Saved local transcript').waitFor();
    await fit();
    await capture('partial-baseline');
    await page.setViewportSize({width:900,height:650});await fit();
    await page.setViewportSize({width:1440,height:940});
    await click('Review guest limits');
    await dialog().getByText('Guest and model limits',{exact:true}).waitFor();
    await click('Cancel');
    assert.equal(await button('Draft objective').count(),0);
    partialProbe=null;
    failedProbe={project:imported.id,key:'d'.repeat(64)};
    await stage.waitFor({state:'hidden',timeout:13000});
    const failed=page.locator('summary').filter({hasText:'Failed · 42 ms'});
    await failed.waitFor();
    if(!await button('Draft objective').isVisible())await failed.click();
    await click('Draft objective');
    const outcome=dialog().getByLabel('Desired outcome');
    const draft=await outcome.inputValue();
    assert(draft.includes(revision)&&draft.includes(repo.name)&&draft.includes(local.view.spec.checks[0].name));
    assert(!/private-|links\.sh|Users|fixture-secret/.test(draft));
    await dialog().getByText(/leaves out local logs/).waitFor();
    await capture('baseline-objective');
    await outcome.fill('Keep these edits while the baseline changes.');
    failedProbe.key='b'.repeat(64);
    await dialog().getByText(/The baseline or project changed/).waitFor({timeout:13000});
    assert.equal(await outcome.inputValue(),'Keep these edits while the baseline changes.');
    assert(await button('Submit objective').isDisabled());
    assert.equal(await button('Submit and add another').count(),0);
    await click('Cancel');
    failedProbe=null;
    await failed.waitFor({state:'hidden',timeout:13000});
    assert.equal((await rpc({op:'status',project:imported.id})).baseline,null);
  }
  await navigate('Communications');
  await page.locator('.rooms').getByRole('button',{name:'Organization',exact:true}).click();
  await click('Announce to all');
  await dialog().getByText(/Juniper Rail/).first().waitFor();
  await dialog().getByText(/timetable/).first().waitFor();
  const message='Timetable maintenance is scheduled for Friday.';
  await field('Announcement',message);
  assert(await button('Send announcement').isDisabled());
  await dialog().getByLabel('I reviewed the message and all recipient projects').check();
  await capture('announcement');
  await save('Send announcement');
  await page.getByText('Signed owner announcement').waitFor();
  for(const id of [project,imported.id]){
    const result=await rpc({op:'thread',project:id,channel:'organization'});
    assert(result.items.some(m=>m.announcement&&m.text===message));
  }
  await navigate('Projects');
  if(process.env.KITHRAIL_TEST_SHARE==='1'){
    await click('Share inputs');
    const preview=dialog();
    await preview.getByText('timetable/links.sh',{exact:true}).waitFor();
    await preview.getByText('timetable/Cargo.lock',{exact:true}).waitFor();
    assert(!/fixture-secret|\.env|unsaved edit/.test(await preview.innerText()));
    assert(!(await rpc({op:'status',project:imported.id})).view.snapshot);
    assert(await button('Share snapshot').isDisabled());
    await capture('share');
    await preview.getByLabel('Filter file list').fill('LINKS');
    await preview.getByRole('button',{name:'Find',exact:true}).click();
    await preview.getByText(/1 matching file/).waitFor();
    assert.equal(await preview.getByText('timetable/Cargo.lock',{exact:true}).count(),0);
    assert(await button('Share snapshot').isDisabled());
    await preview.getByLabel('Share all 2 committed files with this project').check();
    await capture('filtered-share');
    await save('Share snapshot');
    const afterShare=(await rpc({op:'status',project:imported.id})).view.snapshot;
    assert(afterShare&&afterShare.spec===local.spec_hash);
    assert.equal(afterShare.bytes,Number(git('cat-file','-s',revision+':links.sh'))+Number(git('cat-file','-s',revision+':Cargo.lock')));
  }
  await page.getByText('Publication settings',{exact:true}).click();
  await page.getByText('Local GitHub App grant',{exact:true}).waitFor();
  const pub=JSON.parse(execFileSync(binary,['--home',home,'--key-file',join(root,'key'),'publisher','show',imported.id],{cwd:root,encoding:'utf8'}));
  assert(pub.designated_here&&!pub.policy_enabled&&!pub.project_enabled&&!pub.local);
  assert.equal(pub.state,local.publication.state);
  assert.equal(pub.route.mode,'proposal');
  assert.deepEqual(pub.route,local.publication.route);
  await page.getByText(/Automatic merges require an updated project specification/).first().waitFor();
  assert.equal(await button('Withdraw local publication').count(),0);
  await page.getByText('Publication settings',{exact:true}).click();
  await click('Setup guide');
  await dialog().getByText('Test the pinned inputs').waitFor();
  await capture('guide');
  await dialog().getByText('Approve the environment').click();
  await dialog().getByText('Set up this computer').waitFor();
  await click('Cancel');
  await click('Prepare Rust dependencies');
  await click('Review packages locally');
  await dialog().getByText('1 pinned package · 0 cached').waitFor();
  await dialog().locator('summary').filter({hasText:'itoa'}).click();
  await dialog().getByText(/3bd1574e617a9a6c/).waitFor();
  assert(await button('Prepare registry').isDisabled());
  await capture('cargo');
  await dialog().getByRole('checkbox',{name:/Allow this one-time/}).check();
  assert(await button('Prepare registry').isEnabled());
  await click('Cancel');
  assert(!(await rpc({op:'status',project:imported.id})).cargo);
  await click('Set up environment');
  assert(await dialog().getByLabel('Run required candidate checks on this computer').isChecked());
  await dialog().getByText('Guest checks · 1',{exact:true}).click();
  await dialog().getByText('/bin/sh -ec sh links.sh',{exact:true}).waitFor();
  const consent=dialog().getByLabel(/Allow local generation and automatic VM work/);
  assert.equal(await consent.isChecked(),false);
  await dialog().getByText(/All projects wait for 10 minutes without input/).waitFor();
  await approveActivation('Save environment');
  await capture('environment');
  await consent.check();
  assert(!await activation().isChecked());
  assert(await button('Save environment').isDisabled());
  await dialog().getByText(/This applies to every project on this computer/).waitFor();
  await click('Cancel');
  assert.equal((await rpc({op:'status',project:imported.id})).contribution.idle_seconds,600);
  await assert.rejects(rpc({op:'setup_environment',project:imported.id,validation:true,approved_spec:'stale'}),/project changed/);
  assert(!(await rpc({op:'status',project:imported.id})).validation);
  await navigate('Workforce');
  await click('Connect provider');
  await dialog().getByText(/does not allow this provider/).waitFor();
  assert.equal(await dialog().getByRole('button',{name:'Check connection and list models'}).count(),0);
  await click('Claude');
  await dialog().getByRole('button',{name:'Review provider permissions'}).waitFor();
  assert.equal(await button('Sign in with Claude Code').count(),0);
  assert.equal(await button('Check subscription').count(),0);
  await capture('provider-restricted');
  await click('Close');
  // The form freezes its recommendation at the click. Free disk space and
  // memory can change between that sample and a later independent RPC.
  async function openTeam(label,project){
    const trigger=button(label).first();
    await trigger.evaluate(node=>{
      window.openedTeam=null;
      node.addEventListener('click',()=>{
        window.openedTeam=structuredClone(window.currentTeam);
      },{capture:true,once:true});
    });
    await trigger.click();
    const snapshot=await page.evaluate(()=>window.openedTeam);
    assert.equal(snapshot?.project,project);
    return snapshot;
  }
  const offered=await openTeam('Find models for my team',imported.id);
  assert(await button('Local team').evaluate(b=>b.classList.contains('selected')));
  await dialog().getByText('Recommended here',{exact:true}).waitFor();
  await capture('team');
  // A package can have a working VM with none, some or all of the team
  // installed. Check the actual catalog independently of the VM test flag.
  async function checkTeamConsent(profile){
    const models=profile.local_team.picks.map(p=>p.model);
    assert(models.length>0 && new Set(models).size===models.length);
    const bytes=models.reduce((n,id)=>n+(profile.installed.includes(id)?0:profile.catalog.find(m=>m.name===id).bytes),0);
    assert.equal(bytes,profile.local_team.download_bytes);
    assert.equal(await dialog().getByText(/memory floor · /).count(),models.length);
    assert.equal(await dialog().getByLabel('Review ongoing model discovery after setup').isChecked(),false);
    const supplied=models.filter(id=>profile.installed.includes(id)).length;
    const consent=dialog().getByRole('checkbox',{name:/Download .*Apache/});
    assert.equal(await dialog().getByText('Installed',{exact:true}).count(),supplied);
    await approveActivation('Enable local team');
    if(supplied===models.length){
      assert.equal(await consent.count(),0);
      assert(await button('Enable local team').isEnabled());
    }else{
      assert.equal(await consent.count(),1);
      assert.equal(await consent.isChecked(),false);
      assert(await consent.evaluate(node=>node.required && !node.checkValidity()));
    }
  }
  await checkTeamConsent(offered);
  // An approval for the recommended team cannot silently switch to one
  // model. Neither selection is sent to the daemon in this display case.
  await click('One model');
  await approveActivation('Enable local work');
  await click('Local team');
  assert(!await activation().isChecked());
  assert(await button('Enable local team').isDisabled());
  await click('Cancel');
  const afterwards=await rpc({op:'status',project:imported.id});
  assert(!afterwards.bindings.length && !afterwards.contribution.enabled);
  await navigate('Projects');
  await click('Compare local commits');
  await dialog().getByText('All pinned revisions match the local branches.').waitFor();
  assert.equal(await button('Pin local commits').count(),0);
  await click('Close');
  await writeFile(join(checkout,'links.sh'),'echo station\n');
  await writeFile(join(checkout,'.env'),'private revision secret');
  git('add','links.sh','.env');
  git('commit','-qm','Add a station in a disposable fixture');
  await writeFile(join(checkout,'links.sh'),'unsaved edit');
  await click('Compare local commits');
  await dialog().getByText('timetable/links.sh',{exact:true}).waitFor();
  assert(!/private revision secret|fixture-secret|\.env|unsaved edit/.test(await dialog().innerText()));
  assert(await button('Pin local commits').isDisabled());
  await dialog().getByLabel(/I reviewed the commits/).check();
  await capture('commit-preview');
  git('commit','-q','--allow-empty','-m','Moved during review');
  const nextRevision=git('rev-parse','HEAD');
  await click('Pin local commits');
  await dialog().getByText(/local branches moved/).waitFor();
  assert.equal((await rpc({op:'status',project:imported.id})).spec_hash,local.spec_hash);
  await click('Compare again');
  await dialog().getByText(nextRevision,{exact:true}).waitFor();
  assert(await button('Pin local commits').isDisabled());
  await dialog().getByLabel(/I reviewed the commits/).check();
  await save('Pin local commits');
  const updated=await rpc({op:'status',project:imported.id});
  assert(updated.assigned && !updated.enrolled && !updated.contribution.enabled);
  assert.equal(updated.view.spec.repos[0].revision,nextRevision);
  assert(!updated.view.snapshot && !Object.keys(updated.view.candidates).length);
  assert.equal(git('rev-parse','HEAD'),nextRevision);
  assert(!JSON.stringify(updated.view).includes(root));
  await click('Withdraw this computer');
  await save('Withdraw this computer');
  await page.getByText(/Sync only/).first().waitFor();
  const detached=await rpc({op:'status',project:imported.id});
  assert(!detached.assigned && !detached.enrolled && !detached.contribution.enabled);
  assert.equal(detached.view.spec.repos[0].revision,nextRevision);
  assert.equal(await readFile(join(checkout,'links.sh'),'utf8'),'unsaved edit');
  const other=detached.health.arch==='x86_64'?'aarch64':'x86_64';
  await rpc({op:'update_project',project:imported.id,expected:detached.spec_hash,spec:{...detached.view.spec,architecture:other,
    min_disk_mib:65536,guest_requirements:{transfer_mib:32768},toolchains:{...detached.view.spec.toolchains,missing:'1.99.1'}}});
  const shortfalls=await rpc({op:'status',project:imported.id});
  assert.equal(shortfalls.limits_hash,detached.limits_hash);
  assert(shortfalls.guest_gaps.some(g=>g.kind==='architecture'&&g.detail.includes(other)));
  assert(shortfalls.guest_gaps.some(g=>g.kind==='limit'&&g.detail.includes('32768 MiB')));
  assert(shortfalls.guest_gaps.some(g=>g.kind==='toolchain'&&g.detail.includes('1.99.1 missing')));
  await click('Setup guide');
  await dialog().getByText('Validation on a trusted peer').waitFor({timeout:10000});
  await dialog().getByText('Connect models').click();
  await dialog().getByText(/This computer can still plan/).waitFor();
  await dialog().getByText(/File transfers · 32768 MiB/).waitFor();
  assert(await dialog().getByRole('button',{name:'Local team',exact:true}).isEnabled());
  await dialog().getByText(/Compatible peers handle implementation and validation/).waitFor();
  assert.equal(await dialog().getByLabel('Run required candidate checks on this computer').count(),0);
  await capture('guest-requirements');
  await dialog().getByRole('button',{name:'Review guest limits'}).click();
  assert.equal(await dialog().getByLabel('Guest file transfers · MiB').inputValue(),String(detached.resource_limits.guest.transfer_mib));
  const limitsHeading=dialog().getByText('Guest and model limits',{exact:true});
  assert(await limitsHeading.evaluate(e=>e===document.activeElement));
  await dialog().getByText(/File transfers · 32768 MiB required · Below minimum/).waitFor();
  if(hostProbe)await dialog().getByText(/Writable disk · 65536 MiB required · Above host maximum/).waitFor();
  await capture('guest-limits-jump');
  await dialog().getByLabel('Guest file transfers · MiB').fill('32768');
  await dialog().getByText(/File transfers · 32768 MiB required · Meets minimum/).waitFor();
  await fit();
  await click('Cancel');
  assert.equal((await rpc({op:'status',project:imported.id})).limits_hash,detached.limits_hash);
  await navigate('Organization');
  await page.getByText('This project needs a different environment').waitFor();
  await fit();
  await click('Review environment');
  await heading('Projects');
  await navigate('Resources');
  await button('Review environment').waitFor();
  await page.setViewportSize({width:1440,height:940});
  await navigate('Projects');
  await click('Create project');
  await dialog().getByText('Try the coding example',{exact:true}).click();
  await save('Create example');
  await page.getByText('Boarding rule exercise',{exact:true}).waitFor();
  await capture('example');
  const example=(await rpc({op:'status'})).projects.find(p=>p.name==='Valley Express');
  const seeded=await rpc({op:'status',project:example.id});
  assert(seeded.example && seeded.replicated_input && !seeded.contribution.enabled);
  assert.equal(Object.keys(seeded.view.objectives).length,1);
  assert(!seeded.view.spec.publish && !seeded.bindings.length);
  const exampleTeam=await openTeam('Set up local team',example.id);
  if(seeded.guest_gaps?.length){
    assert(!testGuest);
    assert(seeded.guest_gaps.some(g=>g.detail.includes('python3')));
    assert(await button('Local team').isEnabled());
    await dialog().getByText(/Compatible peers handle implementation and validation/).waitFor();
    await dialog().getByText(/python3 · 3.12.16 missing/).waitFor();
  }else{
  assert(await button('Local team').evaluate(b=>b.classList.contains('selected')));
  assert(await dialog().getByLabel('Use the signed shared snapshot').isChecked());
  assert(await dialog().getByLabel('Run required candidate checks on this computer').isChecked());
  await checkTeamConsent(exampleTeam);
  await button('Enable local team').waitFor();
  await capture('example-team');
  }
  await click('Cancel');
  await fit();
  await navigate('Memory');
  await click('Source code');
  await page.getByLabel('Find source definitions').fill('can_board');
  await click('Find definitions');
  await page.getByText('can_board',{exact:true}).waitFor();
  await page.getByText('demo/boarding.py:4',{exact:true}).waitFor();
  await page.locator('pre').filter({hasText:'return train_station == passenger_station and stopped'}).waitFor();
  await fit();
  await capture('source');
  const defs=JSON.parse(execFileSync(binary,['--home',home,'--key-file',join(root,'key'),'symbols',example.id,'can board'],{cwd:root,encoding:'utf8'}));
  assert.equal(defs.items[0].definition.name,'can_board');
  assert.equal(defs.items[0].definition.line,4);
  await assert.rejects(rpc({op:'symbols',project:example.id,spec:'stale',query:'can_board'}),/current pinned/);
  await assert.rejects(rpc({op:'symbols',project:imported.id,query:'can_board'}),/no shared inputs/);
  await click('Project memory');
  await page.getByLabel('Search project memory').waitFor();
  assert.deepEqual(errors,[]);
  console.log('Passed dashboard creation, task graph, discussion, decision, search, revision, pause, limits, stop, encrypted restart, scoped Git import and code search.');
  }
}catch(e){
  if(page){
    console.error((await page.locator('body').innerText().catch(()=>'')).slice(-980));
    await capture('error').catch(()=>{});
  }
  throw e;
}finally{
  await browser?.close();
  await stop();
  await rm(root,{recursive:true,force:true});
}

// A failed test is useful evidence. An interrupted guest may have no check
// transcript at all, so waiting for the rendered result alone can time out.
async function waitForBaseline(state,summary,timeout) {
  const deadline=Date.now()+timeout;
  do {
    const {view,jobs,baseline}=await state();
    if(baseline&&!jobs.some(job=>job.key===view.project+'/baseline')){
      if(baseline.failure)throw Error('Guest check stopped: '+baseline.failure);
      if(!baseline.phase&&await summary.isVisible())return;
    }
    await delay(500);
  } while(Date.now()<deadline);
  throw Error('Timed out waiting for the completed guest check and its dashboard summary');
}

// This is an opt-in, private-profile rehearsal of the same selection that
// the Rust broker tests. By default it stops at the local package preview.
async function schedulerProject(checkout){
  page.setDefaultTimeout(25000);
  const folder=resolve(checkout);
  const source=join(folder,'examples/kithrail-scheduler.json');
  const spec=JSON.parse(await readFile(source,'utf8'));
  assert.equal(spec.publish,false);
  assert.deepEqual(spec.allowed_providers,['local']);
  assert.equal(spec.repos.length,1);
  assert.equal(spec.repos[0].revision,'0'.repeat(40));
  spec.repos[0].revision=await localHead(folder);
  assert.deepEqual(spec.repos[0].writable,['crates/scheduler/tests']);
  assert.deepEqual(spec.dependencies,['kithrail/Cargo.lock']);
  assert.deepEqual(spec.cargo_roots,{'kithrail/Cargo.lock':['kithrail-scheduler']});
  await click('Create project');
  await click('Import ProjectSpec');
  await dialog().locator('input[type=file]').setInputFiles({name:'scheduler.json',mimeType:'application/json',buffer:Buffer.from(JSON.stringify(spec))});
  await page.waitForFunction(()=>document.querySelector('textarea')?.value.includes('"cargo_roots"'));
  assert.deepEqual(JSON.parse(await dialog().getByLabel('ProjectSpec JSON').inputValue()),spec);
  await save('Create project');
  await heading('Projects');
  const [project]=(await rpc({op:'status'})).projects;
  const state=()=>rpc({op:'status',project:project.id});
  const initial=await state();
  assert(!initial.network&&!initial.contribution.enabled&&!initial.cargo);
  assert.deepEqual(initial.view.spec.cargo_roots,spec.cargo_roots);
  assert.equal(initial.package_bytes,0);
  assert.match(initial.cargo_problem,/Prepare Rust dependencies/);
  await navigate('Control center');
  await click('Edit limits');
  await dialog().getByLabel('Enable background contributions').check();
  await dialog().getByText('Guest and model limits').click();
  for(const [label,value] of [['Virtual CPU cores',2],['Guest memory · MiB',2048],
    ['Writable disk · MiB',1536],['Guest lifetime · seconds',900],['Guest file transfers · MiB',128]])
      await field(label,String(value));
  await save('Save limits');
  await navigate('Projects');
  await click('Set up environment');
  await dialog().getByLabel(/^kithrail · /).fill(folder);
  await dialog().getByLabel('Run required candidate checks on this computer').check();
  await dialog().getByText('Guest checks · 1',{exact:true}).click();
  await dialog().getByText('Protected inputs · 5',{exact:true}).waitFor();
  assert.equal(await activation().count(),0);
  await save('Save environment');
  const approved=await state();
  assert.deepEqual(approved.contribution,{...initial.contribution,enabled:true});
  assert(approved.enrolled&&approved.validation&&!approved.vm.compatible);
  assert(!approved.bindings.length&&!approved.accounts.length&&!approved.cargo);
  await assert.rejects(rpc({op:'baseline',project:project.id}),/Prepare Rust dependencies/);
  assert(!(await state()).jobs.length);
  await click('Prepare Rust dependencies');
  await dialog().getByText('kithrail/Cargo.lock',{exact:true}).waitFor();
  await click('Review packages locally');
  await dialog().getByText(/\d+ pinned packages · 0 cached/).waitFor();
  const count=await dialog().locator('.registry details').count();
  assert(count>0&&count<100);
  await dialog().getByLabel('Filter packages').fill('blake3');
  await dialog().getByText(/blake3/).first().click();
  await dialog().locator('.registry code').first().waitFor();
  const preview=await rpc({op:'inspect_cargo',project:project.id,locks:spec.dependencies});
  assert.equal(preview.plan.packages.length,count);
  assert.deepEqual(preview.plan.roots,spec.cargo_roots);
  assert(!preview.plan.packages.some(p=>['tauri','iroh','tokio'].includes(p.name)));
  assert.equal(await dialog().locator('.registry code').innerText(),preview.plan.packages.find(p=>p.name==='blake3').checksum);
  assert(await button('Prepare registry').isDisabled());
  await dialog().getByLabel('Maximum registry download in MiB').fill('64');
  await capture('scheduler-packages');
  assert.equal((await state()).package_bytes,0);
  console.log('Dashboard scoped the scheduler registry to',count,'packages. Missing approval blocked execution.');
  if(process.env.KITHRAIL_TEST_REGISTRY_MIB!=='64'){
    await click('Cancel');
    return;
  }
  await dialog().getByRole('checkbox',{name:/Allow this one-time download/}).check();
  await click('Prepare registry');
  await dialog().waitFor({state:'hidden',timeout:240000});
  const ready=await state();
  assert.equal(ready.cargo.id,preview.id);
  assert(ready.vm.compatible&&!ready.cargo_problem&&!ready.installation);
  assert.equal(ready.cargo.count,count);
  assert(ready.package_bytes>0&&ready.package_bytes<=64*1048576);
  const deadline=Date.now()+240000;
  while(true){
    const {health,blocked}=await state();
    if(health.total_mib&&!health.memory_pressure&&!health.memory_retry_secs&&!health.hot&&
      (!blocked||blocked==='Waiting for inactivity'))break;
    if(Date.now()>deadline)throw Error('Device could not start an isolated scheduler baseline');
    await delay(1000);
  }
  await click('Run baseline checks');
  const summary=page.getByText(/^workspace · (Passed|Failed) · /);
  await waitForBaseline(state,summary,240000);
  const result=await state();
  assert(result.baseline.passed&&!result.baseline.failure,result.baseline.checks[0]?.output);
  assert.match(result.baseline.checks[0].output,/graph_rejects_cycles_and_missing_dependencies/);
  assert(!result.bindings.length&&!result.accounts.length&&!result.network);
  assert.equal(Object.keys(result.view.objectives).length,0);
  await summary.click();
  await fit();
  await capture('scheduler-baseline');
  await click('Manage dependencies');
  await click('Remove…');
  await save('Remove registry');
  const detached=await state();
  assert(!detached.cargo&&!detached.baseline&&!detached.vm.compatible);
  assert.equal(detached.package_bytes,0);
  assert.match(detached.cargo_problem,/Prepare Rust dependencies/);
  console.log('Passed create, local consent, registry preparation, guest Cargo checks and encrypted cache removal.');
}

async function selfProject(checkout) {
  page.setDefaultTimeout(20000);
  const folder=resolve(checkout);
  const source=join(folder,'examples/kithrail.json');
  const reference=JSON.parse(await readFile(source,'utf8'));
  reference.repos[0].revision=await localHead(folder);
  assert.equal(reference.publish,false);
  assert.equal(reference.repos.length,1);
  assert.equal(reference.repos[0].remote,'KithrailLabs/kithrail');
  assert.deepEqual(reference.repos[0].writable,[]);
  assert.deepEqual(reference.allowed_providers,['local']);
  assert.deepEqual(reference.protected_paths,reference.repos[0].inputs.map(path=>'kithrail/'+path));
  await click('Create project');
  await click('Import ProjectSpec');
  await dialog().locator('input[type=file]').setInputFiles({name:'kithrail.json',mimeType:'application/json',buffer:Buffer.from(JSON.stringify(reference))});
  await page.waitForFunction(()=>document.querySelector('textarea')?.value.includes('KithrailLabs/kithrail'));
  assert.deepEqual(JSON.parse(await dialog().getByLabel('ProjectSpec JSON').inputValue()),reference);
  await save('Create project');
  await heading('Projects');
  await click('Set up environment');
  await dialog().getByLabel(/^kithrail · /).fill(folder);
  await dialog().getByLabel('Run required candidate checks on this computer').check();
  await dialog().getByText('Guest checks · 1',{exact:true}).click();
  await dialog().getByText('Read-only · No edits allowed',{exact:true}).waitFor();
  await dialog().getByText('Protected inputs · 3',{exact:true}).waitFor();
  const command=dialog().locator('pre.guest-command');
  assert.equal(await command.textContent(),'/bin/sh -ec\n'+reference.checks[0].argv[2]);
  assert.equal(await command.evaluate(el=>getComputedStyle(el).whiteSpace),'pre-wrap');
  await capture('self-environment');
  await approveActivation('Save environment');
  await save('Save environment');
  const [record]=(await rpc({op:'status'})).projects;
  const current=()=>rpc({op:'status',project:record.id});
  const state=await current();
  assert.equal(state.network,false);
  assert(state.enrolled&&state.validation&&!state.bindings.length);
  assert.equal(state.view.spec.repos[0].revision,reference.repos[0].revision);
  const limits=state.resource_limits;
  limits.guest.memory_mib=1024;
  await rpc({op:'contribute',expected:state.limits_hash,limits,settings:{...state.contribution,enabled:true}});
  const deadline=Date.now()+240000;
  while(true){
    const {health,blocked}=await current();
    if(health.total_mib&&!health.memory_pressure&&!health.memory_retry_secs&&!health.hot&&
      (!blocked||blocked==='Waiting for inactivity'))break;
    if(Date.now()>deadline)throw Error('Device could not start an isolated baseline');
    await delay(1000);
  }
  await click('Run baseline checks');
  const passed=page.getByText(/^kithrail · Passed · /);
  await waitForBaseline(current,passed,180000);
  await passed.click();
  await page.getByText(/test result: ok\. \d+ passed; 0 failed/).first().waitFor();
  const result=await current();
  assert(result.baseline.passed&&!result.baseline.failure);
  assert.equal(result.baseline.sources.files,3);
  const output=result.baseline.checks[0].output;
  const summary=output.match(/test result: ok\. (\d+) passed; 0 failed; 0 ignored/);
  assert(summary&&Number(summary[1])>=7);
  for(const unit of ['capture','surface','threads'])assert(output.includes('test '+unit+'::tests::'));
  assert.equal(Object.keys(result.view.candidates).length,0);
  assert.equal(result.bindings.length,0);
  assert.equal(await button('Prepare Rust dependencies').count(),0);
  await passed.evaluate(el=>el.scrollIntoView({block:'center'}));
  await capture('self-checked');
  assert.equal(result.suggested_objective,null);
  console.log('Dashboard tested the current Kithrail revision in a private guest.',summary[1],'module tests passed.');
  const goal=(await readFile(join(folder,'examples/kithrail-regression.txt'),'utf8')).trim();
  await click('Create project');
  await click('Import ProjectSpec');
  await click('Kithrail source');
  await click('Propose a test');
  await dialog().getByText(/Propose one missing test file/).waitFor();
  await field('kithrail checkout',folder);
  await click('Preview commits and access');
  await dialog().getByText(reference.repos[0].revision.slice(0,8),{exact:true}).waitFor();
  await save('Connect project');
  await heading('Projects');
  await click('Set up environment');
  await dialog().getByLabel(/^kithrail · /).fill(folder);
  await dialog().getByLabel('Run required candidate checks on this computer').check();
  await dialog().getByText('Guest checks · 1',{exact:true}).click();
  await dialog().getByText('Protected inputs · 2',{exact:true}).waitFor();
  await save('Save environment');
  const proposal=(await rpc({op:'status'})).projects.find(p=>p.name==='Kithrail regression lab');
  const inspect=()=>rpc({op:'status',project:proposal.id});
  const before=await inspect();
  assert.equal(before.suggested_objective,goal);
  assert.equal(before.view.spec.publish,false);
  assert.deepEqual(before.view.spec.repos[0].writable,['crates/providers/tests/thread_budget.rs']);
  assert.equal(Object.keys(before.view.objectives).length,0);
  await click('Run baseline checks');
  const failed=page.getByText(/^threads · Failed · /);
  await waitForBaseline(inspect,failed,180000);
  if(!await button('Draft objective').isVisible())await failed.click();
  await page.getByText(/missing regression coverage for the thread budget/).first().waitFor();
  await click('Draft objective');
  await dialog().getByText('Use regression objective',{exact:true}).click();
  assert.equal(await dialog().getByLabel('Desired outcome').inputValue(),goal);
  await capture('self-objective');
  assert.equal(Object.keys((await inspect()).view.objectives).length,0);
  await save('Submit objective');
  const submitted=await inspect();
  assert.deepEqual(Object.values(submitted.view.objectives).map(o=>o.title),[goal]);
  assert(!submitted.suggested_objective&&!submitted.bindings.length&&!submitted.jobs.length);
  assert.equal(Object.keys(submitted.view.candidates).length,0);
  await rpc({op:'stop_local'});
  console.log('The built-in proposal template reproduced the missing test, filled the exact starter and waited for submission. No worker was enrolled.');
}

async function liveSample(){
  page.setDefaultTimeout(120000);
  await click('Try example');
  await save('Create example');
  await page.getByText('Boarding rule exercise',{exact:true}).waitFor();
  const seeded=await rpc({op:'status'});
  assert(seeded.example && seeded.projects.length===1 && !seeded.contribution.enabled);
  const project=seeded.view.project;
  const status=()=>rpc({op:'status',project});
  const codeSearch=async()=>{
    await navigate('Memory');
    await click('Source code');
    await page.getByLabel('Find source definitions').fill('can_board');
    await click('Find definitions');
    await page.getByText('demo/boarding.py:4',{exact:true}).waitFor();
    return page.locator('pre').filter({hasText:'def can_board'}).first().innerText();
  };
  const old=await codeSearch();
  assert(old.includes('and stopped') && !old.includes('and doors_open'));
  await navigate('Projects');
  await click('Set up local team');
  // Fail rather than performing any download, login or external operation.
  assert.equal(await dialog().getByText(/Download .*Apache/).count(),0);
  assert(await dialog().getByLabel('Use the signed shared snapshot').isChecked());
  assert(await dialog().getByLabel('Run required candidate checks on this computer').isChecked());
  const allowActive=dialog().getByLabel(/Allow local generation and automatic VM work/);
  assert.equal(await allowActive.isChecked(),false);
  const foreground=process.env.KITHRAIL_TEST_WHILE_ACTIVE==='1';
  if(foreground) await allowActive.check();
  await capture('live-team');
  await approveActivation('Enable local team');
  await click('Enable local team');
  await heading('Workforce');
  assert.deepEqual((await status()).contribution,{
    ...seeded.contribution,enabled:true,idle_seconds:foreground?0:seeded.contribution.idle_seconds
  });
  const start=Date.now();
  let previous='',key;
  let portraits=false,review=false;
  // Measure active time separately from pauses. Checkpoints can legitimately
  // outlive one five-minute memory cooldown on busy hardware. A hard cap
  // still catches a permanently blocked test.
  let active=0, lastSample=start;
  const generation={};
  const streaming=process.env.KITHRAIL_TEST_STREAM==='1';
  while(active<1300000 && Date.now()-start<2700000){
    const d=await status();
    const sampled=Date.now();
    if(!d.blocked)active+=sampled-lastSample;
    if(streaming){
      for(const job of d.jobs){
        const progress=job.progress;
        if(!progress)continue;
        assert.deepEqual(Object.keys(progress).sort(),['cpu_threads','first_text_ms','phase','response_bytes','step','transfer','turns','usage']);
        if(progress.cpu_threads!=null){
          assert(Number.isInteger(progress.cpu_threads)&&progress.cpu_threads>=1&&progress.cpu_threads<=64);
          assert(['Loading weights','Reading prompt','Generating'].includes(progress.phase));
        }
        if(progress.first_text_ms!=null){
          assert(Number.isSafeInteger(progress.first_text_ms)&&progress.first_text_ms>=0);
          assert(progress.response_bytes>0);
        }
        if(progress.transfer){
          const meter=progress.transfer;
          assert.deepEqual(Object.keys(meter).sort(),['last_transfer','limit','source_bytes','source_files','used']);
          assert(Object.values(meter).every(n=>n===null||Number.isSafeInteger(n)&&n>=0));
          assert(meter.used<=meter.limit && meter.source_bytes<=meter.used);
        }
        if(progress.phase!=='Generating')continue;
        const key=job.key+'#'+progress.turns;
        assert(progress.response_bytes>0);
        if(!generation[key])generation[key]=new Set();
        generation[key].add(progress.response_bytes);
      }
    }
    lastSample=sampled;
    assert.equal(Object.keys(d.accounts).length,0);
    assert(d.bindings.length===4 && d.bindings.every(b=>b.provider==='local'));
    const progress=JSON.stringify([Object.keys(d.view.agents).length,d.jobs.map(j=>j.label),Object.values(d.states),Object.values(d.gates),d.blocked,d.bindings.map(b=>b.retry_threads??null),Object.values(d.view.candidates).map(c=>Object.keys(c.reviews).length)]);
    if(previous!==progress){console.log(Math.round((Date.now()-start)/1000),progress);previous=progress;}
    if(Object.keys(d.view.agents).length===4 && !portraits){
      // Memory pressure can allow the other models to reach review
      // while the last reviewer is still waiting to onboard.
      if(review)await navigate('Workforce');
      await page.locator('.agents .profile').nth(3).waitFor();
      const names=d.bindings.map(binding=>{
        const agent=d.view.agents[binding.agent];
        assert.equal(agent.node,d.device.id);
        assert.equal(agent.provider,binding.provider);
        assert.equal(agent.model,binding.model);
        const {name}=agent.profile;
        assert(name.length && name.trim()===name && Buffer.byteLength(name)<=72);
        assert(!/[\p{Cc}\u2028-\u202e\u2066-\u2069]/u.test(name));
        return name;
      });
      // Two independent models can pick the same name. Count both cards.
      const headings=await page.locator('.agents .profile h2').allTextContents();
      assert.deepEqual(headings.sort(),names.sort());
      await capture('live-workforce');
      await navigate(review?'Reviews':'Task board');
      await fit();
      portraits=true;
    }
    if(Object.values(d.states).includes('review')&&!review){
      if(!portraits)await navigate('Task board');
      await page.getByText('Review',{exact:true}).first().waitFor();
      const currentTask=page.locator('.task-card').filter({hasText:'Fix can_board'}).first();
      await currentTask.locator('.evidence-line').filter({hasText:'1 check'}).waitFor();
      if(d.jobs.some(j=>j.key.includes('/review/')))await currentTask.locator('.task-worker').waitFor();
      assert((await currentTask.locator('h3').innerText()).length<120);
      assert((await currentTask.getAttribute('title')).includes('function signature'));
      await capture('live-tasks');
      await navigate('Reviews');
      await page.locator('.review-card').filter({hasText:'1 check passed'}).first().waitFor();
      await capture('live-reviews');review=true;
    }
    key=Object.keys(d.gates).find(k=>d.gates[k]==='approved');
    if(key)break;
    if(Object.values(d.view.tasks).some(t=>t.question))throw Error(JSON.stringify(d.activity.slice(0,4)));
    await delay(700);
  }
  assert(key,'Waiting for two real approvals timed out');
  if(streaming){
    const samples=Object.values(generation).map(series=>series.size);
    console.log('Distinct progress samples by generation',samples);
    assert(samples.some(n=>n>=2),'No incremental local generation updates reached the dashboard');
  }
  await navigate('Projects');
  await click('View result');
  await dialog().getByRole('heading',{name:'Complete the exercise'}).waitFor();
  await click('Preview demo patch');
  const diff=await dialog().locator('pre.diff').innerText();
  assert(diff.includes('and doors_open')&&diff.includes('seats_free > 0'));
  await capture('live-diff');
  const candidate=(await rpc({op:'status',project,focus:key})).view.candidates[key];
  const votes=Object.values(candidate.reviews);
  assert.equal(votes.length,2);
  assert.equal(new Set(votes.map(v=>v.reviewer)).size,2);
  assert(votes.every(v=>!candidate.authors.includes(v.reviewer) && v.approve&&!v.blocking&&v.reruns[0].passed));
  if(streaming){
    const lines=diff.split('\n');
    const rendered=await dialog().locator('p.prose').allTextContents();
    for(const vote of votes){
      const [explanation,quoted]=vote.evidence.split('\n\n“');
      assert(explanation.trim().length>=48 && quoted?.endsWith('”'));
      const line=quoted.slice(0,-1);
      assert(line.startsWith('+') && lines.includes(line),'Vote cited a line outside the approved patch');
      assert(rendered.includes(vote.evidence),'The cited line was missing from the review dialog');
    }
  }
  if(process.env.KITHRAIL_TEST_BASELINE_COMPARE==='1'){
    const panel=dialog().getByRole('region',{name:'Baseline comparison'});
    await panel.getByRole('button',{name:'Check original inputs'}).click();
    const comparison=panel.getByText(/Original failed → Proposal passed/);
    await comparison.waitFor();
    await comparison.click();
    await panel.getByText(/Original exit [1-9]/).waitFor();
    const after=await status();
    assert.equal(after.baseline.spec,candidate.spec);
    assert.equal(after.baseline.epoch,candidate.epoch);
    assert(!after.baseline.passed && !after.baseline.failure);
    assert.equal(after.gates[key],'approved');
    assert.deepEqual(after.view.candidates[key].reviews,candidate.reviews);
    await capture('live-comparison');
  }
  await button('Save bundle and finish…').scrollIntoViewIfNeeded();
  await capture('live-evidence');
  await click('Save bundle and finish…');
  await button('Save another Git bundle…').waitFor();
  await dialog().getByRole('heading',{name:'Original patch'}).waitFor();
  if(await button('Hide demo patch').isVisible())await click('Hide demo patch');
  await click('View original demo patch');
  assert.equal(await dialog().locator('pre.diff').innerText(),diff);
  await capture('live-original-patch');
  await dialog().getByTitle(candidate.checks[0].proof,{exact:true}).first().click();
  await dialog().getByText('Passed · exit 0',{exact:true}).waitFor();
  await dialog().getByText(/Checked against the project settings for the original proposal/).waitFor();
  await capture('live-inspected');
  await click('Close');
  const done=await status();
  assert.equal(done.gates[key],'adopted');
  assert.equal(done.example_result,key);
  assert(Object.values(done.states).every(s=>s==='completed'));
  // An older client or a stale window may still have a request form open.
  // Fail before recording work that could never get a second bundle.
  await assert.rejects(rpc({op:'objective',project,title:'Try another boarding rule.'}),/exercise is finished/i);
  const original=done.view.tasks[candidate.task].objective;
  await assert.rejects(rpc({op:'steer',project,objective:original,
    revision:done.view.objectives[original].revision,title:'Change the rule again.'}),/exercise is finished/i);
  const unchanged=await status();
  assert.deepEqual(unchanged.view.objectives,done.view.objectives);
  assert.deepEqual(unchanged.states,done.states);
  for(const tab of ['Organization','Task board']){
    await navigate(tab);
    await button('Create another example').waitFor();
    assert.equal(await button('New objective').count(),0);
    assert.equal(await button('Revise goal').count(),0);
    assert.equal(await button('Revise').count(),0);
  }
  await click('View result');
  await button('Save another Git bundle…').waitFor();
  assert.equal(await button('Save bundle and finish…').count(),0);
  await click('Close');
  await click('Create another example');
  await dialog().getByRole('button',{name:'Create example',exact:true}).waitFor();
  await click('Close');
  assert.equal((await status()).projects.length,1);
  const bundle=join(root,'Valley Express.bundle');
  const copy=join(root,'Copy of Valley Express.bundle');
  await rpc({op:'finish_example',project,candidate:key,output:copy});
  assert.deepEqual(await readFile(copy),await readFile(bundle));
  assert((await readFile(bundle,'utf8')).startsWith('# v2 git bundle'));
  // Verify the saved object graph without checking out or executing any
  // provider-generated code on the host.
  const bare=join(root,'demo.git');
  await mkdir(bare);
  const git=(...args)=>execFileSync('/usr/bin/git',['-c','core.hooksPath=/dev/null',...args],{
    cwd:bare,encoding:'utf8',env:{PATH:'/usr/bin:/bin',HOME:root,GIT_CONFIG_NOSYSTEM:'1'}
  }).trim();
  git('init','--bare','--template=','-q','-b','main');
  git('bundle','verify',bundle);
  git('fetch','-q','--no-tags',bundle,'refs/heads/*:refs/heads/*');
  git('fsck','--full','--strict');
  assert.equal(git('for-each-ref','--format=%(refname:short)','refs/heads'),'baseline\nmain');
  assert.equal(git('rev-parse','baseline'),seeded.view.spec.repos[0].revision);
  assert.equal(git('rev-parse','main^'),seeded.view.spec.repos[0].revision);
  assert.equal(git('rev-parse','main'),done.view.spec.repos[0].revision);
  assert.equal(git('diff','--name-only','baseline','main'),'boarding.py');
  const exported=git('cat-file','blob','main:boarding.py');
  assert(exported.includes('and doors_open')&&exported.includes('seats_free > 0'));
  assert.equal(git('rev-parse','baseline:check_boarding.py'),git('rev-parse','main:check_boarding.py'));
  assert((await codeSearch()).includes('and doors_open'));
  await capture('live-finished');
  console.log('Dashboard completed the live offline exercise and refreshed the pinned source after export.');
}
