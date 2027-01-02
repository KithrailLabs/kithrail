import type {RegistryPlan, Snapshot} from './client';

// The daemon includes mandatory local packages in vm.compatible. A missing
// registry alone does not call for a new VM, toolchain or larger guest.
type GuestState='unconfigured'|'incompatible'|'registry'|'ready';
export function guestSetup(d:Pick<Snapshot,'vm'|'guest_issue'|'guest_gaps'|'cargo_problem'>):GuestState{
  if(!d.vm)return 'unconfigured';
  if(d.guest_issue||d.guest_gaps?.length)return 'incompatible';
  if(d.cargo_problem)return 'registry';
  return d.vm.compatible?'ready':'incompatible';
}

// A manual baseline still respects both pauses and the device-wide switch.
// Candidate validation, provider assignments and the idle timer are separate.
export function baselineHold({view,contribution}:Pick<Snapshot,'view'|'contribution'>){
  const reasons:string[]=[];
  if(view?.organization_paused)
    reasons.push('The organization is paused. Ask an owner to open Manage organization pause.');
  if(view?.project_paused||(view?.paused&&!view.organization_paused))
    reasons.push('This project is paused. Review assignments and allowances before choosing Resume. Agents can start immediately.');
  if(!contribution.enabled)
    reasons.push('Background contributions are off. Review Control center → Edit limits. Enabling them can restart other authorized projects.');
  return reasons.join(' ');
}

export const defaultRegistryLimit=128;

// A fresh runtime workspace used 142,678,414 bytes including index data.
// Offer headroom only for that specific package selection on a cold cache.
export function runtimeSuggestion(preview?:RegistryPlan){
  const key='kithrail/Cargo.lock';
  const plan=preview?.plan;
  const roots=plan?.roots;
  if(!preview?.id||preview.cached!==0||!plan?.packages.length||!roots)return;
  if(Object.keys(plan.locks).length!==1||!plan.locks[key]||Object.keys(roots).length!==1)return;
  if(roots[key]?.length===1&&roots[key][0]==='kithrail-runtime')return 256;
}

interface Review {
  preview?:RegistryPlan;
  selected:string[];
  limit?:number;
  confirmed:boolean;
  stale:boolean;
}

// The suggestion cannot grant access. Only the quantity the owner reviewed
// accompanies the inspected plan, and a cached install has a zero allowance.
export function registryRequest({preview,selected,limit,confirmed,stale}:Review){
  if(!confirmed||stale||!preview?.id||!preview.plan)return;
  const {locks,packages}=preview.plan;
  const cached=preview.cached;
  if(!packages.length||cached===undefined||!Number.isInteger(cached)||cached<0||cached>packages.length)return;
  if(!selected.length||selected.length!==Object.keys(locks).length||
    new Set(selected).size!==selected.length||!selected.every(path=>Object.hasOwn(locks,path)))return;
  const quota=cached===packages.length?0:limit;
  if(quota===undefined||!Number.isInteger(quota)||quota>4096||quota<(cached===packages.length?0:1))return;
  return {id:preview.id,locks:[...selected],quota_mib:quota};
}
