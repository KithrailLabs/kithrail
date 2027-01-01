// The ordinary profile uses the real disposable daemon. Only projected
// public receipts are fixtures. No policy, agent or permit is installed.
import assert from 'node:assert/strict';

export function publicPickupFixture(rpc){
  const publisher='b'.repeat(64),worker='a'.repeat(64),signer='c'.repeat(64);
  const title='<button id="fake-approval">Resume pickup</button>';
  const now=Math.floor(Date.now()/1000);
  let device,project,task;
  let state='off',pauses=0;
  async function respond(request){
    const reply=await rpc(request);
    if(request.op==='status'){
      device=reply.device.id;
      if(reply.view){
        project=reply.view.project;
        task=Object.values(reply.view.tasks)[0];
        reply.projects.find(p=>p.id===project).name=title;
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
    const mode=state==='manual'||state==='watched'?'funded':'volunteer';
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
    state='manual';
    await refresh.click();
    await text('Manual delivery');
    await text('Separate permit required');
    state='watched';
    await refresh.click();
    await text('Watch after enrollment');
    await text('3 per project, one at a time');
    await text(signer);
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
