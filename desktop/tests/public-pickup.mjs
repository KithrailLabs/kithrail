// The ordinary profile uses the real disposable daemon. Only projected
// pickup, permit and job status are fixtures. No policy, agent or permit is installed.
import assert from 'node:assert/strict';

export function publicPickupFixture(rpc){
  const publisher='b'.repeat(64),worker='a'.repeat(64),signer='c'.repeat(64);
  const title='<button id="fake-approval">Resume pickup</button>';
  const now=Math.floor(Date.now()/1000);
  let device,project,task;
  let state='off',pauses=0,sample={};
  const payment=()=>state==='manual'||state==='watched'?'funded':'volunteer';
  function projectActivity(data){
    const mode=payment(),objective=task.objective;
    const summary=data.projects.find(p=>p.id===project);
    Object.assign(summary,{role:'executor',tasks:1,paused:!!sample.pauseProject});
    Object.assign(data.policy,{owner:publisher,publisher,allow_publish:false});
    Object.assign(data.policy.grants[device],{role:'executor',trusted:false,expires:now+500,...sample.membership});
    data.contribution.enabled=!sample.disabled;
    data.view.tasks[task.id]=task;
    Object.assign(data.view.objectives[objective],{planned:true,revision:sample.revised?2:1});
    data.states[task.id]='ready';
    data.bindings=[{id:'local-cpu',agent:worker,provider:'local',model:'Offline fixture',
      disabled:false,projects:[project],skills:['implement'],benchmark:null,account:null}];
    if(!sample.accepted)return;
    const permit={project,objective,id:'9'.repeat(64),agent:worker,kind:'implement',
      mode,expires_at:data.time+120,...sample.permit};
    const grant={project,mode,signer,expires_at:data.time+240,...sample.grant};
    data.farm={active:[permit],grants:sample.noGrant?[]:[grant],holds:[{project,objective,mode,expected:null}]};
    if(!sample.start)return;
    const id='current-attempt';
    data.active_attempts[task.id]=id;
    data.states[task.id]=sample.taskState??'running';
    data.view.attempts[id]={id,task:task.id,agent:worker,round:0,started:true,until:data.time+180,
      score:100,suspended:false,result:null,failure:null,usage:{input:0,output:0,millis:0},...sample.attempt};
    if(!sample.noJob)data.jobs.push({
      key:project+'/work/'+task.id,project,task:task.id,agent:worker,provider:'local',started:data.time-1,
      label:'Implementing',operation:{kind:'implement',attempt:id},
      progress:{phase:'Reading prompt',turns:1,response_bytes:0,usage:{input:0,output:0,tools:0,millis:0}},
      ...sample.job});
  }
  async function respond(request){
    if(request.op==='status'&&sample.disconnected)throw Error('Temporary dashboard disconnection');
    const reply=await rpc(request);
    if(request.op==='status'){
      device=reply.device.id;
      if(reply.view){
        project=reply.view.project;
        const objective=Object.keys(reply.view.objectives)[0];
        task={id:objective+'/1/implement',objective,revision:1,round:0,question:null,accepted:null,
          cancelled:false,work:{key:'implement',title:'Exercise',depends:[],criteria:[],risk:'routine'}};
        reply.projects.find(p=>p.id===project).name=title;
        if(state!=='off')projectActivity(reply);
      }
    }
    return reply;
  }
  async function native(args){
    assert.deepEqual(Object.keys(args),['action']);
    assert(['status','pause'].includes(args.action));
    if(args.action==='pause'){
      pauses++;
      if(pauses===1)throw Error('sensitive-local-error');
      state='paused';
    }
    if(state==='off'){
      const off=await rpc({op:'public_work',request:{action:'status'}});
      assert.equal(off.enabled,false);
      assert.equal(off.policy,null);
      return off;
    }
    const expired=state==='expired',paused=state==='paused';
    const mode=payment();
    const rules={binding:'local-cpu',mode,publishers:[publisher],languages:['rust','go'],
      licenses:['MIT','Apache-2.0'],max_projects:2,max_snapshot_mib:16,
      scheduler:mode==='funded'||state==='scheduled'?signer:null,
      watch_permits:state==='watched'||state==='scheduled'};
    if(state==='watched')rules.max_tasks_per_project=3;
    const row={project,publisher,objective:task?.objective??'task',task:task?.id??'task/1/implement',
      listing:'1'.repeat(64),mode,expires_at:expired?now-200:now+500};
    return {
      enabled:!expired&&!paused,paused,
      policy:{value:{device:state==='mismatch'?'f'.repeat(64):device,worker,rules,
        issued_at:now-3600,expires_at:expired?now-100:now+3600}},
      projects:[
        {...row,status:paused?'disabled':expired?'expired':rules.scheduler?'permit_required':'enrolled'},
        {...row,project:'waiting',listing:'2'.repeat(64),status:paused?'disabled':'awaiting_verified_snapshot'},
        {...row,project:'old',listing:'3'.repeat(64),status:'revoked'},
        {...row,project:'finished',listing:'4'.repeat(64),expires_at:now-100,status:'expired'}
      ]
    };
  }
  async function check({page,dialog,button,click,save,navigate,capture,fit}){
    const panel=page.getByRole('region',{name:'Public task pickup',exact:true});
    const pause=button('Pause all public work');
    const refresh=button('Refresh public pickup status');
    const status=label=>panel.getByRole('status').getByText(label,{exact:true}).waitFor();
    const text=label=>panel.getByText(label,{exact:true}).first().waitFor();
    await navigate('Control center');
    await status('Off');
    assert.equal(await pause.count(),0);
    await navigate('Organization');
    await click('Create project');
    await dialog().getByText('Try the coding example',{exact:true}).click();
    await save('Create example');
    await page.getByText('Boarding rule exercise',{exact:true}).waitFor();
    state='volunteer';
    await navigate('Control center');
    await status('Policy active');
    await text('One task per project');
    for(const item of ['Enrolled','Waiting for a verified snapshot','Revoked','Expired',title,
      'rust, go','MIT, Apache-2.0','16 MiB per project','2 over this policy'])await text(item);
    assert.equal(await panel.locator('#fake-approval').count(),0);
    assert.equal(await panel.getByText('Signed permits',{exact:true}).count(),0);
    assert.equal(await panel.getByRole('button',{name:/authorize|resume|revoke/i}).count(),0);
    const details=panel.getByText('Approved publishers (1) and worker',{exact:true});
    await details.press('Enter');
    await text(publisher);
    await text(worker);
    await panel.getByText(title,{exact:true}).click();
    await text('1'.repeat(64));
    assert.equal(await panel.getByRole('button',{name:'Inspect listed task'}).count(),1);
    await page.setViewportSize({width:980,height:705});
    await fit();
    await capture('public-task-pickup');
    state='scheduled';
    await refresh.click();
    await text('Watch after enrollment');
    await text('Separate permit required');
    await panel.getByText(/No wallet is needed and these assignments earn no KITH/).waitFor();
    assert.equal(await panel.getByText(/A listing alone cannot start paid work/).count(),0);
    await text(signer);
    const receipt=panel.locator('details.listing').first();
    async function observe(display,options){
      sample=options;
      await refresh.click();
      await page.waitForFunction(()=>!document.querySelector('button[aria-label="Refresh public pickup status"]').disabled);
      await receipt.getByText(display,{exact:true}).waitFor();
      assert.equal(await receipt.getByText('Reading prompt',{exact:true}).count(),Number(display==='Local job active'));
    }
    await observe('Permit received',{accepted:true});
    await receipt.getByText(/Queued · Permit ends/).waitFor();
    await observe('Local job active',{accepted:true,start:true});
    await observe('Progress unconfirmed',{disconnected:true});
    await status('Unconfirmed');
    await observe('Start recorded',{accepted:true,start:true,noJob:true});
    await observe('Permit received',{accepted:true,start:true,attempt:{until:now-1}});
    await observe('Inactive',{accepted:true,start:true,disabled:true});
    await observe('Inactive',{accepted:true,start:true,pauseProject:true});
    await observe('Listing no longer current',{accepted:true,start:true,revised:true});
    await observe('Proposal under evaluation',{accepted:true,start:true,taskState:'review'});
    await observe('Progress unconfirmed',{accepted:true,start:true,membership:{expires:now-1}});
    for(const job of [{task:'another/1/task'},{agent:signer},{project:'outside'},{provider:'hosted'},
      {operation:{kind:'review',attempt:'current-attempt'}},{operation:{kind:'implement',attempt:'previous'}}])
      await observe('Start recorded',{accepted:true,start:true,job});
    for(const permit of [{agent:publisher},{project:'outside'},{objective:'other'},{kind:'review'},
      {mode:'funded'},{expires_at:now-1},{expires_at:now+900}])
      await observe('Separate permit required',{accepted:true,start:true,permit});
    for(const grant of [{signer:publisher},{mode:'reward'},{project:'outside'},{expires_at:now-1}])
      await observe('Separate permit required',{accepted:true,start:true,grant});
    await observe('Separate permit required',{accepted:true,start:true,noGrant:true});
    sample={};
    state='manual';
    await refresh.click();
    await text('Manual delivery');
    await text('Separate permit required');
    state='watched';
    await refresh.click();
    await text('Watch after enrollment');
    await text('3 per project, one at a time');
    await text(signer);
    await observe('Local job active',{accepted:true,start:true});
    sample={};
    state='expired';
    await refresh.click();
    await status('Policy expired');
    assert.equal(await pause.count(),0);
    state='mismatch';
    await refresh.click();
    await status('Unconfirmed');
    assert.equal(await panel.getByText(worker,{exact:true}).count(),0);
    state='volunteer';
    await refresh.click();
    await status('Policy active');
    assert(await pause.evaluate(b=>document.getElementById(b.getAttribute('aria-describedby'))
      ?.textContent.includes('cancels active public jobs')));
    await pause.press('Enter');
    await panel.getByRole('alert').filter({hasText:/Pause could not be confirmed/}).waitFor();
    assert(!(await panel.innerText()).includes('sensitive-local-error'));
    await refresh.click();
    await status('Policy active');
    // Deliver an old read after the owner's pause has finished.
    await page.evaluate(()=>{
      const api=window.__TAURI_INTERNALS__,invoke=api.invoke;
      api.invoke=async function(command,args){
        const result=await invoke(command,args);
        if(command!=='public_task_pickup'||args.action!=='status')return result;
        api.invoke=invoke;
        return new Promise(resolve=>{window.finishStalePickup=()=>resolve(result);});
      };
    });
    await refresh.click();
    await page.waitForFunction(()=>!!window.finishStalePickup);
    await pause.press('Space');
    await status('Pickup paused');
    await page.evaluate(()=>window.finishStalePickup());
    await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(resolve)));
    await status('Pickup paused');
    assert(await refresh.evaluate(b=>document.activeElement===b));
    assert.equal(await pause.count(),0);
    assert.equal(pauses,2);
    assert.equal((await rpc({op:'rewards',request:{action:'status'}})).state,'disabled');
    await fit();
    console.log('Public pickup scope, wallet-free access, signed permit status, pause and stale reads passed.');
  }
  return {respond,native,check};
}
