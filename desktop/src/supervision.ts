import {invoke} from '@tauri-apps/api/core';

export interface Grant {
  id:string;
  project:string;
  controller:string;
  allow_stop:boolean;
  expires_at:number;
  active:boolean;
}
export interface Local {
  device:string;
  grants:Grant[];
  history:{project:string;controller:string;event:'granted'|'revoked'|'stop_requested'|'stopped';at:number}[];
}
export interface Remote {
  project:string;
  device:string;
  capacity:'disabled'|'draining'|'paused'|'unassigned'|'waiting'|'busy'|'available';
  project_jobs:number;
  issued_at:number;
  can_stop:boolean;
  expires_at:number;
}
export function localAccess(){
  return invoke<Local>('supervise_device',{action:{action:'list'}});
}
export function delegate(project:string,controller:string,minutes:number,allow_stop:boolean){
  return invoke<{granted:true}|null>('supervise_device',{action:{action:'grant',project,controller,minutes,allow_stop}});
}
export function revoke({project,controller,id}:Grant){
  return invoke<{revoked:true}|null>('supervise_device',{action:{action:'revoke',project,controller,expected:id}});
}
export function query(project:string,device:string,stop=false){
  return invoke<Remote|null>('supervise_device',{action:{action:stop?'stop':'inspect',project,device}});
}
