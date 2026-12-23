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
import { publicationFixture } from './publication.mjs';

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
  const movement={id:'pinned-move',from:'/offline/Kithrail.app',to:'/offline/Current/Kithrail.app',models:['qwen3-0.6b-q8']};
  const discovery=process.env.KITHRAIL_TEST_DISCOVERY==='1'?discoveryFixture(rpc):null;
  const providers=process.env.KITHRAIL_TEST_PROVIDERS==='1'?providerFixture(rpc):null;
  if(providers)await page.exposeFunction('providerReview',providers.native);
  const publication=publicationFixture(rpc);
  await page.exposeFunction('publisherReview',publication.native);
  let releaseChecks=0;
  await page.exposeFunction('bridge',async request=>{
    if(providers)return providers.respond(request);
    if(discovery)return discovery.respond(request);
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
    if(deliveryProbe && request.op==='outcome' && request.objective===deliveryProbe.key){
      // Rendering fixture only. The read-only daemon stays on its original
      // task with no execution, publisher or sign-in permissions.
      const {result}=deliveryProbe;
      reply.status=result.status;
      const landed=result.status==='integrated';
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
    if(validationProbe && request.op==='status' && reply.view?.project===validationProbe.project){
      const task=Object.values(reply.view.tasks).find(t=>t.work.title==='Plan express services');
      const id='c'.repeat(64), artifact='d'.repeat(64);
      task.work.risk='high';
      reply.states[task.id]='validation';
      reply.preferred_candidates[task.id]=id;
      reply.gates[id]='tests';
      reply.view.candidates[id]={id,spec:reply.spec_hash,epoch:reply.view.epoch,task:task.id,attempt:'exercise',
        artifact,changes:[],authors:[],checks:[],reviews:{},round:task.round,risk:'high',created:reply.time,
        adopted:[],validator:null,permit:false,published:false,reopened:false,staged:{}};
      reply.pending_evidence={[id]:[artifact]};
      reply.validation_queue={[id]:{needs_another_device:true,remote:validationProbe.remote,remote_online:0,
        reason:'This computer contributed to the change. A different trusted device must validate it.'}};
      if(validationProbe.correction){
        reply.states[task.id]='rejected';
        reply.gates[id]='failed';
        reply.validation_queue={};
        reply.resumptions={[task.id]:{attempt:'exercise',used:1,limit:3,correction:true,next_step:null}};
        reply.waiting[task.id]=['Waiting for memory or disk space','Another worker is busy'];
        reply.bids=[];
        if(validationProbe.resumed){
          reply.bids=[{task:task.id}];
          delete reply.waiting[task.id];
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
      const largest=8*1048576+48;
      const stuck={project:reply.view.project,endpoint:'0023df45961b',last_sync:reply.time,online:true,
        error:null,deferred:1,received:0,deferred_bytes:largest,largest_deferred:largest};
      const key=stuck.project+'/'+stuck.endpoint;
      const probe={...stuck,last_pull_ms:5300,reconnects:transferProbe==='disk'?2:1};
      reply.links={...reply.links,[key]:probe};
      reply.peers={...reply.peers,'f1039a247bba':{endpoint:stuck.endpoint,online:true,last_sync:reply.time}};
      reply.cache_disk_allowance=transferProbe==='disk'?0:100*1048576;
      reply.sync_mib=transferProbe==='sync'?8:transferProbe==='disabled'?0:20;
      reply.cache_mib=transferProbe==='quota'?5:80;
      reply.artifact_bytes=0;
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
        if(command==='control')return window.bridge(args.request);
        if(command==='review_publication')return window.publisherReview(args);
        if(['add_provider_key','review_account','claude_code_auth','cancel_claude_code_login'].includes(command))return window.providerReview(command,args);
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
  await heading('Organization');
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
  else if(process.env.KITHRAIL_TEST_CONTROL==='1')await projectControls();
  else if(process.env.KITHRAIL_TEST_GOALS==='1')await persistentGoals();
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
    const project=(await rpc({op:'status'})).projects.find(p=>p.name==='Valley Express').id;
    const read=()=>rpc({op:'status',project});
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
    result.status='integrated';
    result.gate='published';
    result.receipts=[{repo:'timetable',pr:26,base,head,merge}];
    await refresh();
    await report.getByText('timetable · Merged PR #26').waitFor();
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
      key:'stop'+i,title:'Check timetable for station '+i,domain:'code',criteria:['Preserve the destination.']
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
    await report.getByRole('button',{name:'Check outcome'}).click();
    await report.getByText(/Tasks 1–8 of 9/).waitFor();
    assert.equal(await report.getByRole('alert').count(),0);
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
    await page.setViewportSize({width:900,height:650});
    await click('Create project');
    await click('Import ProjectSpec');
    await click('Kithrail source');
    await click('Improve scheduling');
    await click('Choose kithrail checkout');
    await click('Preview commits and access');
    await dialog().getByText(/2 editable now/).waitFor();
    await dialog().getByText('Provider permissions · Local only',{exact:true}).click();
    for(const name of ['Claude API','Codex','Cursor'])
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
    await dialog().getByText(/16 Rust crates/).waitFor();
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
    for(const label of ['Codex','Claude API','Cursor']){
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
    for(const [service,title] of [['Claude API','Claude Messages API key'],['Cursor','Cursor SDK key']]){
      await click('Assign '+service);
      await dialog().getByText(title,{exact:true}).waitFor();
      await click('Close');
    }
    const still=await read();
    assert(still.view.paused&&!still.bindings.length&&!still.jobs.length);
    assert.equal(Object.keys(still.accounts).length,0);
    assert(!(await current()).view.paused);
    console.log('Created a paused four-provider example with private inputs and no account access.');
    assert.equal(await readFile(join(app.dir,'Cargo.toml'),'utf8'),'This edit must stay outside the project.\n');
    console.log('Reviewed pinned checkouts, rejected a moved branch, connected both self projects, verified continuous work consent and preserved working edits');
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
    await fit();
    await capture('team-coverage');
    await toggle.click();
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
    validationProbe.remote=1;
    await navigate('Reviews');
    await page.locator('.review-card').filter({hasText:'A different trusted device'}).click();
    await dialog().getByText(/other trusted device has not synced/).waitFor({timeout:12000});
    assert.equal(await dialog().getByText(/Loading artifact/).count(),0);
    await capture('validation-away');
    await click('Close');
    validationProbe.correction=true;
    await navigate('Task board');
    const card=page.locator('button.task-card').filter({hasText:'Plan express services'});
    await card.getByText('Check failed',{exact:true}).waitFor();
    await card.getByText('Edits saved · 1 of 3 attempts used',{exact:true}).waitFor();
    const wait=card.getByText('Local · Waiting for memory or disk space',{exact:true});
    await wait.waitFor();
    assert.match(await wait.getAttribute('title'),/Another worker is busy/);
    validationProbe.resumed=true;
    await card.getByText('Ready to correct',{exact:true}).waitFor();
    await wait.waitFor({state:'hidden'});
    validationProbe=null;
    await card.getByText('Check failed',{exact:true}).waitFor({state:'hidden'});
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
  await field('Desired outcome','Define local lines before adding express services');
  await save('Save revision');
  await click('Define tasks');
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
    await input.fill('0');
    assert.equal(await input.evaluate(el=>el.validity.rangeUnderflow),true);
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
            ['quota','at least 9 MiB of total capacity'],['disk','Free space on the disk containing this profile']]){
      transferProbe=mode;
      await page.reload();await heading('Organization');await navigate('Resources');
      await page.getByText(text,{exact:false}).waitFor();
      await page.getByText('Last project sync finished in 5.3s',{exact:true}).waitFor();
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
      if(mode==='disk'){
        if(hostProbe)await page.getByText('Reserved for this job · 512.0 MiB memory · 1.0 GiB disk').waitFor();
        if(hostProbe)await page.getByText('VM transfers · 12.0 MiB of 16.0 MiB · 10 source files').waitFor();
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
  git('remote','add','origin','https://name:fixture-secret@github.com/private/rail.git');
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
  await capture('environment');
  await consent.check();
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
  await click('Find models for my team');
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
    if(supplied===models.length){
      assert.equal(await consent.count(),0);
      assert(await button('Enable local team').isEnabled());
    }else{
      assert.equal(await consent.count(),1);
      assert.equal(await consent.isChecked(),false);
      assert(await consent.evaluate(node=>node.required && !node.checkValidity()));
    }
  }
  await checkTeamConsent(await rpc({op:'status',project:imported.id}));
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
  await click('Set up local team');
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
  await checkTeamConsent(seeded);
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
        assert.deepEqual(Object.keys(progress).sort(),['phase','response_bytes','step','transfer','turns','usage']);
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
  assert(Object.values(done.states).every(s=>s==='completed'));
  const bundle=join(root,'Valley Express.bundle');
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
