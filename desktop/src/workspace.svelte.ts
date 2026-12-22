import { saveRecord, type NativeExport, connect, ready, request, subscribe, short, fullName, type Snapshot, type Dialog, type Page, type Channel } from './client';

export class Workspace {
  data = $state.raw<Snapshot>();
  page = $state<Page>('Organization');
  modal = $state<{kind:Dialog;id:string}|null>(null);
  channel = $state<Channel>('project');
  notice = $state('');
  issue = $state('');
  connectionError = $state('');
  working = $state(false);
  starting = $state(false);
  target = $state('');
  private noticeTimeout = 0;
  private generation = 0;
  private active = false;
  private queued = false;
  private closed = false;
  view = $derived(this.data?.view);
  current = $derived(this.data?.projects.find(p=>p.id===this.view?.project));
  owner = $derived(this.current?.role==='owner');
  execute = $derived(!!this.current && this.current.role!=='contributor');
  manage = $derived(this.owner || this.current?.role==='maintainer');
  project = $derived(this.view?.project ?? '');
  tasks = $derived(Object.values(this.view?.tasks ?? {}).sort((a,b)=>b.created-a.created || a.work.key.localeCompare(b.work.key)));
  objectives = $derived(Object.values(this.view?.objectives ?? {}).sort((a,b)=>b.created-a.created));
  candidates = $derived(Object.values(this.view?.candidates ?? {}).sort((a,b)=>b.created-a.created));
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
  questions = $derived(this.tasks.filter(t=>t.question && this.data?.states[t.id]==='blocked'));
  permits = $derived(this.candidates.filter(c=>['permission','visual'].includes(this.data?.gates[c.id]??'')));
  pending = $derived(this.questions.length + this.permits.length);
  conflicts = $derived(Object.values(this.view?.conflicts ?? {}));
  online = $derived(Object.values(this.data?.peers ?? {}).filter(p=>p.online).length);
  members = $derived(Object.entries(this.data?.policy?.grants ?? {}).filter(([,g])=>!g.expires||g.expires>(this.data?.time??0)));
  live = $derived(this.attempts.filter(a=>this.data?.active_attempts?.[a.task]===a.id));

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
    const interval=window.setInterval(()=>void this.refresh(),5000);
    return ()=>{
      this.closed=true;
      window.clearInterval(interval);
      void stop.then(off=>off?.());
    };
  }
  async refresh() {
    if (this.closed) return;
    if (this.active){this.queued=true;return;}
    this.active=true;
    const gen=this.generation;
    try {
      const focus=this.modal&&['task','review','permit'].includes(this.modal.kind)?this.modal.id:null;
      const data=await request<Snapshot>('status',{project:this.target||null,focus});
      if (gen!==this.generation||this.closed)return;
      if (this.project && data.view?.project!==this.project) {
        this.close();
        this.channel='project';
      }
      const first=!this.data;
      this.data=data;
      if(first&&!data.upgrade)void ready(data.version);
      this.target=data.view?.project??'';
      this.connectionError='';
    } catch(e) {this.connectionError=String(e);}
    finally {
      this.active=false;
      if(this.queued){this.queued=false;void this.refresh();}
    }
  }
  select(project:string,page:Page='Organization') {
    if (this.working) return;
    this.target=project;
    this.generation++;
    this.navigate(page);
    this.channel='project';
    void this.refresh();
  }
  navigate(page:Page) {
    this.close();
    this.page=page;
    document.querySelector('main')?.scrollTo(0,0);
  }
  chat(channel:Channel) {this.channel=channel;this.navigate('Communications');}
  open(kind:Dialog,id='') {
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
  async save(record:NativeExport) {
    if (this.saving) return;
    this.saving=true;
    this.issue='';
    try {
      const result=await saveRecord(record);
      if(result){
        this.notify('Saved '+result.name);
        if(record.kind==='example')await this.refresh();
      }
    } catch(e){this.issue=String(e);}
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
  async act<T=unknown>(op:Parameters<typeof request>[0],args:Record<string,unknown>,success:string,after?:(v:T)=>void) {
    if (this.working) return;
    this.working=true;
    this.issue='';
    const dialog=this.modal;
    try {
      const result=await request<T>(op,args);
      this.working=false;
      if(dialog===this.modal){
        if(after) after(result);
        else this.close();
      }
      if(success) this.notify(success);
      await this.refresh();
      return result;
    } catch(e){this.issue=String(e);}
    finally {this.working=false;}
  }
  async stop() {
    try{
      await request('stop_local');
      this.notify('Local work stopped. New dispatch is disabled.');
      await this.refresh();
    } catch(e) {this.issue=String(e);}
  }
}
export type Desk = {ws:Workspace};
