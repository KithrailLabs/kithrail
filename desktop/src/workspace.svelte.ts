import { saveRecord, type NativeExport, connect, ready, request, subscribe, short, fullName, type Snapshot, type Dialog, type Page, type Channel, type Candidate } from './client';
import {hosted} from './ProviderOptions.svelte';
import {connectedPeers,projectWorkforce,sampleStale,type Signal} from './workforce';
import {StatementClock} from './statementClock.svelte';

export class Workspace {
  data = $state.raw<Snapshot>();
  page = $state<Page>('Organization');
  modal = $state<{kind:Dialog;id:string}|null>(null);
  channel = $state<Channel>('project');
  notice = $state('');
  issue = $state('');
  connectionError = $state('');
  working = $state(false);
  stopping = $state(false);
  private stopError = '';
  starting = $state(false);
  target = $state('');
  selectedObjective = $state('');
  taskQuery = $state('');
  private noticeTimeout = 0;
  private generation = 0;
  private active?:Promise<void>;
  private queued?:Promise<void>;
  private closed = false;
  view = $derived(this.data?.view);
  localAllowed = $derived(!!this.view?.spec.allowed_providers.includes('local'));
  hostedAllowed = $derived(!!this.view?.spec.allowed_providers.some(hosted));
  readOnlySources = $derived(!!this.view?.spec.repos.length&&!this.view.spec.repos.some(r=>r.writable.length));
  current = $derived(this.data?.projects.find(p=>p.id===this.view?.project));
  owner = $derived(this.current?.role==='owner');
  execute = $derived(!!this.current && this.current.role!=='contributor');
  manage = $derived(this.owner || this.current?.role==='maintainer');
  project = $derived(this.view?.project ?? '');
  switching = $derived(this.target!==this.project);
  targetName = $derived(this.data?.projects.find(p=>p.id===this.target)?.name);
  tasks = $derived(Object.values(this.view?.tasks ?? {}).sort((a,b)=>b.created-a.created || a.work.key.localeCompare(b.work.key)));
  objectives = $derived(Object.values(this.view?.objectives ?? {}).sort((a,b)=>b.created-a.created));
  candidates = $derived(Object.values(this.view?.candidates ?? {}).sort((a,b)=>b.created-a.created));
  // A compact report omits the adoption receipts until a review is opened.
  exampleResult = $derived(this.data?.example_result ?? (
    this.data?.sealed_example||this.data?.example
      ? this.candidates.find(c=>this.data?.gates[c.id]==='adopted')?.id
      : undefined
  ));
  // Keep the recorded gates for comparison. A compact snapshot also carries
  // task state and round, even when it omits the per-candidate queues.
  reviews = $derived.by(()=>{
    const open:Candidate[]=[];
    const inactive=new Map<string,string>();
    for(const c of this.candidates){
      if(!['tests','review','visual','permission','approved'].includes(this.data?.gates[c.id]??''))continue;
      const task=this.view?.tasks[c.task], state=this.data?.states[c.task];
      if(!task||!state)inactive.set(c.id,'Task status unavailable.');
      else if(state==='superseded')inactive.set(c.id,'The objective changed. This proposal belongs to an earlier revision.');
      else if(task.round!==c.round)inactive.set(c.id,'This proposal belongs to an earlier task round.');
      else if(state==='completed')inactive.set(c.id,'The team completed this task with another proposal.');
      else if(state==='cancelled')inactive.set(c.id,'This task was cancelled.');
      else if(state==='blocked')inactive.set(c.id,'Review is on hold while the task is blocked.');
      else open.push(c);
    }
    return {open,inactive};
  });
  agents = $derived(Object.entries(this.view?.agents ?? {}).sort((a,b)=>a[1].profile.name.localeCompare(b[1].profile.name)));
  // Peers can independently choose the same name while offline. Preserve
  // each profile, distinguishing those people wherever attribution matters.
  private names = $derived.by(()=>{
    const counts = new Map<string,number>();
    const key = (name:string)=>name.normalize('NFKC').trim().toLowerCase();
    for(const [,a] of this.agents){
      const k=key(a.profile.name);
      counts.set(k,(counts.get(k)??0)+1);
    }
    return new Map(this.agents.map(([id,a])=>{
      const name=a.profile.name;
      if(!fullName(name))return [id,'Full name pending · '+short(id)] as const;
      return [id,(counts.get(key(name))??0)>1?name+' · '+short(id):name] as const;
    }));
  });
  attempts = $derived(Object.values(this.view?.attempts ?? {}));
  cancelledDependencies = $derived(new Set(this.data?.cancelled_dependencies??[]));
  questions = $derived(this.tasks.filter(t=>t.question && this.data?.states[t.id]==='blocked'
    && !this.cancelledDependencies.has(t.id) && !this.data?.goal_status?.[t.objective]?.problem));
  permits = $derived(this.reviews.open.filter(c=>['permission','visual'].includes(this.data?.gates[c.id]??'')));
  pending = $derived(this.questions.length + this.permits.length);
  conflicts = $derived(Object.values(this.view?.conflicts ?? {}));
  onlinePeers = $derived(connectedPeers(this.data));
  members = $derived(Object.entries(this.data?.policy?.grants ?? {}).filter(([,g])=>!g.expires||g.expires>(this.data?.time??0)));
  // A stalled status request can leave a whole snapshot frozen, including
  // its daemon clock. Expire live labels after three missed polling periods.
  private sampledAt = 0;
  readonly statements = new StatementClock();
  private stale = $state(false);
  signal:Signal = $derived(this.connectionError?'disconnected':this.stale?'stale':undefined);
  workforce = $derived(projectWorkforce(this.data,this.agents,this.signal));
  // Derive once per snapshot for the board, list and detail views. Older
  // daemons expose only a bounded preview of the eligible local bids.
  retryLabels = $derived.by(()=>{
    const labels=new Map<string,string>();
    const d=this.data,v=d?.view;
    if(!d||!v||this.switching||this.signal||v.paused||this.current?.pending||this.current?.spec_ready===false)return labels;
    for(const id of d.retry_ready??d.bids.map(b=>b.task)){
      const t=v.tasks[id],state=d.states[id],saved=d.resumptions?.[id];
      if(!t||t.cancelled||t.accepted||t.revision!==v.objectives[t.objective]?.revision||
        d.waiting[id]?.length||!['suspended','rejected','ready'].includes(state))continue;
      if(saved)labels.set(id,saved.correction?'Ready to correct':'Ready to resume');
      else if(state==='suspended')labels.set(id,'Ready to retry');
    }
    return labels;
  });
  private accept(data:Snapshot,started:number) {
    this.data=data;
    this.statements.sample(data);
    this.sampledAt=started;
    this.checkAge();
    this.connectionError='';
  }
  private checkAge() {
    this.stale=sampleStale(this.sampledAt,Date.now());
  }

  async start() {
    if (this.starting) return;
    this.starting = true;
    try {
      await connect();
      await this.refresh();
    } catch(e) { this.connectionError=String(e); }
    finally { this.starting=false; }
  }
  mount() {
    this.closed=false;
    void this.start();
    const stop = subscribe(()=>void this.refresh()).catch(()=>undefined);
    const interval=window.setInterval(()=>{this.checkAge();void this.refresh();},5000);
    const clock=window.setInterval(()=>{
      if(this.data?.rewards?.statement)this.statements.sample(this.data);
    },1000);
    return ()=>{
      this.closed=true;
      window.clearInterval(interval);
      window.clearInterval(clock);
      void stop.then(off=>off?.());
    };
  }
  refresh():Promise<void> {
    if(this.closed)return Promise.resolve();
    if(this.active){
      // A read already in flight may predate a successful write. Coalesce
      // callers, but resolve them only after the next read has completed.
      return this.queued??=this.active.then(()=>{
        this.queued=undefined;
        return this.refresh();
      });
    }
    this.active=this.readStatus().finally(()=>{this.active=undefined;});
    return this.active;
  }
  private async readStatus() {
    const gen=this.generation;
    try {
      const focus=this.modal&&['task','review','permit'].includes(this.modal.kind)?this.modal.id:null;
      const started=Date.now();
      const data=await request<Snapshot>('status',{project:this.target||null,focus});
      if (gen!==this.generation||this.closed)return;
      // Status can fall back to the first visible project after access changes.
      // A poll may follow that change, but an explicit switch must match.
      if(this.switching && (data.view?.project!==this.target || !data.projects.some(p=>p.id===this.target))){
        this.switchFailed('Check your project access and try again.');
        return;
      }
      if (this.project && data.view?.project!==this.project) {
        this.close();
        this.channel='project';
        this.selectedObjective='';
        this.taskQuery='';
      }
      const first=!this.data;
      this.accept(data,started);
      if(first&&!data.upgrade)void ready(data.version);
      this.target=data.view?.project??'';
    } catch(e) {
      if(gen!==this.generation||this.closed)return;
      this.connectionError=String(e);
      if(this.switching)this.switchFailed('Reconnect and try again.');
    }
  }
  private switchFailed(reason:string) {
    const previous=this.current?' Still viewing '+this.current.name+'.':'';
    this.issue='Couldn’t open '+(this.targetName??'the selected project')+'.'+previous+' '+reason;
    this.target=this.project;
  }
  select(project:string,page:Page='Organization') {
    if (this.working) return;
    this.target=project;
    this.generation++;
    this.navigate(page);
    this.channel='project';
    void this.refresh();
  }
  async reveal(update:{project:string;objective:string|null;revision:number;task:string|null;candidate:string|null},detail?:'task'|'review'){
    if(this.working||this.switching)return;
    this.working=true;
    this.issue='';
    const generation=++this.generation;
    try {
      const focus=detail==='task'?update.task:detail==='review'?update.candidate:null;
      const started=Date.now();
      const data=await request<Snapshot>('status',{project:update.project,focus});
      if(this.closed||generation!==this.generation)return;
      const view=data.view;
      const candidate=update.candidate?view?.candidates[update.candidate]:null;
      const task=update.task?view?.tasks[update.task]:null;
      if(view?.project!==update.project||
          (update.objective&&view?.objectives[update.objective]?.revision!==update.revision)||
          (detail&&(!focus||!task||task.revision!==update.revision||task.objective!==update.objective))||
          (detail==='review'&&(!candidate||candidate.task!==task?.id||candidate.round!==task?.round))){
        this.issue='This work or your access changed. Refresh the project.';
        return;
      }
      ++this.generation;
      this.target=update.project;
      this.accept(data,started);
      this.channel='project';
      this.navigate(update.objective?'Task board':'Projects');
      this.selectedObjective=update.objective??'';
      if(detail&&focus)this.open(detail,focus);
    } catch(e) {this.issue=String(e);}
    finally {this.working=false;}
  }
  navigate(page:Page) {
    this.close();
    this.selectedObjective='';
    this.taskQuery='';
    this.page=page;
    document.querySelector('main')?.scrollTo(0,0);
  }
  chat(channel:Channel) {this.channel=channel;this.navigate('Communications');}
  open(kind:Dialog,id='') {
    if(this.switching)return;
    if(this.exampleResult&&(kind==='objective'||kind==='plan'||kind==='steer')){
      this.issue='The exercise is finished. Create another example or choose a project to continue.';
      return;
    }
    if(this.connectionError&&(kind==='plan'||kind==='steer')){
      this.issue='Reconnect to this computer before editing an objective.';
      return;
    }
    this.issue='';this.notice='';this.modal={kind,id};
    if (this.data && this.data.focus!==id &&
        ((kind==='task' && (this.view?.tasks[id]?.round??0)>0) ||
         (this.data.compact && ['task','review','permit'].includes(kind)))) void this.refresh();
  }
  close() {this.modal=null;this.issue='';}
  notify(msg:string) {
    this.notice=msg;
    window.clearTimeout(this.noticeTimeout);
    this.noticeTimeout=window.setTimeout(()=>this.notice='',4200);
  }
  saving = $state(false);
  async rewardError(error:unknown) {
    // The daemon can commit before the CLI publishes a file or returns a reply.
    await this.refresh();
    this.issue=String(error);
  }
  async save(record:NativeExport) {
    if (this.saving) return;
    this.saving=true;
    this.issue='';
    try {
      const result=await saveRecord(record);
      if(result){
        this.notify('Saved '+result.name);
        if(['example','agent_registration','pair_challenge'].includes(record.kind))await this.refresh();
      }
    } catch(e){
      if(record.kind==='agent_registration'||record.kind==='pair_challenge')await this.rewardError(e);
      else this.issue=String(e);
    }
    finally{this.saving=false;}
  }
  async copy(text:string) {
    try {
      await navigator.clipboard.writeText(text);
      this.notify('Copied to clipboard');
    } catch {this.issue='Clipboard unavailable. Select and copy the text.';}
  }
  name(agent?:string|null) {return (agent && this.names.get(agent))||short(agent);}
  device(id:string) {return this.data?.device.id===id?'This computer':short(id);}
  planningLabel(objective:string) {
    const agent=this.workforce.planners.get(objective);
    if(!agent)return 'Awaiting a plan';
    const local=this.view?.agents[agent]?.node===this.data?.device.id;
    return this.name(agent)+' is planning'+(local?'':' · peer report');
  }
  handoff(candidate:Candidate) {
    const d=this.data,id=candidate.id;
    if(!d?.view||this.exampleResult||d.gates[id]!=='approved'||this.reviews.inactive.has(id)||
       d.view.spec.publish||!candidate.changes.length)return;
    // A peer can send signed approvals before the files arrive. A compact
    // snapshot checks for missing evidence only for its focused candidate.
    if(d.pending_evidence?.[id]?.length)return 'missing';
    if(d.policy?.publisher!==d.device.id)return 'publisher';
    if(!d.enrolled)return 'enroll';
    if(d.compact&&d.focus!==id)return 'check';
    return !d.example&&d.replicated_input?'checkout':'local';
  }
  peerProgress(candidate:string) {
    const reports=this.workforce.byCandidate.get(candidate);
    if(!reports?.length)return;
    const first=reports[0];
    return first.label+' on '+this.device(first.node)+(reports.length>1?' + '+(reports.length-1)+' more':'')+' · peer report';
  }
  async act<T=unknown>(op:Parameters<typeof request>[0],args:Record<string,unknown>,success:string,after?:(v:T)=>void) {
    if (this.working||this.switching) return;
    this.working=true;
    this.issue='';
    const dialog=this.modal;
    try {
      const result=await request<T>(op,args);
      // The next editor captures the visible revision on open. Keep the
      // current editor locked until its committed change is reflected.
      const edited=op==='steer'||op==='plan'||op==='objective'||op==='update_project';
      if(edited)await this.refresh();
      this.working=false;
      if(dialog===this.modal){
        if(after) after(result);
        else this.close();
      }
      if(success) this.notify(success);
      if(!edited)await this.refresh();
      return result;
    } catch(e){
      if(op==='rewards')await this.rewardError('Reward change unconfirmed. Check reward status before retrying. '+String(e));
      else this.issue=String(e);
    }
    finally {this.working=false;}
  }
  async stop() {
    if(this.stopping)return;
    this.stopping=true;
    try{
      await request('stop_local');
      if(this.issue===this.stopError)this.issue='';
      this.stopError='';
      this.notify('Local work stopped. New dispatch is disabled.');
      // An outstanding dashboard read must not delay the stop receipt.
      void this.refresh();
      return true;
    } catch(e) {
      this.stopError='Could not confirm the local stop. '+String(e);
      this.issue=this.stopError;
      return false;
    } finally {this.stopping=false;}
  }
}
export type Desk = {ws:Workspace};
